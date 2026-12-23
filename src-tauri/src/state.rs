//! Estado global do backend, registrado com `app.manage` e lido pelos comandos.
use argus_core::agents::acp::AcpProvider;
use argus_core::agents::claude::ClaudeProvider;
use argus_core::agents::codex::CodexProvider;
use argus_core::agents::gemini::GeminiProvider;
use argus_core::agents::opencode::OpencodeProvider;
use argus_core::agents::orchestrator::Orchestrator;
use argus_core::agents::provider::AgentProvider;
use argus_core::autowork::AutoWork;
use argus_core::cofre::Cofre;
use argus_core::db::Db;
use argus_core::devices::ScreenMirror;
use argus_core::monitor::WatchHandle;
use argus_core::pty::PtyManager;
use argus_core::remote::RemoteServer;
use argus_core::schedules::Scheduler;
use argus_core::workspace::Project;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

pub struct AppCtx {
    pub pty: PtyManager,
    pub providers: Vec<Arc<dyn AgentProvider>>,
    pub orch: Orchestrator,
    pub autowork: AutoWork,
    /// Tarefas agendadas (o laço liga no `setup`, com o aviso para a janela).
    pub scheduler: Scheduler,
    pub remote: Arc<RemoteServer>,
    /// Cofre de credenciais da gaveta de ferramenta (KDBX 4 em `<dados>/cofre/`).
    pub cofre: Cofre,
    /// Gaveta pessoal: outro arquivo, outra senha, nunca entregue ao MCP.
    pub cofre_pessoal: Cofre,
    /// Caminho do banco em uso (None = histórico desligado).
    pub db_path: Option<PathBuf>,
    pub root: Mutex<Option<PathBuf>>,
    pub projects: Mutex<Vec<Project>>,
    pub watch: Mutex<Option<WatchHandle>>,
    /// Watcher do primeiro nível da pasta raiz (subpastas novas/removidas).
    pub root_watch: Mutex<Option<WatchHandle>>,
    /// Comandos ausentes já sugeridos a partir do terminal (evita repetir).
    pub suggested: Mutex<HashSet<String>>,
    pub sys: Arc<Mutex<Option<sysinfo::System>>>,
    pub audio: OnceLock<crate::commands::media::LocalAudio>,
    /// Screen-Mirror (celulares Android) rodando como processo auxiliar.
    pub mirror: ScreenMirror,
    /// Servidor do editor de mockup no navegador (um por vez).
    pub mockup_editor: Mutex<Option<argus_core::mockup_editor::EditorMockup>>,
}

/// Caminho do banco: `ARGUS_DB` (testes) ou `<pasta de dados>/argus.db`.
pub fn db_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ARGUS_DB").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty()) {
        return Some(p);
    }
    Some(argus_core::paths::data_dir()?.join("argus.db"))
}

/// Arquivo na pasta de dados do Argus.
fn data_file(name: &str) -> Option<PathBuf> {
    Some(argus_core::paths::data_dir()?.join(name))
}

/// Abre o banco; None (com aviso no stderr) se não for possível.
fn open_db() -> Option<(Db, PathBuf)> {
    let path = db_path()?;
    if let Some(parent) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).ok()?;
    }
    match Db::open(&path) {
        Ok(db) => Some((db, path)),
        Err(e) => {
            eprintln!("banco indisponível ({}): {e}", path.display());
            None
        }
    }
}

impl AppCtx {
    /// Precisa rodar dentro do runtime tokio (o auto-work chama `tokio::spawn`).
    pub fn new() -> Self {
        // `ARGUS_OPENCODE_MODEL` (`provedor/modelo`, como em `opencode models`) é só o modelo
        // inicial das conversas novas do OpenCode; o de cada conversa é escolhido na interface
        // e fica gravado na tarefa. Sem ela, o inicial é o padrão da própria CLI.
        let opencode = match std::env::var("ARGUS_OPENCODE_MODEL").ok().map(|m| m.trim().to_string()).filter(|m| !m.is_empty()) {
            Some(model) => OpencodeProvider::with_model(model),
            None => OpencodeProvider::new(),
        };
        let providers: Vec<Arc<dyn AgentProvider>> = vec![
            Arc::new(ClaudeProvider::new()),
            Arc::new(opencode),
            Arc::new(AcpProvider::new()),
            Arc::new(CodexProvider::new()),
            Arc::new(GeminiProvider::new()),
        ];
        let (db, db_path) = match open_db() {
            Some((db, p)) => (Some(db), Some(p)),
            None => (None, None),
        };
        // Trilha de auditoria no mesmo arquivo, em conexão própria: o `Db` acima
        // vai para dentro do orquestrador e não chega aos comandos de
        // servidores, remoto e configuração, que também registram. Sem banco o
        // app sobe sem auditoria — `audit::log` vira no-op.
        if let Some(p) = &db_path {
            argus_core::audit::init_global(p);
            // Retenção (7.5): o que passou do prazo vai para `auditoria/`, ao
            // lado do banco, e só então sai da trilha. Prazo zero guarda tudo.
            if let (Some(db), Some(dir)) = (db.as_ref(), p.parent()) {
                argus_core::audit::reter(db, &dir.join("auditoria"));
            }
            // Confere a cadeia fora da subida: quebrada, vira alerta (8.6).
            std::thread::spawn(|| {
                if let Err(e) = argus_core::audit::verificar() {
                    eprintln!("auditoria: verificação na abertura falhou: {e}");
                }
            });
        }
        let orch = Orchestrator::with_db(providers.clone(), db);
        let autowork = AutoWork::start(orch.clone());
        let scheduler = Scheduler::new(orch.clone());
        let cofre = Cofre::ferramenta(
            argus_core::paths::data_dir().map(|d| d.join("cofre").join("ferramenta.kdbx")),
        );
        let cofre_pessoal = Cofre::pessoal(
            argus_core::paths::data_dir().map(|d| d.join("cofre").join("pessoal.kdbx")),
        );
        let remote = RemoteServer::new();
        remote.set_autowork(autowork.clone());
        remote.set_cofre(cofre.clone());
        Self {
            pty: PtyManager::new(),
            providers,
            orch,
            autowork,
            scheduler,
            remote: Arc::new(remote),
            cofre,
            cofre_pessoal,
            db_path,
            root: Mutex::new(None),
            projects: Mutex::new(Vec::new()),
            watch: Mutex::new(None),
            root_watch: Mutex::new(None),
            suggested: Mutex::new(HashSet::new()),
            sys: Arc::new(Mutex::new(None)),
            audio: OnceLock::new(),
            mirror: ScreenMirror::new(data_file("screen_mirror.json")),
            mockup_editor: Mutex::new(None),
        }
    }

    pub fn provider(&self, id: &str) -> Result<Arc<dyn AgentProvider>, String> {
        self.providers
            .iter()
            .find(|p| p.id() == id)
            .cloned()
            .ok_or_else(|| format!("provedor desconhecido: {id}"))
    }
}
