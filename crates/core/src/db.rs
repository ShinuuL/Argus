//! Persistência local (SQLite) do histórico de tarefas, eventos e consumo de tokens.
//! Nunca guarda credenciais: só o que as CLIs imprimem na saída da tarefa.

use crate::agents::provider::TokenUsage;
use crate::agents::segundo_plano::{BackgroundTask, BackgroundTaskState, Origem, Tipo};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: i64,
    pub project: String,
    pub provider: String,
    pub prompt: String,
    /// Estado serializado (JSON do `TaskState` no orquestrador).
    pub state: String,
    pub created_at: i64,
    pub workdir: Option<String>,
    pub session_id: Option<String>,
    /// Modelo escolhido para a tarefa (None = padrão da CLI).
    #[serde(default)]
    pub model: Option<String>,
    /// Modo de trabalho ("Isolated" ou "Direct"). None nas tarefas antigas (isoladas).
    #[serde(default)]
    pub mode: Option<String>,
    /// JSON com a sessão e o modelo guardados de cada provedor já usado na tarefa.
    #[serde(default)]
    pub provider_state: Option<String>,
    /// O próximo turno precisa receber o resumo da conversa (houve troca de provedor).
    #[serde(default)]
    pub handoff: bool,
    /// JSON do último `ContextUsage` (ocupação da janela de contexto).
    #[serde(default)]
    pub context: Option<String>,
    /// Modo de acesso da conversa ("normal", "plan" ou "bypass"). None = normal.
    #[serde(default)]
    pub access: Option<String>,
    /// Sessão arquivada: some da lista de sessões até o usuário mostrar as arquivadas.
    #[serde(default)]
    pub archived: bool,
    /// Id da tarefa da qual esta é um ramo (fork); None nas conversas originais.
    #[serde(default)]
    pub fork_of: Option<i64>,
    /// Título da sessão. None = sem título próprio; quem mostra usa o primeiro pedido.
    #[serde(default)]
    pub title: Option<String>,
    /// O título veio do titler (e pode ser reavaliado quando o assunto muda).
    /// `false` no título posto à mão, que nunca é sobrescrito sozinho.
    #[serde(default)]
    pub title_auto: bool,
    /// Último título gerado pelo titler, guardado quando o usuário põe um nome
    /// à mão: "Voltar ao nome automático" devolve este.
    #[serde(default)]
    pub titulo_automatico: Option<String>,
}

const TASK_COLS: &str = "id, project, provider, prompt, state, created_at, workdir, session_id, model, mode, provider_state, handoff, context, access, archived, fork_of, title, title_auto, titulo_automatico";

/// Pendência registrada no celular, do jeito que ela chega pela rede.
///
/// Não tem estado nem id do servidor: quem decide os dois é o computador. O
/// aparelho só traz o que ele sabe — o texto, o palpite de projeto e a chave
/// que impede o mesmo item de entrar duas vezes quando a rede faz o envio
/// repetir.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutboxIncoming {
    pub idempotency_key: String,
    pub local_id: String,
    pub device_id: String,
    pub payload_version: i64,
    /// Projeto sugerido pelo aparelho — palpite, não decisão.
    #[serde(default)]
    pub project_hint: Option<String>,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Relógio do aparelho. Guardado para mostrar, nunca para ordenar.
    #[serde(default)]
    pub created_at_device: Option<i64>,
}

/// Uma pendência do celular já no banco do computador.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutboxRecord {
    pub id: i64,
    pub idempotency_key: String,
    pub local_id: String,
    pub device_id: String,
    pub payload_version: i64,
    pub project_hint: Option<String>,
    pub title: String,
    pub body: String,
    pub created_at_device: Option<i64>,
    /// Quando o computador recebeu. É esta a hora que ordena.
    pub received_at: i64,
    pub updated_at: i64,
    pub state: String,
    /// Tarefa criada ao despachar; None enquanto ninguém despachou.
    pub task_id: Option<i64>,
    /// Motivo da recusa ou observação da revisão.
    pub note: Option<String>,
}

const OUTBOX_SELECT: &str = "SELECT id, idempotency_key, local_id, device_id, payload_version, \
     project_hint, title, body, created_at_device, received_at, updated_at, state, task_id, note \
     FROM outbox";

fn outbox_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxRecord> {
    Ok(OutboxRecord {
        id: r.get(0)?,
        idempotency_key: r.get(1)?,
        local_id: r.get(2)?,
        device_id: r.get(3)?,
        payload_version: r.get(4)?,
        project_hint: r.get(5)?,
        title: r.get(6)?,
        body: r.get(7)?,
        created_at_device: r.get(8)?,
        received_at: r.get(9)?,
        updated_at: r.get(10)?,
        state: r.get(11)?,
        task_id: r.get(12)?,
        note: r.get(13)?,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventRecord {
    pub id: i64,
    pub task_id: i64,
    pub kind: String,
    /// JSON serializado do evento.
    pub payload: String,
    pub created_at: i64,
    /// Id do subagente a que o evento pertence (None = agente principal).
    #[serde(default)]
    pub subagent: Option<String>,
}

/// Uma linha de consumo (um `AgentEvent::Usage`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    pub task_id: i64,
    pub project: String,
    pub provider: String,
    pub usage: TokenUsage,
    pub created_at: i64,
    /// Identificador do turno que gerou a linha (um turno com dois modelos grava
    /// duas linhas com o mesmo valor). None nas linhas antigas.
    #[serde(default)]
    pub turn: Option<i64>,
}

impl UsageRow {
    /// Chave do turno, para contar turnos sem repetir: (tarefa, turno). Nas linhas
    /// antigas, sem a coluna, vale o segundo da gravação (as linhas de um mesmo
    /// turno eram gravadas juntas).
    pub fn turn_key(&self) -> (i64, bool, i64) {
        match self.turn {
            Some(t) => (self.task_id, true, t),
            None => (self.task_id, false, self.created_at),
        }
    }
}

/// Consumo agregado por projeto + provedor + modelo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectUsage {
    pub project: String,
    pub provider: String,
    pub model: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Soma dos custos informados pela CLI (None se nenhuma linha informou).
    pub reported_cost_usd: Option<f64>,
    /// Turnos em que este modelo foi usado. Um turno com dois modelos aparece
    /// nas duas linhas: não some entre modelos (use `metrics::by_project`).
    pub turns: u64,
}

impl ProjectUsage {
    pub fn as_usage(&self) -> TokenUsage {
        TokenUsage {
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read: self.cache_read,
            cache_write: self.cache_write,
            model: self.model.clone(),
            cost_usd: self.reported_cost_usd,
        }
    }
}

/// Intervalo [from, to) em segundos Unix. `None` = sem limite.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeRange {
    pub from: Option<i64>,
    pub to: Option<i64>,
}

impl TimeRange {
    pub fn all() -> Self {
        Self::default()
    }
    /// Últimos `days` dias até agora.
    pub fn last_days(days: i64) -> Self {
        Self { from: Some(now() - days * 86_400), to: None }
    }
    fn bounds(&self) -> (i64, i64) {
        (self.from.unwrap_or(i64::MIN), self.to.unwrap_or(i64::MAX))
    }
}

/// Um build no histórico (`build_runs`). Tempos em milissegundos Unix.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BuildRecord {
    pub id: i64,
    pub project: String,
    pub command_id: Option<String>,
    pub label: String,
    pub cmdline: String,
    /// `ide` (botão), `terminal` (digitado num terminal da IDE) ou `agente`.
    pub origin: String,
    /// `running`, `ok`, `failed`, `stopped`, `ended` (sem código de saída) ou `interrompido`.
    pub state: String,
    pub exit_code: Option<i64>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub artifact_path: Option<String>,
    pub artifact_size: Option<i64>,
}

/// Banco thread-safe (conexão protegida por Mutex).
pub struct Db {
    conn: Mutex<Connection>,
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// O título sem a segunda cópia colada no fim, ou `None` se não há repetição.
/// Mesma regra de `semRepeticao` na interface: a cópia tem 8 letras ou mais,
/// começa logo depois da primeira (sem espaço entre elas) e pode estar cortada.
pub fn sem_repeticao(titulo: &str) -> Option<String> {
    let c: Vec<char> = titulo.chars().collect();
    let n = c.len();
    for k in n.div_ceil(2)..n.saturating_sub(7) {
        let resto = &c[k..];
        if resto.len() >= 8 && c[..k].starts_with(resto) && c[k - 1] != ' ' {
            return Some(c[..k].iter().collect());
        }
    }
    None
}

/// Extrai o texto de um payload de evento (JSON de `AgentEvent`): as
/// variantes `User`, `Text` e `Thinking` carham o texto no campo do
/// mesmo nome. Saida bruta de ferramenta não entra.
fn texto_do_evento(payload: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(payload).ok()?;
    match v {
        serde_json::Value::String(s) => Some(s),
        serde_json::Value::Object(o) => {
            for k in ["User", "Text", "Thinking"] {
                if let Some(s) = o.get(k).and_then(|x| x.as_str()) {
                    return Some(s.to_string());
                }
            }
            None
        }
        _ => None,
    }
}

fn to_i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// Uma linha do índice de conteúdo: o texto (pedido ou resposta), a tarefa
/// e o projeto. Usado pela busca de conteúdo das conversas (Ctrl+K).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConteudoHit {
    pub tarefa: i64,
    pub projeto: String,
    pub texto: String,
}

impl Db {
    pub fn open(path: impl AsRef<Path>) -> rusqlite::Result<Self> {
        if let Some(p) = path.as_ref().parent() {
            let _ = std::fs::create_dir_all(p);
        }
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA busy_timeout=5000;
             CREATE TABLE IF NOT EXISTS tasks(
                id INTEGER PRIMARY KEY,
                project TEXT NOT NULL,
                provider TEXT NOT NULL,
                prompt TEXT NOT NULL,
                state TEXT NOT NULL,
                created_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS events(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                task_id INTEGER NOT NULL REFERENCES tasks(id),
                kind TEXT NOT NULL,
                payload TEXT NOT NULL,
                created_at INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS idx_events_task ON events(task_id);
             CREATE TABLE IF NOT EXISTS usage(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                task_id INTEGER NOT NULL,
                project TEXT NOT NULL,
                provider TEXT NOT NULL,
                model TEXT,
                input_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                cache_read INTEGER NOT NULL,
                cache_write INTEGER NOT NULL,
                cost_usd REAL,
                created_at INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS idx_usage_time ON usage(created_at);
             CREATE TABLE IF NOT EXISTS autowork(
                project TEXT PRIMARY KEY,
                settings TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS settings(
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS build_runs(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                project TEXT NOT NULL,
                command_id TEXT,
                label TEXT NOT NULL,
                cmdline TEXT NOT NULL,
                origin TEXT NOT NULL,
                state TEXT NOT NULL,
                exit_code INTEGER,
                started_at INTEGER NOT NULL,
                ended_at INTEGER,
                artifact_path TEXT,
                artifact_size INTEGER);
             CREATE INDEX IF NOT EXISTS idx_build_runs ON build_runs(project, started_at);
             CREATE TABLE IF NOT EXISTS schedules(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS outbox(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                idempotency_key TEXT NOT NULL UNIQUE,
                local_id TEXT NOT NULL,
                device_id TEXT NOT NULL,
                payload_version INTEGER NOT NULL,
                project_hint TEXT,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                created_at_device INTEGER,
                received_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                state TEXT NOT NULL,
                task_id INTEGER,
                note TEXT);
             CREATE INDEX IF NOT EXISTS idx_outbox_cursor ON outbox(updated_at, id);
             CREATE TABLE IF NOT EXISTS background_tasks(
                task_id INTEGER NOT NULL,
                id TEXT NOT NULL,
                parent_id TEXT,
                root_id TEXT NOT NULL,
                origin TEXT NOT NULL,
                kind TEXT NOT NULL,
                status TEXT NOT NULL,
                session_id TEXT,
                process_id INTEGER,
                created_at INTEGER NOT NULL,
                started_at INTEGER,
                updated_at INTEGER NOT NULL,
                finished_at INTEGER,
                summary TEXT NOT NULL,
                motivo TEXT NOT NULL,
                solto INTEGER NOT NULL,
                metadata TEXT,
                PRIMARY KEY(task_id, id));
             CREATE INDEX IF NOT EXISTS idx_bgt_conversa ON background_tasks(task_id, updated_at);
             CREATE VIRTUAL TABLE IF NOT EXISTS idx_conteudo USING fts5(texto, tarefa, projeto);",
        )?;
        // Migração de bancos antigos: colunas novas em `tasks`.
        for col in [
            "workdir TEXT",
            "session_id TEXT",
            "model TEXT",
            "mode TEXT",
            "provider_state TEXT",
            "handoff INTEGER NOT NULL DEFAULT 0",
            "context TEXT",
            "access TEXT",
            // Sessão arquivada (some da lista) e id da tarefa da qual esta é um ramo.
            "archived INTEGER NOT NULL DEFAULT 0",
            "fork_of INTEGER",
            // Título da sessão. NULL = ainda sem título próprio: quem mostra cai
            // no texto do primeiro pedido (`sessionTitle` na interface).
            "title TEXT",
            // 1 = título gerado pelo titler. Os títulos de antes da coluna ficam
            // como manuais: sem saber a origem, o seguro é não sobrescrever.
            "title_auto INTEGER NOT NULL DEFAULT 0",
            // Último título do titler, para voltar a ele depois de um nome à mão.
            "titulo_automatico TEXT",
        ] {
            let name = col.split_whitespace().next().unwrap();
            let exists: bool = conn
                .prepare("SELECT 1 FROM pragma_table_info('tasks') WHERE name=?1")?
                .exists([name])?;
            if !exists {
                conn.execute_batch(&format!("ALTER TABLE tasks ADD COLUMN {col};"))?;
            }
        }
        // `background_tasks` nasceu presa a uma conversa. Servidor, rotina e
        // sincronia não têm nenhuma, e para elas quem agrupa é o projeto.
        let has_bg_project: bool =
            conn.prepare("SELECT 1 FROM pragma_table_info('background_tasks') WHERE name='project'")?.exists([])?;
        if !has_bg_project {
            conn.execute_batch("ALTER TABLE background_tasks ADD COLUMN project TEXT;")?;
        }
        // Idem em `events`: id do subagente dono do evento.
        let has_sub: bool =
            conn.prepare("SELECT 1 FROM pragma_table_info('events') WHERE name='subagent'")?.exists([])?;
        if !has_sub {
            conn.execute_batch("ALTER TABLE events ADD COLUMN subagent TEXT;")?;
        }
        conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_events_sub ON events(task_id, subagent);")?;
        // Idem em `usage`: turno que gerou a linha (para contar turnos, não linhas).
        let has_turn: bool =
            conn.prepare("SELECT 1 FROM pragma_table_info('usage') WHERE name='turn'")?.exists([])?;
        if !has_turn {
            conn.execute_batch("ALTER TABLE usage ADD COLUMN turn INTEGER;")?;
        }
        // Títulos gravados em dobro pelo titler até a 0.1.10 ("Assunto XAssunto X",
        // às vezes cortado no fim). A causa já saiu; isto conserta o que ficou no
        // banco. Idempotente: título sem repetição não muda.
        let dobrados: Vec<(i64, String)> = conn
            .prepare("SELECT id, title FROM tasks WHERE title IS NOT NULL")?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .filter_map(Result::ok)
            .filter_map(|(id, t)| sem_repeticao(&t).map(|novo| (id, novo)))
            .collect();
        for (id, titulo) in dobrados {
            conn.execute("UPDATE tasks SET title=?2 WHERE id=?1", params![id, titulo])?;
        }
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reconstrói o índice FTS5 do conteúdo (pedidos e respostas). A busca
    /// chama isso antes; é só na consulta, não no boot, para não travar a
    /// janela.
    pub fn indexar_conteudo(&self) -> rusqlite::Result<()> {
        let c = self.c();
        c.execute("DELETE FROM idx_conteudo", [])?;
        // Pedidos: o prompt de cada tarefa.
        let rows: Vec<(String, i64, String)> = c
            .prepare("SELECT prompt, id, project FROM tasks")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?
            .filter_map(Result::ok)
            .collect();
        let mut stmt = c.prepare("INSERT INTO idx_conteudo(texto, tarefa, projeto) VALUES(?1, ?2, ?3)")?;
        for (texto, tarefa, projeto) in rows {
            stmt.execute(params![texto, tarefa, projeto])?;
        }
        // Respostas: eventos de texto da conversa (mensagens do agente).
        let rows: Vec<(String, i64, String)> = c
            .prepare(
                "SELECT e.payload, e.task_id, t.project FROM events e JOIN tasks t ON t.id = e.task_id WHERE e.kind IN ('User','Text')",
            )?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?
            .filter_map(Result::ok)
            .filter_map(|(payload, tarefa, projeto)| texto_do_evento(&payload).map(|texto| (texto, tarefa, projeto)))
            .collect();
        let mut stmt = c.prepare("INSERT INTO idx_conteudo(texto, tarefa, projeto) VALUES(?1, ?2, ?3)")?;
        for (texto, tarefa, projeto) in rows {
            stmt.execute(params![texto, tarefa, projeto])?;
        }
        Ok(())
    }

    /// Busca no índice: os termos são palavras, combinadas com OR; cada
    /// resultado traz a tarefa e o projeto. Com `projeto`, filtra por ele.
    pub fn buscar_conteudo(
        &self,
        consulta: &str,
        projeto: Option<&str>,
    ) -> rusqlite::Result<Vec<ConteudoHit>> {
        let tokens: Vec<String> = consulta
            .split_whitespace()
            .filter(|t| !t.trim().is_empty())
            .map(|t| format!("\"{}\"", t.replace('"', "\\\"")))
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let match_query = tokens.join(" OR ");
        let sql = "SELECT tarefa, projeto, texto FROM idx_conteudo WHERE idx_conteudo MATCH ?1";
        let c = self.c();
        let mut stmt = c.prepare(sql)?;
        let rows = stmt.query_map([match_query], |r| {
            Ok(ConteudoHit {
                tarefa: r.get::<_, i64>(0)?,
                projeto: r.get::<_, String>(1)?,
                texto: r.get::<_, String>(2)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        if let Some(p) = projeto {
            out.retain(|h| h.projeto == p);
        }
        Ok(out)
    }

    /// Insere a tarefa; com `id` = None o SQLite gera um. Devolve o id.
    pub fn insert_task(&self, id: Option<i64>, project: &str, provider: &str, prompt: &str, state: &str) -> rusqlite::Result<i64> {
        let c = self.c();
        c.execute(
            "INSERT INTO tasks(id, project, provider, prompt, state, created_at) VALUES (?1,?2,?3,?4,?5,?6)",
            params![id, project, provider, prompt, state, now()],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn update_task_state(&self, id: i64, state: &str) -> rusqlite::Result<()> {
        self.c().execute("UPDATE tasks SET state=?2 WHERE id=?1", params![id, state])?;
        Ok(())
    }

    pub fn set_task_session(&self, id: i64, session_id: &str) -> rusqlite::Result<()> {
        self.c().execute("UPDATE tasks SET session_id=?2 WHERE id=?1", params![id, session_id])?;
        Ok(())
    }

    pub fn set_task_workdir(&self, id: i64, workdir: &str) -> rusqlite::Result<()> {
        self.c().execute("UPDATE tasks SET workdir=?2 WHERE id=?1", params![id, workdir])?;
        Ok(())
    }

    /// Modelo da tarefa (None = padrão da CLI).
    pub fn set_task_model(&self, id: i64, model: Option<&str>) -> rusqlite::Result<()> {
        self.c().execute("UPDATE tasks SET model=?2 WHERE id=?1", params![id, model])?;
        Ok(())
    }

    /// Título da sessão. `None` volta a tarefa a "sem título próprio", e quem
    /// mostra cai no texto do primeiro pedido.
    /// `automatico` é o último título do titler (ver `TaskRecord::titulo_automatico`).
    pub fn set_task_title(&self, id: i64, title: Option<&str>, auto: bool, automatico: Option<&str>) -> rusqlite::Result<()> {
        self.c().execute(
            "UPDATE tasks SET title=?2, title_auto=?3, titulo_automatico=?4 WHERE id=?1",
            params![id, title, auto as i64, automatico],
        )?;
        Ok(())
    }

    /// Modo de acesso da conversa ("normal", "plan" ou "bypass").
    pub fn set_task_access(&self, id: i64, access: &str) -> rusqlite::Result<()> {
        self.c().execute("UPDATE tasks SET access=?2 WHERE id=?1", params![id, access])?;
        Ok(())
    }

    /// Modo de trabalho da tarefa ("Isolated" ou "Direct").
    pub fn set_task_mode(&self, id: i64, mode: &str) -> rusqlite::Result<()> {
        self.c().execute("UPDATE tasks SET mode=?2 WHERE id=?1", params![id, mode])?;
        Ok(())
    }

    /// Troca de provedor: grava de uma vez o provedor novo, a sessão e o modelo
    /// dele, o que ficou guardado dos outros e a marca de resumo pendente.
    pub fn set_task_provider(
        &self,
        id: i64,
        provider: &str,
        session_id: Option<&str>,
        model: Option<&str>,
        provider_state: &str,
        handoff: bool,
    ) -> rusqlite::Result<()> {
        self.c().execute(
            "UPDATE tasks SET provider=?2, session_id=?3, model=?4, provider_state=?5, handoff=?6 WHERE id=?1",
            params![id, provider, session_id, model, provider_state, handoff],
        )?;
        Ok(())
    }

    /// Última ocupação da janela de contexto (JSON de `ContextUsage`).
    pub fn set_task_context(&self, id: i64, context: &str) -> rusqlite::Result<()> {
        self.c().execute("UPDATE tasks SET context=?2 WHERE id=?1", params![id, context])?;
        Ok(())
    }

    pub fn set_task_handoff(&self, id: i64, handoff: bool) -> rusqlite::Result<()> {
        self.c().execute("UPDATE tasks SET handoff=?2 WHERE id=?1", params![id, handoff])?;
        Ok(())
    }

    /// Arquiva/desarquiva várias sessões de uma vez (a lista some/mostra).
    /// Devolve quantas linhas mudaram.
    pub fn set_tasks_archived(&self, ids: &[i64], archived: bool) -> rusqlite::Result<usize> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut args: Vec<i64> = ids.to_vec();
        args.push(i64::from(archived));
        let marks = (1..=ids.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",");
        let sql = format!("UPDATE tasks SET archived=?{} WHERE id IN ({})", ids.len() + 1, marks);
        self.c().execute(&sql, rusqlite::params_from_iter(args.iter()))
    }

    /// Id da tarefa da qual esta é um ramo (None apaga a marca).
    pub fn set_task_fork_of(&self, id: i64, fork_of: Option<i64>) -> rusqlite::Result<()> {
        self.c().execute("UPDATE tasks SET fork_of=?2 WHERE id=?1", params![id, fork_of])?;
        Ok(())
    }

    // ------------------------------------------------------------ builds

    /// Registra um build iniciado. Devolve o id.
    pub fn insert_build(&self, b: &BuildRecord) -> rusqlite::Result<i64> {
        let c = self.c();
        c.execute(
            "INSERT INTO build_runs(project, command_id, label, cmdline, origin, state, exit_code, started_at, ended_at, artifact_path, artifact_size)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![b.project, b.command_id, b.label, b.cmdline, b.origin, b.state, b.exit_code, b.started_at, b.ended_at, b.artifact_path, b.artifact_size],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Fecha um build (estado, código, fim e artefato) e mantém só os `keep` mais recentes do projeto.
    pub fn finish_build(&self, b: &BuildRecord, keep: usize) -> rusqlite::Result<()> {
        let c = self.c();
        c.execute(
            "UPDATE build_runs SET state=?2, exit_code=?3, ended_at=?4, artifact_path=?5, artifact_size=?6 WHERE id=?1",
            params![b.id, b.state, b.exit_code, b.ended_at, b.artifact_path, b.artifact_size],
        )?;
        c.execute(
            "DELETE FROM build_runs WHERE project=?1 AND id NOT IN
               (SELECT id FROM build_runs WHERE project=?1 ORDER BY started_at DESC, id DESC LIMIT ?2)",
            params![b.project, keep as i64],
        )?;
        Ok(())
    }

    /// Histórico de builds (do projeto, ou de todos), mais recentes primeiro.
    pub fn list_builds(&self, project: Option<&str>, limit: usize) -> rusqlite::Result<Vec<BuildRecord>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, project, command_id, label, cmdline, origin, state, exit_code, started_at, ended_at, artifact_path, artifact_size
             FROM build_runs WHERE (?1 IS NULL OR project=?1) ORDER BY started_at DESC, id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![project, limit as i64], |r| {
            Ok(BuildRecord {
                id: r.get(0)?,
                project: r.get(1)?,
                command_id: r.get(2)?,
                label: r.get(3)?,
                cmdline: r.get(4)?,
                origin: r.get(5)?,
                state: r.get(6)?,
                exit_code: r.get(7)?,
                started_at: r.get(8)?,
                ended_at: r.get(9)?,
                artifact_path: r.get(10)?,
                artifact_size: r.get(11)?,
            })
        })?;
        rows.collect()
    }

    /// Builds deixados "em andamento" por uma sessão anterior do app viram "interrompido".
    pub fn close_stale_builds(&self) -> rusqlite::Result<usize> {
        self.c().execute("UPDATE build_runs SET state='interrompido' WHERE state='running'", [])
    }

    /// Preferência geral do app (chave e valor em texto).
    pub fn get_setting(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.c().query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional()
    }

    /// Preferências cujo nome começa por `prefix` (chave e valor), em ordem de chave.
    pub fn settings_by_prefix(&self, prefix: &str) -> rusqlite::Result<Vec<(String, String)>> {
        let c = self.c();
        let mut st = c.prepare("SELECT key, value FROM settings WHERE key LIKE ?1 ESCAPE '\\' ORDER BY key")?;
        let like = format!("{}%", prefix.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let rows = st.query_map([like], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    /// Grava a preferência; `None` apaga.
    pub fn set_setting(&self, key: &str, value: Option<&str>) -> rusqlite::Result<()> {
        match value {
            Some(v) => self.c().execute(
                "INSERT INTO settings(key, value) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, v],
            )?,
            None => self.c().execute("DELETE FROM settings WHERE key=?1", [key])?,
        };
        Ok(())
    }

    /// Maior id de tarefa já usado: o das tarefas existentes, o das linhas de
    /// consumo (que sobrevivem à exclusão da tarefa) e o último excluído. Um id
    /// nunca é reaproveitado: as métricas e a branch `argus/<id>` dependem disso.
    pub fn max_task_id(&self) -> rusqlite::Result<i64> {
        self.c().query_row(
            "SELECT MAX(COALESCE((SELECT MAX(id) FROM tasks),0),
                        COALESCE((SELECT MAX(task_id) FROM usage),0),
                        COALESCE((SELECT CAST(value AS INTEGER) FROM settings WHERE key='last_deleted_task'),0))",
            [],
            |r| r.get(0),
        )
    }

    /// Exclui a tarefa e tudo o que é dela (eventos de todos os agentes e
    /// subagentes; sessão, modelo e estado de provedor vivem na própria linha).
    /// As linhas de consumo (`usage`) ficam, órfãs, com o `task_id` original:
    /// as métricas agregam por projeto/provedor/modelo/data e contam turnos por
    /// (tarefa, turno), sem consultar `tasks`. Devolve se a tarefa existia.
    pub fn delete_task(&self, id: i64) -> rusqlite::Result<bool> {
        let mut c = self.c();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM events WHERE task_id=?1", [id])?;
        tx.execute("DELETE FROM background_tasks WHERE task_id=?1", [id])?;
        let n = tx.execute("DELETE FROM tasks WHERE id=?1", [id])?;
        tx.execute(
            "INSERT INTO settings(key, value) VALUES ('last_deleted_task', ?1)
             ON CONFLICT(key) DO UPDATE SET value=MAX(CAST(value AS INTEGER), CAST(excluded.value AS INTEGER))",
            [id.to_string()],
        )?;
        tx.commit()?;
        Ok(n > 0)
    }

    /// Grava (ou regrava) um trabalho em segundo plano. A chave é o par
    /// conversa + id, que é o que o identifica de forma estável: o id do
    /// `tool_use` só é único dentro da conversa.
    pub fn save_background_task(&self, t: &BackgroundTask) -> rusqlite::Result<()> {
        self.c().execute(
            "INSERT INTO background_tasks(
                task_id, id, parent_id, root_id, origin, kind, status, session_id, process_id,
                created_at, started_at, updated_at, finished_at, summary, motivo, solto, metadata, project)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)
             ON CONFLICT(task_id, id) DO UPDATE SET
                project=excluded.project,
                parent_id=excluded.parent_id, root_id=excluded.root_id, origin=excluded.origin,
                kind=excluded.kind, status=excluded.status, session_id=excluded.session_id,
                process_id=excluded.process_id, started_at=excluded.started_at,
                updated_at=excluded.updated_at, finished_at=excluded.finished_at,
                summary=excluded.summary, motivo=excluded.motivo, solto=excluded.solto,
                metadata=excluded.metadata",
            params![
                t.conversa.map(|c| c as i64).unwrap_or(SEM_CONVERSA),
                t.id,
                t.parent_task_id,
                t.root_task_id,
                t.origin.as_str(),
                t.kind.as_str(),
                t.status.as_str(),
                t.session_id,
                t.process_id,
                t.created_at as i64,
                t.started_at.map(|v| v as i64),
                t.updated_at as i64,
                t.finished_at.map(|v| v as i64),
                t.summary,
                t.motivo,
                t.solto as i64,
                (!t.metadata.is_null()).then(|| t.metadata.to_string()),
                t.project,
            ],
        )?;
        Ok(())
    }

    /// Todos os trabalhos em segundo plano guardados, na ordem em que nasceram.
    /// Quem agrupa por conversa é o painel.
    pub fn list_background_tasks(&self) -> rusqlite::Result<Vec<BackgroundTask>> {
        self.c()
            .prepare(
                "SELECT task_id, id, parent_id, root_id, origin, kind, status, session_id, process_id,
                        created_at, started_at, updated_at, finished_at, summary, motivo, solto, metadata, project
                 FROM background_tasks ORDER BY task_id, created_at, rowid",
            )?
            .query_map([], bg_row)?
            .collect()
    }

    /// Apaga os trabalhos que terminaram antes de `limite` (segundos desde 1970).
    /// O que ainda está ativo fica, por mais velho que seja: a janela curta de
    /// histórico do 4.6 é sobre tarefa concluída.
    pub fn prune_background_tasks(&self, limite: i64) -> rusqlite::Result<usize> {
        self.c().execute(
            "DELETE FROM background_tasks WHERE finished_at IS NOT NULL AND finished_at < ?1",
            [limite],
        )
    }

    pub fn get_task(&self, id: i64) -> rusqlite::Result<Option<TaskRecord>> {
        self.c()
            .query_row(
                &format!("SELECT {TASK_COLS} FROM tasks WHERE id=?1"),
                [id],
                task_row,
            )
            .optional()
    }

    pub fn list_tasks(&self) -> rusqlite::Result<Vec<TaskRecord>> {
        let c = self.c();
        let mut st = c.prepare(&format!("SELECT {TASK_COLS} FROM tasks ORDER BY id DESC"))?;
        let rows = st.query_map([], task_row)?;
        rows.collect()
    }

    pub fn insert_event(&self, task_id: i64, kind: &str, payload: &str) -> rusqlite::Result<i64> {
        self.insert_event_sub(task_id, kind, payload, None)
    }

    /// Como `insert_event`, marcando o subagente a que o evento pertence.
    pub fn insert_event_sub(&self, task_id: i64, kind: &str, payload: &str, subagent: Option<&str>) -> rusqlite::Result<i64> {
        let c = self.c();
        c.execute(
            "INSERT INTO events(task_id, kind, payload, created_at, subagent) VALUES (?1,?2,?3,?4,?5)",
            params![task_id, kind, payload, now(), subagent],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Momento (segundos Unix) do último evento gravado da tarefa: a última vez
    /// que a conversa falou com o modelo (ou recebeu mensagem). None = sem eventos.
    pub fn last_event_at(&self, task_id: i64) -> rusqlite::Result<Option<i64>> {
        self.c().query_row("SELECT MAX(created_at) FROM events WHERE task_id=?1", params![task_id], |r| r.get(0))
    }

    /// Todos os eventos da tarefa (agente principal e subagentes), em ordem.
    pub fn list_events(&self, task_id: i64) -> rusqlite::Result<Vec<EventRecord>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, task_id, kind, payload, created_at, subagent FROM events WHERE task_id=?1 ORDER BY id",
        )?;
        let rows = st.query_map([task_id], event_row)?;
        rows.collect()
    }

    /// Eventos de um subagente da tarefa: o `SubagentStart`, os internos e o `SubagentEnd`.
    pub fn list_subagent_events(&self, task_id: i64, subagent: &str) -> rusqlite::Result<Vec<EventRecord>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, task_id, kind, payload, created_at, subagent FROM events
             WHERE task_id=?1 AND subagent=?2 ORDER BY id",
        )?;
        let rows = st.query_map(params![task_id, subagent], event_row)?;
        rows.collect()
    }

    pub fn insert_usage(&self, task_id: i64, project: &str, provider: &str, u: &TokenUsage) -> rusqlite::Result<i64> {
        self.insert_usage_at(task_id, project, provider, u, now())
    }

    /// Como `insert_usage`, marcando o turno: todas as linhas de um mesmo turno
    /// (uma por modelo) levam o mesmo `turn`.
    pub fn insert_usage_turn(&self, task_id: i64, project: &str, provider: &str, u: &TokenUsage, turn: i64) -> rusqlite::Result<i64> {
        self.insert_usage_full(task_id, project, provider, u, now(), Some(turn))
    }

    /// Como `insert_usage`, com data explícita (importação/testes).
    pub fn insert_usage_at(&self, task_id: i64, project: &str, provider: &str, u: &TokenUsage, at: i64) -> rusqlite::Result<i64> {
        self.insert_usage_full(task_id, project, provider, u, at, None)
    }

    /// Data e turno explícitos.
    pub fn insert_usage_full(
        &self,
        task_id: i64,
        project: &str,
        provider: &str,
        u: &TokenUsage,
        at: i64,
        turn: Option<i64>,
    ) -> rusqlite::Result<i64> {
        let c = self.c();
        c.execute(
            "INSERT INTO usage(task_id, project, provider, model, input_tokens, output_tokens, cache_read, cache_write, cost_usd, created_at, turn)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                task_id,
                project,
                provider,
                u.model,
                to_i(u.input_tokens),
                to_i(u.output_tokens),
                to_i(u.cache_read),
                to_i(u.cache_write),
                u.cost_usd,
                at,
                turn
            ],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Tarefas agendadas (id, JSON de `schedules::Schedule`), na ordem de criação.
    pub fn list_schedules(&self) -> rusqlite::Result<Vec<(i64, String)>> {
        let c = self.c();
        let mut st = c.prepare("SELECT id, data FROM schedules ORDER BY id")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    pub fn insert_schedule(&self, data: &str) -> rusqlite::Result<i64> {
        let c = self.c();
        c.execute("INSERT INTO schedules(data) VALUES (?1)", [data])?;
        Ok(c.last_insert_rowid())
    }

    /// false se o agendamento não existe mais.
    pub fn update_schedule(&self, id: i64, data: &str) -> rusqlite::Result<bool> {
        Ok(self.c().execute("UPDATE schedules SET data=?2 WHERE id=?1", params![id, data])? > 0)
    }

    pub fn delete_schedule(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self.c().execute("DELETE FROM schedules WHERE id=?1", [id])? > 0)
    }

    /// Grava uma pendência vinda do celular, ou devolve a que já está lá.
    ///
    /// A `idempotency_key` é única: o aparelho pode reenviar o mesmo item quantas
    /// vezes a rede obrigar sem duplicar nada. O segundo envio não atualiza a
    /// linha — devolve o estado em que ela está, que é justamente o que o
    /// celular precisa saber. O `received_at` é do computador de propósito: o
    /// relógio do aparelho entra como `created_at_device` e não ordena nada.
    pub fn outbox_receive(&self, p: &OutboxIncoming, now: i64) -> rusqlite::Result<OutboxRecord> {
        // O `c()` sai de escopo antes do `outbox_by_key`: o mutex do banco não é
        // reentrante, e segurá-lo aqui trava o processo em vez de dar erro.
        self.c().execute(
            "INSERT OR IGNORE INTO outbox(idempotency_key, local_id, device_id, payload_version,
                 project_hint, title, body, created_at_device, received_at, updated_at, state)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?9,'awaiting_review')",
            params![
                p.idempotency_key,
                p.local_id,
                p.device_id,
                p.payload_version,
                p.project_hint,
                p.title,
                p.body,
                p.created_at_device,
                now
            ],
        )?;
        self.outbox_by_key(&p.idempotency_key)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)
    }

    pub fn outbox_by_key(&self, key: &str) -> rusqlite::Result<Option<OutboxRecord>> {
        self.c()
            .query_row(&format!("{OUTBOX_SELECT} WHERE idempotency_key=?1"), [key], outbox_row)
            .optional()
    }

    pub fn outbox_get(&self, id: i64) -> rusqlite::Result<Option<OutboxRecord>> {
        self.c().query_row(&format!("{OUTBOX_SELECT} WHERE id=?1"), [id], outbox_row).optional()
    }

    /// Pendências alteradas depois do cursor `(updated_at, id)`, em ordem.
    ///
    /// O cursor é o par, não só o tempo: duas linhas podem ser atualizadas no
    /// mesmo segundo, e paginar só por tempo pularia uma delas.
    pub fn outbox_since(&self, depois_de: (i64, i64), limite: usize) -> rusqlite::Result<Vec<OutboxRecord>> {
        let c = self.c();
        let mut st = c.prepare(&format!(
            "{OUTBOX_SELECT} WHERE (updated_at, id) > (?1, ?2) ORDER BY updated_at, id LIMIT ?3"
        ))?;
        let rows = st.query_map(params![depois_de.0, depois_de.1, limite as i64], outbox_row)?;
        rows.collect()
    }

    /// Pendências em um estado, da mais recente para a mais antiga.
    pub fn outbox_list(&self, state: Option<&str>, limite: usize) -> rusqlite::Result<Vec<OutboxRecord>> {
        let c = self.c();
        match state {
            Some(s) => {
                let mut st =
                    c.prepare(&format!("{OUTBOX_SELECT} WHERE state=?1 ORDER BY id DESC LIMIT ?2"))?;
                let v = st.query_map(params![s, limite as i64], outbox_row)?.collect();
                v
            }
            None => {
                let mut st = c.prepare(&format!("{OUTBOX_SELECT} ORDER BY id DESC LIMIT ?1"))?;
                let v = st.query_map(params![limite as i64], outbox_row)?.collect();
                v
            }
        }
    }

    /// Muda o estado de uma pendência. `false` quando ela não existe.
    pub fn outbox_set_state(
        &self,
        id: i64,
        state: &str,
        task_id: Option<i64>,
        note: Option<&str>,
        now: i64,
    ) -> rusqlite::Result<bool> {
        Ok(self.c().execute(
            "UPDATE outbox SET state=?2, task_id=COALESCE(?3, task_id), note=?4, updated_at=?5 WHERE id=?1",
            params![id, state, task_id, note, now],
        )? > 0)
    }

    /// Configuração do auto-work de um projeto (JSON).
    pub fn get_autowork(&self, project: &str) -> rusqlite::Result<Option<String>> {
        self.c().query_row("SELECT settings FROM autowork WHERE project=?1", [project], |r| r.get(0)).optional()
    }

    pub fn set_autowork(&self, project: &str, settings: &str) -> rusqlite::Result<()> {
        self.c().execute(
            "INSERT INTO autowork(project, settings) VALUES (?1,?2) ON CONFLICT(project) DO UPDATE SET settings=excluded.settings",
            params![project, settings],
        )?;
        Ok(())
    }

    pub fn list_autowork(&self) -> rusqlite::Result<Vec<(String, String)>> {
        let c = self.c();
        let mut st = c.prepare("SELECT project, settings FROM autowork ORDER BY project")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    /// Linhas brutas de consumo no intervalo (para agregações por dia/provedor em `metrics`).
    pub fn usage_rows(&self, range: TimeRange) -> rusqlite::Result<Vec<UsageRow>> {
        let (a, b) = range.bounds();
        let c = self.c();
        let mut st = c.prepare(
            "SELECT task_id, project, provider, model, input_tokens, output_tokens, cache_read, cache_write, cost_usd, created_at, turn
             FROM usage WHERE created_at >= ?1 AND created_at < ?2 ORDER BY created_at, id",
        )?;
        let rows = st.query_map([a, b], |r| {
            Ok(UsageRow {
                task_id: r.get(0)?,
                project: r.get(1)?,
                provider: r.get(2)?,
                usage: TokenUsage {
                    model: r.get(3)?,
                    input_tokens: r.get::<_, i64>(4)?.max(0) as u64,
                    output_tokens: r.get::<_, i64>(5)?.max(0) as u64,
                    cache_read: r.get::<_, i64>(6)?.max(0) as u64,
                    cache_write: r.get::<_, i64>(7)?.max(0) as u64,
                    cost_usd: r.get(8)?,
                },
                created_at: r.get(9)?,
                turn: r.get(10)?,
            })
        })?;
        rows.collect()
    }

    /// Consumo agregado por projeto/provedor/modelo no intervalo.
    pub fn usage_by_project(&self, range: TimeRange) -> rusqlite::Result<Vec<ProjectUsage>> {
        let (a, b) = range.bounds();
        let c = self.c();
        let mut st = c.prepare(
            "SELECT project, provider, model, SUM(input_tokens), SUM(output_tokens), SUM(cache_read), SUM(cache_write),
                    SUM(cost_usd),
                    COUNT(DISTINCT task_id || CASE WHEN turn IS NULL THEN ':s' || created_at ELSE ':t' || turn END)
             FROM usage WHERE created_at >= ?1 AND created_at < ?2
             GROUP BY project, provider, model ORDER BY project, provider, model",
        )?;
        let rows = st.query_map([a, b], |r| {
            Ok(ProjectUsage {
                project: r.get(0)?,
                provider: r.get(1)?,
                model: r.get(2)?,
                input_tokens: r.get::<_, i64>(3)?.max(0) as u64,
                output_tokens: r.get::<_, i64>(4)?.max(0) as u64,
                cache_read: r.get::<_, i64>(5)?.max(0) as u64,
                cache_write: r.get::<_, i64>(6)?.max(0) as u64,
                reported_cost_usd: r.get(7)?,
                turns: r.get::<_, i64>(8)?.max(0) as u64,
            })
        })?;
        rows.collect()
    }
}

fn event_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<EventRecord> {
    Ok(EventRecord {
        id: r.get(0)?,
        task_id: r.get(1)?,
        kind: r.get(2)?,
        payload: r.get(3)?,
        created_at: r.get(4)?,
        subagent: r.get(5)?,
    })
}

/// Valor de `task_id` do trabalho que não nasceu de conversa nenhuma. É um
/// sentinela, e não `NULL`, porque no SQLite dois `NULL` não conflitam entre si:
/// a chave `(task_id, id)` deixaria de ser única e cada gravação de um servidor
/// viraria uma linha nova em vez de atualizar a dele.
const SEM_CONVERSA: i64 = -1;

fn bg_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BackgroundTask> {
    let conversa: i64 = r.get(0)?;
    let metadata: Option<String> = r.get(16)?;
    Ok(BackgroundTask {
        conversa: (conversa != SEM_CONVERSA).then(|| conversa.max(0) as u64),
        project: r.get(17)?,
        id: r.get(1)?,
        parent_task_id: r.get(2)?,
        root_task_id: r.get(3)?,
        origin: Origem::parse(&r.get::<_, String>(4)?),
        kind: Tipo::parse(&r.get::<_, String>(5)?),
        status: BackgroundTaskState::parse(&r.get::<_, String>(6)?),
        session_id: r.get(7)?,
        process_id: r.get(8)?,
        created_at: r.get::<_, i64>(9)?.max(0) as u64,
        started_at: r.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u64),
        updated_at: r.get::<_, i64>(11)?.max(0) as u64,
        finished_at: r.get::<_, Option<i64>>(12)?.map(|v| v.max(0) as u64),
        summary: r.get(13)?,
        motivo: r.get(14)?,
        solto: r.get::<_, i64>(15)? != 0,
        metadata: metadata
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(serde_json::Value::Null),
    })
}

fn task_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRecord> {
    Ok(TaskRecord {
        id: r.get(0)?,
        project: r.get(1)?,
        provider: r.get(2)?,
        prompt: r.get(3)?,
        state: r.get(4)?,
        created_at: r.get(5)?,
        workdir: r.get(6)?,
        session_id: r.get(7)?,
        model: r.get(8)?,
        mode: r.get(9)?,
        provider_state: r.get(10)?,
        handoff: r.get::<_, Option<i64>>(11)?.unwrap_or(0) != 0,
        context: r.get(12)?,
        access: r.get(13)?,
        archived: r.get::<_, Option<i64>>(14)?.unwrap_or(0) != 0,
        fork_of: r.get(15)?,
        title: r.get(16)?,
        title_auto: r.get::<_, Option<i64>>(17)?.unwrap_or(0) != 0,
        titulo_automatico: r.get(18)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WAL sozinho não basta: NORMAL evita um fsync por transação e o
    /// busy_timeout faz a segunda conexão esperar em vez de dar "database is locked".
    #[test]
    fn pragmas_de_concorrencia_ligados() {
        let db = Db::open_in_memory().unwrap();
        let c = db.c();
        let sincrono: i64 = c.query_row("PRAGMA synchronous", [], |r| r.get(0)).unwrap();
        let espera: i64 = c.query_row("PRAGMA busy_timeout", [], |r| r.get(0)).unwrap();
        assert_eq!((sincrono, espera), (1, 5000));
    }

    #[test]
    fn settings_by_prefix_filters_and_escapes() {
        let db = Db::open_in_memory().unwrap();
        db.set_setting("ratelimit.claude.seven_day", Some("a")).unwrap();
        db.set_setting("ratelimit.opencode.five_hour", Some("b")).unwrap();
        db.set_setting("tema", Some("escuro")).unwrap();
        let got = db.settings_by_prefix("ratelimit.").unwrap();
        assert_eq!(
            got,
            vec![
                ("ratelimit.claude.seven_day".to_string(), "a".to_string()),
                ("ratelimit.opencode.five_hour".to_string(), "b".to_string()),
            ]
        );
        // `_` e `%` são curingas no LIKE: aqui têm de valer como letra.
        db.set_setting("a_b", Some("x")).unwrap();
        db.set_setting("axb", Some("y")).unwrap();
        assert_eq!(db.settings_by_prefix("a_b").unwrap(), vec![("a_b".to_string(), "x".to_string())]);
    }

    #[test]
    fn build_history_keeps_last_n() {
        let db = Db::open_in_memory().unwrap();
        let mut ids = Vec::new();
        for n in 0..5 {
            let rec = BuildRecord { project: "p".into(), label: "cargo build".into(), cmdline: "cargo build".into(), origin: "ide".into(), state: "running".into(), started_at: n, ..Default::default() };
            ids.push(db.insert_build(&rec).unwrap());
        }
        db.insert_build(&BuildRecord { project: "q".into(), state: "running".into(), started_at: 9, ..Default::default() }).unwrap();
        let done = BuildRecord { id: ids[4], project: "p".into(), state: "ok".into(), exit_code: Some(0), ended_at: Some(10), artifact_path: Some("x.exe".into()), artifact_size: Some(3), ..Default::default() };
        db.finish_build(&done, 3).unwrap();
        let list = db.list_builds(Some("p"), 10).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!((list[0].id, list[0].state.as_str(), list[0].artifact_size), (ids[4], "ok", Some(3)));
        assert_eq!(db.list_builds(None, 10).unwrap().len(), 4);
        assert_eq!(db.close_stale_builds().unwrap(), 3);
    }

    #[test]
    fn roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let id = db.insert_task(Some(7), "/p", "claude", "faça x", "Queued").unwrap();
        assert_eq!(id, 7);
        db.update_task_state(7, "Completed").unwrap();
        db.set_task_session(7, "sess").unwrap();
        db.set_task_workdir(7, "/wt").unwrap();
        db.insert_event(7, "Text", "\"oi\"").unwrap();
        db.insert_event(7, "Result", "{}").unwrap();
        let t = db.list_tasks().unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].state, "Completed");
        assert_eq!(t[0].session_id.as_deref(), Some("sess"));
        assert_eq!(db.get_task(7).unwrap().unwrap().workdir.as_deref(), Some("/wt"));
        assert!(db.get_task(8).unwrap().is_none());
        assert_eq!(db.max_task_id().unwrap(), 7);
        db.insert_event_sub(7, "Text", "\"sub\"", Some("toolu_1")).unwrap();
        db.insert_event_sub(7, "Text", "\"outro\"", Some("toolu_2")).unwrap();
        let e = db.list_events(7).unwrap();
        assert_eq!(e.len(), 4);
        assert_eq!(e[0].kind, "Text");
        assert_eq!(e[0].subagent, None);
        assert_eq!(e[2].subagent.as_deref(), Some("toolu_1"));
        let sub = db.list_subagent_events(7, "toolu_1").unwrap();
        assert_eq!(sub.len(), 1);
        assert_eq!(sub[0].payload, "\"sub\"");
        assert!(db.list_subagent_events(8, "toolu_1").unwrap().is_empty());
        assert_eq!(db.get_autowork("/p").unwrap(), None);
        db.set_autowork("/p", "{}").unwrap();
        db.set_autowork("/p", "{\"enabled\":true}").unwrap();
        assert_eq!(db.get_autowork("/p").unwrap().as_deref(), Some("{\"enabled\":true}"));
        assert_eq!(db.list_autowork().unwrap().len(), 1);
    }

    #[test]
    fn delete_task_keeps_usage_and_never_reuses_id() {
        let db = Db::open_in_memory().unwrap();
        db.insert_task(Some(1), "/p", "claude", "a", "Completed").unwrap();
        db.insert_task(Some(2), "/p", "claude", "b", "Discarded").unwrap();
        db.set_task_provider(2, "opencode", Some("s"), Some("m"), "{\"claude\":{}}", true).unwrap();
        db.insert_event(2, "Text", "\"oi\"").unwrap();
        db.insert_event_sub(2, "Text", "\"sub\"", Some("toolu_1")).unwrap();
        db.insert_event(1, "Text", "\"fica\"").unwrap();
        let u = TokenUsage { input_tokens: 10, model: Some("x".into()), ..Default::default() };
        db.insert_usage_turn(2, "/p", "claude", &u, 5).unwrap();

        assert!(db.delete_task(2).unwrap());
        assert!(db.get_task(2).unwrap().is_none());
        assert!(db.list_events(2).unwrap().is_empty());
        assert!(db.list_subagent_events(2, "toolu_1").unwrap().is_empty());
        // A outra tarefa fica intacta.
        assert_eq!(db.list_tasks().unwrap().len(), 1);
        assert_eq!(db.list_events(1).unwrap().len(), 1);
        // O consumo continua nas métricas, com o id original.
        let rows = db.usage_rows(TimeRange::all()).unwrap();
        assert_eq!((rows.len(), rows[0].task_id, rows[0].usage.input_tokens), (1, 2, 10));
        assert_eq!(db.usage_by_project(TimeRange::all()).unwrap()[0].turns, 1);
        // O id 2 não volta a ser usado, nem depois de excluir a 1 e de sumir o consumo.
        assert_eq!(db.max_task_id().unwrap(), 2);
        assert!(db.delete_task(1).unwrap());
        assert!(!db.delete_task(1).unwrap());
        db.c().execute("DELETE FROM usage", []).unwrap();
        assert_eq!(db.max_task_id().unwrap(), 2);
    }

    #[test]
    fn usage_aggregation() {
        let db = Db::open_in_memory().unwrap();
        let u = |i, m: &str, c| TokenUsage {
            input_tokens: i,
            output_tokens: 10,
            cache_read: 1,
            cache_write: 2,
            model: Some(m.into()),
            cost_usd: c,
        };
        db.insert_usage_at(1, "/a", "claude", &u(100, "sonnet", Some(0.5)), 1_000).unwrap();
        db.insert_usage_at(2, "/a", "claude", &u(50, "sonnet", Some(0.25)), 2_000).unwrap();
        db.insert_usage_at(3, "/b", "opencode", &u(7, "x", None), 3_000).unwrap();
        let all = db.usage_by_project(TimeRange::all()).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].project, "/a");
        assert_eq!(all[0].input_tokens, 150);
        assert_eq!(all[0].output_tokens, 20);
        assert_eq!(all[0].turns, 2);
        assert_eq!(all[0].reported_cost_usd, Some(0.75));
        assert_eq!(all[1].reported_cost_usd, None);
        let r = db.usage_by_project(TimeRange { from: Some(1_500), to: Some(3_000) }).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].input_tokens, 50);
        assert_eq!(db.usage_rows(TimeRange::all()).unwrap().len(), 3);
    }

    /// Um turno que usa dois modelos grava duas linhas, mas é um turno só.
    #[test]
    fn one_turn_two_models_is_one_turn() {
        let db = Db::open_in_memory().unwrap();
        let u = |m: &str| TokenUsage { input_tokens: 5, model: Some(m.into()), ..Default::default() };
        db.insert_usage_turn(1, "/a", "claude", &u("opus"), 77).unwrap();
        db.insert_usage_turn(1, "/a", "claude", &u("haiku"), 77).unwrap();
        db.insert_usage_turn(1, "/a", "claude", &u("opus"), 78).unwrap();
        let rows = db.usage_rows(TimeRange::all()).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].turn, Some(77));
        let keys: std::collections::HashSet<_> = rows.iter().map(UsageRow::turn_key).collect();
        assert_eq!(keys.len(), 2);
        // Por modelo: opus participou de 2 turnos, haiku de 1.
        let by = db.usage_by_project(TimeRange::all()).unwrap();
        let turns = |m: &str| by.iter().find(|r| r.model.as_deref() == Some(m)).unwrap().turns;
        assert_eq!((turns("opus"), turns("haiku")), (2, 1));
    }

    fn pendencia(chave: &str, titulo: &str) -> OutboxIncoming {
        OutboxIncoming {
            idempotency_key: chave.into(),
            local_id: format!("local-{chave}"),
            device_id: "aparelho".into(),
            payload_version: 1,
            project_hint: None,
            title: titulo.into(),
            body: String::new(),
            created_at_device: Some(1),
        }
    }

    /// O celular reenvia o mesmo item quando a rede cai no meio do envio. O
    /// segundo envio tem que devolver a linha que já existe, não criar outra —
    /// e não pode reabrir uma pendência que já foi despachada.
    #[test]
    fn reenvio_da_mesma_pendencia_nao_duplica_nem_reabre() {
        let db = Db::open_in_memory().unwrap();
        let a = db.outbox_receive(&pendencia("k1", "arrumar o rodapé"), 100).unwrap();
        assert_eq!(a.state, "awaiting_review");
        assert_eq!(a.received_at, 100);

        db.outbox_set_state(a.id, "dispatched", Some(42), None, 200).unwrap();

        // Mesmo chave, título diferente, hora diferente: nada muda.
        let b = db.outbox_receive(&pendencia("k1", "outro texto"), 300).unwrap();
        assert_eq!(b.id, a.id);
        assert_eq!(b.title, "arrumar o rodapé");
        assert_eq!(b.state, "dispatched");
        assert_eq!(b.task_id, Some(42));
        assert_eq!(db.outbox_list(None, 10).unwrap().len(), 1);
    }

    /// Duas pendências atualizadas no mesmo segundo: paginar só pelo tempo
    /// pularia uma. O cursor é o par `(updated_at, id)`.
    #[test]
    fn o_cursor_nao_pula_linha_atualizada_no_mesmo_segundo() {
        let db = Db::open_in_memory().unwrap();
        let a = db.outbox_receive(&pendencia("k1", "um"), 100).unwrap();
        let b = db.outbox_receive(&pendencia("k2", "dois"), 100).unwrap();
        let c = db.outbox_receive(&pendencia("k3", "três"), 101).unwrap();

        let tudo = db.outbox_since((0, 0), 10).unwrap();
        assert_eq!(tudo.iter().map(|r| r.id).collect::<Vec<_>>(), vec![a.id, b.id, c.id]);

        // Parando no primeiro, o segundo (mesmo segundo) ainda vem.
        let resto = db.outbox_since((a.updated_at, a.id), 10).unwrap();
        assert_eq!(resto.iter().map(|r| r.id).collect::<Vec<_>>(), vec![b.id, c.id]);
    }

    /// Banco antigo, sem a coluna `turn`: migra e as linhas antigas contam pelo segundo.
    #[test]
    fn migrates_usage_without_turn() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("u.db");
        {
            let c = Connection::open(&p).unwrap();
            c.execute_batch(
                "CREATE TABLE usage(id INTEGER PRIMARY KEY AUTOINCREMENT, task_id INTEGER NOT NULL, project TEXT NOT NULL,
                 provider TEXT NOT NULL, model TEXT, input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
                 cache_read INTEGER NOT NULL, cache_write INTEGER NOT NULL, cost_usd REAL, created_at INTEGER NOT NULL);
                 INSERT INTO usage(task_id, project, provider, model, input_tokens, output_tokens, cache_read, cache_write, created_at)
                 VALUES (1,'/a','claude','opus',1,1,0,0,100), (1,'/a','claude','haiku',1,1,0,0,100), (1,'/a','claude','opus',1,1,0,0,200);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        let rows = db.usage_rows(TimeRange::all()).unwrap();
        assert!(rows.iter().all(|r| r.turn.is_none()));
        let keys: std::collections::HashSet<_> = rows.iter().map(UsageRow::turn_key).collect();
        assert_eq!(keys.len(), 2);
        drop(db);
        assert_eq!(Db::open(&p).unwrap().usage_rows(TimeRange::all()).unwrap().len(), 3);
    }

    #[test]
    fn archiving_is_batched_and_keeps_fork_mark() {
        let db = Db::open_in_memory().unwrap();
        let a = db.insert_task(None, "/p", "claude", "um", "Completed").unwrap();
        let b = db.insert_task(None, "/p", "claude", "dois", "Completed").unwrap();
        let c = db.insert_task(None, "/p", "claude", "três", "Completed").unwrap();
        // Tarefa nova nunca nasce arquivada nem como ramo.
        assert!(!db.get_task(a).unwrap().unwrap().archived);
        assert_eq!(db.get_task(a).unwrap().unwrap().fork_of, None);
        // Lote inteiro numa chamada; lista vazia não escreve nada.
        assert_eq!(db.set_tasks_archived(&[a, b], true).unwrap(), 2);
        assert_eq!(db.set_tasks_archived(&[], true).unwrap(), 0);
        let flag = |id: i64| db.get_task(id).unwrap().unwrap().archived;
        assert_eq!((flag(a), flag(b), flag(c)), (true, true, false));
        // Desarquivar o mesmo lote desfaz tudo.
        assert_eq!(db.set_tasks_archived(&[a, b], false).unwrap(), 2);
        assert_eq!((flag(a), flag(b)), (false, false));
        // O ramo guarda a tarefa de origem; as demais ficam sem marca.
        db.set_task_fork_of(b, Some(a)).unwrap();
        assert_eq!(db.get_task(b).unwrap().unwrap().fork_of, Some(a));
        assert_eq!(db.get_task(c).unwrap().unwrap().fork_of, None);
        assert_eq!(db.list_tasks().unwrap().len(), 3);
    }

    #[test]
    fn titulo_em_dobro_e_consertado_ao_abrir() {
        assert_eq!(sem_repeticao("Erro do GParted ao aumentar partição NTFSErro do GParted ao aumentar partição NT").as_deref(), Some("Erro do GParted ao aumentar partição NTFS"));
        assert_eq!(sem_repeticao("Login do app celularLogin do app celular").as_deref(), Some("Login do app celular"));
        assert_eq!(sem_repeticao("Login do app celular"), None);
        assert_eq!(sem_repeticao("abc abc abc abc"), None, "repetição separada por espaço é texto de verdade");

        let pasta = std::env::temp_dir().join(format!("argus-db-titulo-{}", std::process::id()));
        let arquivo = pasta.join("t.db");
        {
            let db = Db::open(&arquivo).unwrap();
            let id = db.insert_task(None, "/p", "claude", "x", "done").unwrap();
            db.set_task_title(id, Some("Cálculo do ICMS STCálculo do ICMS"), true, Some("Cálculo do ICMS STCálculo do ICMS")).unwrap();
        }
        let db = Db::open(&arquivo).unwrap();
        let t: String = db.c().query_row("SELECT title FROM tasks", [], |r| r.get(0)).unwrap();
        assert_eq!(t, "Cálculo do ICMS ST");
        drop(db);
        let _ = std::fs::remove_dir_all(&pasta);
    }

    #[test]
    fn migrates_old_schema() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("h.db");
        {
            let c = Connection::open(&p).unwrap();
            c.execute_batch(
                "CREATE TABLE tasks(id INTEGER PRIMARY KEY, project TEXT NOT NULL, provider TEXT NOT NULL,
                 prompt TEXT NOT NULL, state TEXT NOT NULL, created_at INTEGER NOT NULL);
                 INSERT INTO tasks VALUES(1,'/p','claude','x','Completed',0);
                 CREATE TABLE events(id INTEGER PRIMARY KEY AUTOINCREMENT, task_id INTEGER NOT NULL,
                 kind TEXT NOT NULL, payload TEXT NOT NULL, created_at INTEGER NOT NULL);
                 INSERT INTO events(task_id, kind, payload, created_at) VALUES(1,'Text','antigo',0);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        let t = db.get_task(1).unwrap().unwrap();
        assert_eq!(t.session_id, None);
        // Colunas novas da tarefa: modelo, modo de trabalho, estado por provedor e resumo pendente.
        assert_eq!((t.model.clone(), t.mode.clone(), t.provider_state.clone(), t.handoff), (None, None, None, false));
        db.set_task_model(1, Some("sonnet")).unwrap();
        db.set_task_mode(1, "Direct").unwrap();
        db.set_task_provider(1, "opencode", None, Some("a/b"), "{\"claude\":{}}", true).unwrap();
        let t = db.get_task(1).unwrap().unwrap();
        assert_eq!((t.provider.as_str(), t.model.as_deref(), t.mode.as_deref()), ("opencode", Some("a/b"), Some("Direct")));
        assert_eq!((t.session_id.clone(), t.provider_state.as_deref(), t.handoff), (None, Some("{\"claude\":{}}"), true));
        assert_eq!(t.access, None);
        // Colunas novas da migração: a tarefa antiga não nasce arquivada nem como ramo.
        assert!(!t.archived);
        assert_eq!(t.fork_of, None);
        db.set_task_access(1, "bypass").unwrap();
        assert_eq!(db.get_task(1).unwrap().unwrap().access.as_deref(), Some("bypass"));
        db.set_task_handoff(1, false).unwrap();
        assert!(!db.get_task(1).unwrap().unwrap().handoff);
        // A tabela de preferências também nasce na migração.
        assert_eq!(db.get_setting("work_mode").unwrap(), None);
        db.set_setting("work_mode", Some("Direct")).unwrap();
        db.set_setting("work_mode", Some("Isolated")).unwrap();
        assert_eq!(db.get_setting("work_mode").unwrap().as_deref(), Some("Isolated"));
        db.set_setting("work_mode", None).unwrap();
        assert_eq!(db.get_setting("work_mode").unwrap(), None);
        db.set_task_session(1, "s").unwrap();
        // Eventos antigos continuam legíveis, sem subagente; os novos aceitam a coluna.
        db.insert_event_sub(1, "Text", "\"novo\"", Some("toolu_1")).unwrap();
        let e = db.list_events(1).unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].subagent, None);
        assert_eq!(e[1].subagent.as_deref(), Some("toolu_1"));
        // Reabrir não tenta criar a coluna de novo.
        drop(db);
        assert_eq!(Db::open(&p).unwrap().list_events(1).unwrap().len(), 2);
    }

    #[test]
    fn indice_conteudo_indexa_pedido_e_resposta() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .insert_task(None, "/projeto", "claude", "Corrigir o bug do login", "Queued")
            .unwrap();
        let payload = serde_json::to_string(&crate::agents::provider::AgentEvent::User(
            "Corrigir o bug do login".into(),
        ))
        .unwrap();
        db.insert_event(id, "User", &payload).unwrap();
        let payload = serde_json::to_string(&crate::agents::provider::AgentEvent::Text(
            "O bug estava na validação".into(),
        ))
        .unwrap();
        db.insert_event(id, "Text", &payload).unwrap();
        // Só o resultado de ferramenta não entra.
        db.insert_event(id, "ToolResult", "{\"ok\":true,\"output\":\"x\"}").unwrap();
        db.indexar_conteudo().unwrap();
        let hits = db.buscar_conteudo("bug", None).unwrap();
        assert!(hits.iter().any(|h| h.tarefa == id as i64 && h.projeto == "/projeto"));
        assert!(hits.iter().any(|h| h.texto.contains("O bug estava na validação")));
        // Filtro por projeto.
        assert!(db.buscar_conteudo("bug", Some("/outro")).unwrap().is_empty());
        // Sem match.
        assert!(db.buscar_conteudo("zzz", None).unwrap().is_empty());
    }
}
