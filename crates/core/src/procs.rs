//! Servidores vinculados a sessões/terminais.
//!
//! Rastreia a árvore de processos de cada dono (turno do agente ou terminal do PTY),
//! detecta portas TCP em LISTEN desses processos e permite derrubá-los.
//!
//! - Árvore: poll (~2 s) com `sysinfo`, descendentes por parent pid. PIDs vistos
//!   enquanto o pai vivia ficam guardados: no Windows um filho órfão mantém o parent
//!   pid antigo (que pode até ser reutilizado), então só a memória garante o vínculo.
//! - Portas: Windows via `netstat -ano` (parse independente de idioma); unix via
//!   `lsof -nP -iTCP -sTCP:LISTEN -Fpn`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Dono de uma árvore de processos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id")]
pub enum Owner {
    /// Sessão do agente (id da tarefa).
    Session(u64),
    /// Terminal do PTY (id da sessão de terminal).
    Terminal(u64),
}

impl Owner {
    pub fn label(&self) -> String {
        match self {
            Owner::Session(id) => format!("Sessão #{id}"),
            Owner::Terminal(id) => format!("Terminal {id}"),
        }
    }
}

/// Como o servidor foi ligado ao dono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServerSource {
    /// Descende do processo que o Argus lançou: é da sessão/terminal, sem dúvida.
    Session,
    /// Está rodando na pasta do projeto de uma sessão, mas fora da árvore dela.
    /// Acontece com agente que executa por daemon (opencode) e com servidor que
    /// você mesmo subiu na pasta. Por isso a lista mostra a diferença.
    Folder,
}

impl ServerSource {
    pub fn label(self) -> &'static str {
        match self {
            ServerSource::Session => "da sessão",
            ServerSource::Folder => "detectado pela pasta",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub pid: u32,
    pub name: String,
    pub cmdline: String,
    pub port: u16,
    pub url: String,
    pub owner: Owner,
    /// Segundos desde a época Unix.
    pub started_at: u64,
    /// Diretório de trabalho (para reiniciar), se conhecido.
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    /// De onde veio o vínculo com o dono.
    #[serde(default = "ServerSource::session")]
    pub source: ServerSource,
    /// Túnel publicando esta porta na internet, quando houver.
    #[serde(default)]
    pub exposure: Option<crate::tunnels::Exposure>,
}

impl ServerSource {
    fn session() -> Self {
        ServerSource::Session
    }
}

/// Processo vivo da árvore de um dono (tarefas em segundo plano da sessão).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnedProc {
    pub pid: u32,
    /// Servidor MCP aberto pelo agente (a tela agrupa à parte).
    #[serde(default)]
    pub mcp: bool,
    pub parent: Option<u32>,
    pub name: String,
    pub cmdline: String,
    /// Segundos desde a época Unix.
    pub started_at: u64,
    /// Porta TCP em LISTEN, se o processo for um servidor conhecido.
    pub port: Option<u16>,
}

/// Uma linha da tabela de processos (independente do `sysinfo`, para testes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcRow {
    pub pid: u32,
    pub parent: Option<u32>,
    pub name: String,
    pub cmdline: String,
    pub started_at: u64,
    pub cwd: Option<PathBuf>,
}

/// Fonte de dados do sistema (real ou falsa nos testes).
pub trait ProcSource: Send + Sync {
    fn processes(&self) -> Vec<ProcRow>;
    /// (pid, porta) em LISTEN.
    fn listening(&self) -> Vec<(u32, u16)>;
}

// ---------------------------------------------------------------- parsers

/// Parse de `netstat -ano -p tcp` / `-p tcpv6` (Windows). Não depende do idioma:
/// linha em escuta = 5 colunas e endereço remoto terminando em `:0`.
pub fn parse_netstat(out: &str) -> Vec<(u32, u16)> {
    let mut v = Vec::new();
    for l in out.lines() {
        let c: Vec<&str> = l.split_whitespace().collect();
        if c.len() != 5 || !c[0].eq_ignore_ascii_case("TCP") || !c[2].ends_with(":0") {
            continue;
        }
        let port = c[1].rsplit(':').next().and_then(|p| p.parse::<u16>().ok());
        let pid = c[4].parse::<u32>().ok();
        if let (Some(port), Some(pid)) = (port, pid) {
            if pid != 0 && !v.contains(&(pid, port)) {
                v.push((pid, port));
            }
        }
    }
    v
}

/// Parse de `lsof -nP -iTCP -sTCP:LISTEN -Fpn` (unix).
pub fn parse_lsof(out: &str) -> Vec<(u32, u16)> {
    let mut v = Vec::new();
    let mut pid = None;
    for l in out.lines() {
        if let Some(p) = l.strip_prefix('p') {
            pid = p.parse::<u32>().ok();
        } else if let (Some(n), Some(pid)) = (l.strip_prefix('n'), pid) {
            if let Some(port) = n.rsplit(':').next().and_then(|p| p.parse::<u16>().ok()) {
                if !v.contains(&(pid, port)) {
                    v.push((pid, port));
                }
            }
        }
    }
    v
}

/// PIDs descendentes de `root` (inclui o próprio, se existir).
///
/// No Windows o parent pid de um órfão continua apontando para o pai morto, e esse
/// número pode ser reutilizado por outro processo. Um filho de verdade nunca começa
/// antes do pai: a ligação só vale com `filho.started_at >= pai.started_at`. Sem isso
/// a árvore do agente "adotava" processos alheios (WebView2, o próprio Argus, conhost).
pub fn descendants(root: u32, rows: &[ProcRow]) -> HashSet<u32> {
    let start: HashMap<u32, u64> = rows.iter().map(|r| (r.pid, r.started_at)).collect();
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for r in rows {
        if let Some(p) = r.parent {
            let older_parent = start.get(&p).is_some_and(|ps| *ps <= r.started_at);
            if p != r.pid && older_parent {
                children.entry(p).or_default().push(r.pid);
            }
        }
    }
    let mut out = HashSet::new();
    let mut stack = vec![root];
    while let Some(p) = stack.pop() {
        if !out.insert(p) {
            continue;
        }
        if let Some(cs) = children.get(&p) {
            stack.extend(cs.iter().copied());
        }
    }
    out
}

/// Caminho normalizado para comparação: sem `\\?\`, barras `/`, minúsculas,
/// sem barra final.
fn norm_path(s: &str) -> String {
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    s.replace('\\', "/").to_lowercase().trim_end_matches('/').to_string()
}

/// `path` é `dir` ou está dentro dele (ambos normalizados).
fn inside(path: &str, dir: &str) -> bool {
    path == dir || path.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
}

/// A linha de comando (normalizada) cita `dir` ou algo dentro dele.
fn cmdline_mentions(cmd: &str, dir: &str) -> bool {
    let mut from = 0;
    while let Some(i) = cmd[from..].find(dir) {
        let end = from + i + dir.len();
        match cmd[end..].chars().next() {
            None | Some('/') | Some('"') | Some('\'') | Some(' ') | Some('\t') => return true,
            _ => from = end,
        }
    }
    false
}

/// Processos que prendem o worktree `dir` e podem ser encerrados:
/// - PIDs já vinculados ao dono (`owned`, a árvore do processo da tarefa), exceto
///   os que sabidamente rodam fora de `dir` (cwd conhecido e fora dele);
/// - qualquer processo cujo cwd está dentro de `dir`;
/// - qualquer processo cuja linha de comando cita `dir` (ou caminho dentro dele).
///
/// `exclude` (o próprio Argus) nunca entra. Caminho curto demais (raiz) não casa nada.
pub fn worktree_pids(rows: &[ProcRow], owned: &HashSet<u32>, dir: &Path, exclude: u32) -> Vec<u32> {
    let d = norm_path(&dir.to_string_lossy());
    let depth = d.split('/').filter(|c| !c.is_empty()).count();
    if depth < 2 {
        return Vec::new();
    }
    let mut out: Vec<u32> = rows
        .iter()
        .filter(|r| r.pid != exclude && r.pid != 0)
        .filter(|r| {
            let cwd = r.cwd.as_ref().map(|c| norm_path(&c.to_string_lossy())).filter(|c| !c.is_empty());
            let cwd_in = cwd.as_deref().is_some_and(|c| inside(c, &d));
            let by_owner = owned.contains(&r.pid) && cwd.as_deref().map_or(true, |c| inside(c, &d));
            cwd_in || by_owner || cmdline_mentions(&norm_path(&r.cmdline), &d)
        })
        .map(|r| r.pid)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

// ---------------------------------------------------------------- fonte real

/// Fonte real: `sysinfo` + netstat/lsof.
pub struct SystemSource {
    sys: Mutex<Option<sysinfo::System>>,
}

impl Default for SystemSource {
    fn default() -> Self {
        Self { sys: Mutex::new(sysinfo::System::new().ok()) }
    }
}

impl ProcSource for SystemSource {
    fn processes(&self) -> Vec<ProcRow> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
        let mut g = self.sys.lock().unwrap_or_else(|e| e.into_inner());
        let Some(sys) = g.as_mut() else { return Vec::new() };
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cmd(UpdateKind::OnlyIfNotSet).with_cwd(UpdateKind::OnlyIfNotSet),
        );
        sys.processes()
            .values()
            .map(|p| ProcRow {
                pid: p.pid().as_u32(),
                parent: p.parent().map(|x| x.as_u32()),
                name: p.name().to_string_lossy().into_owned(),
                cmdline: p.cmd().iter().map(|s| s.to_string_lossy()).collect::<Vec<_>>().join(" "),
                started_at: p.start_time(),
                cwd: p.cwd().map(Path::to_path_buf),
            })
            .collect()
    }

    fn listening(&self) -> Vec<(u32, u16)> {
        #[cfg(windows)]
        {
            // Fallback sem a crate `windows` no core (GetExtendedTcpTable): netstat.
            let mut v = Vec::new();
            for proto in ["tcp", "tcpv6"] {
                if let Some((_, out)) = crate::agents::provider::run_capture(Path::new("netstat"), &["-ano", "-p", proto]) {
                    for x in parse_netstat(&out) {
                        if !v.contains(&x) {
                            v.push(x);
                        }
                    }
                }
            }
            v
        }
        #[cfg(not(windows))]
        {
            crate::agents::provider::run_capture(Path::new("lsof"), &["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"])
                .map(|(_, o)| parse_lsof(&o))
                .unwrap_or_default()
        }
    }
}

/// Processos que nunca são tarefa do agente: a casca do console (conhost), o
/// WebView2 e o próprio Argus. Se aparecerem na árvore é por vínculo errado.
pub fn is_host_noise(name: &str) -> bool {
    let n = name.to_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    matches!(n, "conhost" | "msedgewebview2" | "argus-desktop" | "argus")
}

/// Linha de comando de um servidor MCP (ex.: `docker mcp gateway run`, `foo-mcp`).
pub fn is_mcp(cmdline: &str) -> bool {
    let c = cmdline.to_lowercase();
    c.split(|ch: char| !ch.is_alphanumeric()).any(|w| w == "mcp" || w == "modelcontextprotocol")
}

// ---------------------------------------------------------------- rastreador

#[derive(Default)]
struct Inner {
    /// Raízes registradas (pid -> dono, start_time visto ao registrar ou no 1º poll).
    roots: HashMap<u32, (Owner, Option<u64>)>,
    /// Todo PID já visto na árvore de um dono (com o start_time, contra reuso de PID).
    known: HashMap<u32, (Owner, u64)>,
    /// Pasta de trabalho de cada dono: adota servidor que roda nela mesmo fora da árvore.
    dirs: HashMap<Owner, PathBuf>,
    /// Endereço público já descoberto de cada túnel, por PID (evita bater na API a cada poll).
    tunnel_urls: HashMap<u32, String>,
    servers: Vec<ServerInfo>,
    /// Processos vivos das árvores rastreadas, no último poll.
    owned: Vec<TrackedProc>,
    rev: u64,
}

/// Processo vivo da árvore de um dono (para reconhecer builds rodando em terminais e sessões).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrackedProc {
    pub pid: u32,
    /// Quem o criou. Permite ligar um processo à execução do ancestral dele —
    /// um build é uma corrente (`npm` → `cargo` → `rustc`), e cada elo que
    /// termina não significa que o build acabou.
    pub parent: Option<u32>,
    pub owner: Owner,
    pub cmdline: String,
    pub cwd: Option<PathBuf>,
    pub started_at: u64,
}

/// Forma comparável de um caminho: barras iguais, sem barra no fim e, no
/// Windows, sem diferença de caixa e sem o prefixo `\\?\` que o `canonicalize`
/// acrescenta (sem tirar isso, a pasta registrada nunca batia com o `cwd` que o
/// sistema informa — era o motivo de o servidor do projeto não ser adotado).
fn dir_key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.strip_prefix("//?/UNC/").map(|r| format!("//{r}")).unwrap_or_else(|| s.strip_prefix("//?/").unwrap_or(&s).to_string());
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// Dono cuja pasta contém `cwd`: a mais específica (pasta dentro de pasta) e,
/// com duas sessões na mesma pasta, a mais recente — o empate precisa ser
/// sempre o mesmo, senão o servidor trocaria de dono a cada poll.
fn owner_of_dir(dirs: &HashMap<Owner, PathBuf>, cwd: Option<&Path>) -> Option<Owner> {
    let cwd = dir_key(cwd?);
    dirs.iter()
        .filter(|(_, dir)| {
            let d = dir_key(dir);
            cwd == d || cwd.starts_with(&format!("{d}/"))
        })
        .max_by_key(|(owner, dir)| {
            let id = match owner {
                Owner::Session(id) | Owner::Terminal(id) => *id,
            };
            (dir_key(dir).len(), id)
        })
        .map(|(owner, _)| *owner)
}

/// Túneis no ar, por porta local publicada. `urls` guarda o endereço já
/// descoberto de cada PID: a API local só é consultada enquanto não se sabe.
fn find_tunnels(
    rows: &[ProcRow],
    listen: &[(u32, u16)],
    urls: &mut HashMap<u32, String>,
) -> HashMap<u16, crate::tunnels::Exposure> {
    use crate::tunnels;
    let mut out: HashMap<u16, tunnels::Exposure> = HashMap::new();
    for r in rows {
        let Some(kind) = tunnels::kind_of(&r.cmdline) else { continue };
        let local = tunnels::target_port(&r.cmdline);
        // A porta que o próprio túnel escuta é por onde a API dele responde.
        let metrics = listen.iter().find(|(pid, _)| *pid == r.pid).map(|(_, port)| *port);
        let url = match urls.get(&r.pid) {
            Some(u) => Some(u.clone()),
            None => {
                let found = tunnels::public_url(kind, metrics, local);
                if let Some(u) = &found {
                    urls.insert(r.pid, u.clone());
                }
                found
            }
        };
        if let Some(port) = local {
            out.insert(port, tunnels::Exposure { kind, label: kind.label().to_string(), pid: r.pid, url });
        }
    }
    out
}

/// Rastreador de processos/servidores. Clonável (compartilhado).
#[derive(Clone)]
pub struct ProcTracker {
    inner: Arc<Mutex<Inner>>,
    src: Arc<dyn ProcSource>,
}

impl ProcTracker {
    pub fn new(src: Arc<dyn ProcSource>) -> Self {
        Self { inner: Arc::new(Mutex::new(Inner::default())), src }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Vincula a árvore de `pid` a `owner`.
    pub fn track(&self, pid: u32, owner: Owner) {
        let st = self.src.processes().into_iter().find(|r| r.pid == pid).map(|r| r.started_at);
        self.lock().roots.insert(pid, (owner, st));
    }

    /// Diz em que pasta `owner` trabalha. Com isso o rastreador também adota
    /// servidor que escuta rodando dentro dela, mesmo fora da árvore do dono —
    /// é o caso do agente que executa comandos por um daemon próprio (opencode),
    /// cujos processos não são descendentes do que o Argus lançou.
    pub fn track_dir(&self, owner: Owner, dir: impl Into<PathBuf>) {
        let dir = dir.into();
        let dir = dir.canonicalize().unwrap_or(dir);
        self.lock().dirs.insert(owner, dir);
    }

    /// Contador que muda a cada alteração da lista de servidores.
    pub fn rev(&self) -> u64 {
        self.lock().rev
    }

    /// Atualiza a árvore e os servidores. Devolve a lista nova.
    pub fn poll(&self) -> Vec<ServerInfo> {
        let rows = self.src.processes();
        let by_pid: HashMap<u32, &ProcRow> = rows.iter().map(|r| (r.pid, r)).collect();
        let mut g = self.lock();
        // Raízes mortas (ou com o PID reutilizado) saem; os PIDs conhecidos continuam valendo.
        g.roots.retain(|pid, (_, st)| match (by_pid.get(pid), *st) {
            (None, _) => false,
            (Some(r), Some(s)) => r.started_at == s,
            (Some(_), None) => true,
        });
        for (pid, (_, st)) in g.roots.iter_mut() {
            if st.is_none() {
                *st = by_pid.get(pid).map(|r| r.started_at);
            }
        }
        let me = std::process::id();
        let roots: Vec<(u32, Owner)> = g.roots.iter().map(|(p, (o, _))| (*p, *o)).collect();
        for (root, owner) in roots {
            for pid in descendants(root, &rows) {
                if pid == me {
                    continue;
                }
                if let Some(r) = by_pid.get(&pid) {
                    g.known.entry(pid).or_insert((owner, r.started_at));
                }
            }
        }
        // Esquece PIDs mortos ou reutilizados (start_time diferente).
        g.known.retain(|pid, (_, st)| by_pid.get(pid).is_some_and(|r| r.started_at == *st));
        let owned: Vec<TrackedProc> = g
            .known
            .iter()
            .filter_map(|(pid, (owner, _))| {
                let r = by_pid.get(pid)?;
                Some(TrackedProc {
                    pid: *pid,
                    parent: r.parent,
                    owner: *owner,
                    cmdline: r.cmdline.clone(),
                    cwd: r.cwd.clone(),
                    started_at: r.started_at,
                })
            })
            .collect();
        g.owned = owned;
        drop(g);

        let has_work = {
            let g = self.lock();
            !g.known.is_empty() || !g.dirs.is_empty()
        };
        let listen = if has_work { self.src.listening() } else { Vec::new() };
        let mut g = self.lock();
        let mut servers: Vec<ServerInfo> = listen
            .iter()
            .filter_map(|&(pid, port)| {
                let r = by_pid.get(&pid)?;
                let (owner, source) = match g.known.get(&pid) {
                    Some((owner, _)) => (*owner, ServerSource::Session),
                    // Fora da árvore: vale se estiver rodando na pasta de alguém.
                    None => (owner_of_dir(&g.dirs, r.cwd.as_deref())?, ServerSource::Folder),
                };
                Some(ServerInfo {
                    pid,
                    name: r.name.clone(),
                    cmdline: r.cmdline.clone(),
                    port,
                    url: format!("http://localhost:{port}"),
                    owner,
                    started_at: r.started_at,
                    cwd: r.cwd.clone(),
                    source,
                    exposure: None,
                })
            })
            .collect();
        servers.sort_by_key(|s| (s.port, s.pid));
        let tunnels = find_tunnels(&rows, &listen, &mut g.tunnel_urls);
        for s in servers.iter_mut() {
            s.exposure = tunnels.get(&s.port).cloned();
        }
        // Esquece o endereço de túnel que já morreu.
        g.tunnel_urls.retain(|pid, _| by_pid.contains_key(pid));
        if servers != g.servers {
            g.servers = servers.clone();
            g.rev += 1;
        }
        servers
    }

    pub fn servers(&self) -> Vec<ServerInfo> {
        self.lock().servers.clone()
    }

    pub fn servers_of(&self, owner: Owner) -> Vec<ServerInfo> {
        self.lock().servers.iter().filter(|s| s.owner == owner).cloned().collect()
    }

    /// Processos vivos de `owner`: descendentes atuais das raízes dele mais os
    /// órfãos já vinculados (mesmo start_time). As raízes (o próprio processo
    /// do agente/terminal) ficam de fora. Ordem: início, depois PID.
    pub fn processes_of(&self, owner: Owner) -> Vec<OwnedProc> {
        let rows = self.src.processes();
        let g = self.lock();
        let by_pid: HashMap<u32, &ProcRow> = rows.iter().map(|r| (r.pid, r)).collect();
        let roots: HashSet<u32> = g
            .roots
            .iter()
            .filter(|(p, (o, st))| *o == owner && by_pid.get(p).is_some_and(|r| st.map_or(true, |s| s == r.started_at)))
            .map(|(p, _)| *p)
            .collect();
        let mut pids: HashSet<u32> = HashSet::new();
        for root in &roots {
            pids.extend(descendants(*root, &rows));
        }
        for r in &rows {
            if g.known.get(&r.pid).is_some_and(|(o, st)| *o == owner && *st == r.started_at) {
                pids.insert(r.pid);
            }
        }
        let me = std::process::id();
        let mut out: Vec<OwnedProc> = rows
            .iter()
            .filter(|r| pids.contains(&r.pid) && !roots.contains(&r.pid) && r.pid != me && !is_host_noise(&r.name))
            .map(|r| OwnedProc {
                pid: r.pid,
                mcp: is_mcp(&r.cmdline),
                parent: r.parent,
                name: r.name.clone(),
                cmdline: r.cmdline.clone(),
                started_at: r.started_at,
                port: g.servers.iter().find(|s| s.pid == r.pid).map(|s| s.port),
            })
            .collect();
        out.sort_by_key(|p| (p.started_at, p.pid));
        out
    }

    /// Processos vivos das árvores rastreadas (do último poll).
    pub fn owned(&self) -> Vec<TrackedProc> {
        self.lock().owned.clone()
    }

    /// PID raiz registrado para `owner` (ex.: o processo de um terminal).
    pub fn root_of(&self, owner: Owner) -> Option<u32> {
        self.lock().roots.iter().find(|(_, (o, _))| *o == owner).map(|(p, _)| *p)
    }

    /// Dono de um PID conhecido.
    pub fn owner_of(&self, pid: u32) -> Option<Owner> {
        self.lock().known.get(&pid).map(|(o, _)| *o)
    }

    /// `kill(pid)` seria aceito (a interface usa para não oferecer o que falharia).
    pub fn can_kill(&self, pid: u32) -> bool {
        self.owner_of(pid).is_some() || self.listed(pid)
    }

    /// O PID aparece na lista de servidores: o próprio servidor (inclusive o
    /// adotado pela pasta) ou o túnel que publica um deles.
    fn listed(&self, pid: u32) -> bool {
        self.lock().servers.iter().any(|s| s.pid == pid || s.exposure.as_ref().is_some_and(|e| e.pid == pid))
    }

    /// Mata a árvore de `pid` (só PIDs rastreados ou listados, por segurança).
    pub fn kill(&self, pid: u32) -> anyhow::Result<()> {
        // Descrição antes de matar: depois do `retain` o servidor já saiu da
        // lista e o evento sairia só com o PID, que não diz o que caiu.
        let alvo = self.lock().servers.iter().find(|s| s.pid == pid).map(|s| (s.name.clone(), s.port, s.cwd.clone()));
        let r = (|| -> anyhow::Result<()> {
            if self.owner_of(pid).is_none() && !self.listed(pid) {
                anyhow::bail!("processo {pid} não pertence a nenhuma sessão");
            }
            kill_tree(pid)
        })();
        audit_proc("processo.encerrou", pid, alvo, &r);
        r?;
        let mut g = self.lock();
        g.servers.retain(|s| s.pid != pid);
        // Túnel derrubado: o servidor continua, sem o selo de exposto.
        for s in g.servers.iter_mut() {
            if s.exposure.as_ref().is_some_and(|e| e.pid == pid) {
                s.exposure = None;
            }
        }
        g.tunnel_urls.remove(&pid);
        g.rev += 1;
        Ok(())
    }

    /// Derruba todos os servidores de `owner`. Devolve quantos.
    pub fn stop_all(&self, owner: Owner) -> usize {
        let pids: HashSet<u32> = self.servers_of(owner).into_iter().map(|s| s.pid).collect();
        pids.iter().filter(|p| self.kill(**p).is_ok()).count()
    }

    /// Encerra os processos que prendem o worktree `dir` da sessão `owner`
    /// (critério em `worktree_pids`). Devolve os PIDs encerrados.
    pub fn kill_in_dir(&self, owner: Owner, dir: &Path) -> Vec<u32> {
        self.poll();
        let rows = self.src.processes();
        let owned: HashSet<u32> =
            self.lock().known.iter().filter(|(_, (o, _))| *o == owner).map(|(p, _)| *p).collect();
        let pids = worktree_pids(&rows, &owned, dir, std::process::id());
        // Um `taskkill /T` no pai já leva os filhos: o erro dos seguintes é esperado.
        let killed: Vec<u32> = pids.into_iter().filter(|p| kill_tree(*p).is_ok()).collect();
        if !killed.is_empty() {
            let mut g = self.lock();
            g.servers.retain(|s| !killed.contains(&s.pid));
            g.rev += 1;
        }
        killed
    }

    /// Esquece um dono (ex.: terminal fechado).
    pub fn forget(&self, owner: Owner) {
        let mut g = self.lock();
        g.roots.retain(|_, (o, _)| *o != owner);
        g.known.retain(|_, (o, _)| *o != owner);
        g.dirs.remove(&owner);
        g.servers.retain(|s| s.owner != owner);
        g.rev += 1;
    }

    /// Inicia o poll em segundo plano (thread própria, a cada `every`).
    pub fn start_polling(&self, every: Duration) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("procs-poll".into()).spawn(move || loop {
            let has_work = {
                let g = me.lock();
                !g.roots.is_empty() || !g.known.is_empty() || !g.dirs.is_empty() || !g.servers.is_empty()
            };
            if has_work {
                me.poll();
            }
            std::thread::sleep(every);
        });
    }
}

/// Rastreador global (fonte real, poll de 2 s iniciado no primeiro uso).
pub fn tracker() -> &'static ProcTracker {
    static T: OnceLock<ProcTracker> = OnceLock::new();
    T.get_or_init(|| {
        let t = ProcTracker::new(Arc::new(SystemSource::default()));
        t.start_polling(Duration::from_secs(2));
        t
    })
}

/// Mata `pid` e todos os descendentes.
pub fn kill_tree(pid: u32) -> anyhow::Result<()> {
    #[cfg(windows)]
    let r = crate::agents::provider::run_capture(Path::new("taskkill"), &["/PID", &pid.to_string(), "/T", "/F"]);
    #[cfg(not(windows))]
    let r = {
        // Filhos primeiro (pkill -P), depois o próprio.
        let _ = crate::agents::provider::run_capture(Path::new("pkill"), &["-KILL", "-P", &pid.to_string()]);
        crate::agents::provider::run_capture(Path::new("kill"), &["-KILL", &pid.to_string()])
    };
    match r {
        Some((true, _)) => Ok(()),
        Some((false, out)) => anyhow::bail!("falha ao encerrar {pid}: {}", out.trim()),
        None => anyhow::bail!("falha ao encerrar {pid}"),
    }
}

/// Reinicia um servidor: mata a árvore e roda a mesma linha de comando no mesmo cwd,
/// vinculada ao mesmo dono. Só funciona quando o comando foi capturado.
pub fn restart(s: &ServerInfo) -> anyhow::Result<u32> {
    let parts = split_cmdline(&s.cmdline);
    let (prog, args) = parts.split_first().ok_or_else(|| anyhow::anyhow!("linha de comando desconhecida"))?;
    let _ = kill_tree(s.pid);
    let mut cmd = std::process::Command::new(prog);
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Some(cwd) = &s.cwd {
        cmd.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let spawned = cmd.spawn();
    audit_proc("servidor.reiniciou", s.pid, Some((s.name.clone(), s.port, s.cwd.clone())), &spawned.as_ref().map_err(|e| anyhow::anyhow!("{e}")));
    let child = spawned?;
    let pid = child.id();
    tracker().track(pid, s.owner);
    Ok(pid)
}

/// Início/parada/reinício de processo ou servidor na trilha (7.2, 6º item).
///
/// Ator `user`: a parada e o reinício de servidor partem sempre de um clique na
/// interface ou do fechamento da sessão. Quando o Argus derruba sozinho (o
/// `stop_all` do fim de uma conversa), o que muda é só o PID — a ação continua
/// tendo sido pedida por quem encerrou a conversa.
fn audit_proc(
    action: &str,
    pid: u32,
    alvo: Option<(String, u16, Option<PathBuf>)>,
    r: &anyhow::Result<impl Sized>,
) {
    use crate::audit::{ActorType, Decision, Event, Origin};
    let mut e = Event::new(ActorType::User, Origin::Desktop, action)
        .resource("processo", pid.to_string())
        .decision(Decision::Allowed)
        .outcome_of(r);
    if let Some((label, port, cwd)) = alvo {
        e = e.detail("servidor", label).detail("porta", port as i64);
        if let Some(c) = cwd {
            // O servidor roda numa subpasta (`mini-erp\api\`); o projeto da
            // trilha é a pasta do repositório, e a subpasta vai no detalhe.
            let projeto = projeto_da_pasta(&c);
            if projeto != c {
                e = e.detail("pasta", c.to_string_lossy().into_owned());
            }
            e = e.project(projeto.to_string_lossy().into_owned());
        }
    }
    crate::audit::log(e);
}

/// Pasta do projeto que contém `dir`: o primeiro ancestral (inclusive ele)
/// com `.git`, `AGENTS.md`, `CLAUDE.md` ou `.argus`. Sem nenhum, o próprio `dir`.
fn projeto_da_pasta(dir: &Path) -> PathBuf {
    const MARCAS: [&str; 4] = [".git", "AGENTS.md", "CLAUDE.md", ".argus"];
    dir.ancestors()
        .find(|a| MARCAS.iter().any(|m| a.join(m).exists()))
        .map(Path::to_path_buf)
        .unwrap_or_else(|| dir.to_path_buf())
}

/// Divide uma linha de comando respeitando aspas duplas.
pub fn split_cmdline(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut q, mut any) = (Vec::new(), String::new(), false, false);
    for c in s.chars() {
        match c {
            '"' => {
                q = !q;
                any = true;
            }
            c if c.is_whitespace() && !q => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

// ---------------------------------------------------------------- comandos permitidos

/// "Comandos permitidos ao agente" por projeto. Com `acceptEdits` o Bash do claude é
/// bloqueado; cada entrada vira `--allowedTools "Bash(<padrão>)"`. Vazio por padrão.
fn allowed_store() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static S: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(load_allowed().unwrap_or_default()))
}

fn allowed_file() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("ARGUS_ALLOWED_TOOLS") {
        return Some(PathBuf::from(p));
    }
    Some(crate::paths::data_dir()?.join("allowed_tools.json"))
}

fn load_allowed() -> Option<HashMap<String, Vec<String>>> {
    serde_json::from_str(&std::fs::read_to_string(allowed_file()?).ok()?).ok()
}

fn key(project: &Path) -> String {
    project.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_ascii_lowercase()
}

pub fn allowed_commands(project: &Path) -> Vec<String> {
    allowed_store().lock().unwrap_or_else(|e| e.into_inner()).get(&key(project)).cloned().unwrap_or_default()
}

pub fn set_allowed_commands(project: &Path, cmds: Vec<String>) -> anyhow::Result<()> {
    let cmds: Vec<String> = cmds.into_iter().map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
    // Alteração de configuração de segurança (7.2, 9º item): esta lista é o que
    // o agente pode rodar sem perguntar. Vai a lista inteira, antes e depois —
    // são nomes de comando, não segredo, e sem o "antes" o evento não diz o que
    // foi afrouxado.
    let antes = allowed_commands(project);
    crate::audit::log(
        crate::audit::Event::new(
            crate::audit::ActorType::User,
            crate::audit::Origin::Desktop,
            "permissao.comandos_alterou",
        )
        .project(project.to_string_lossy().into_owned())
        .resource("politica", "comandos_liberados")
        .decision(crate::audit::Decision::Allowed)
        .detail("antes", antes.join(" · "))
        .detail("depois", cmds.join(" · ")),
    );
    let snapshot = {
        let mut m = allowed_store().lock().unwrap_or_else(|e| e.into_inner());
        if cmds.is_empty() {
            m.remove(&key(project));
        } else {
            m.insert(key(project), cmds);
        }
        m.clone()
    };
    if let Some(f) = allowed_file() {
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(f, serde_json::to_string_pretty(&snapshot)?)?;
    }
    Ok(())
}

/// Argumentos `--allowedTools` para a lista dada. Entradas já no formato
/// `Ferramenta(...)` passam direto; o resto vira `Bash(<cmd>)`.
pub fn allowed_tools_args(cmds: &[String]) -> Vec<String> {
    let tools: Vec<String> = cmds
        .iter()
        .map(|c| c.trim())
        .filter(|c| !c.is_empty())
        .map(|c| if c.ends_with(')') && c.contains('(') { c.to_string() } else { format!("Bash({c})") })
        .collect();
    if tools.is_empty() {
        return Vec::new();
    }
    let mut v = vec!["--allowedTools".to_string()];
    v.extend(tools);
    v
}

/// Acrescenta os comandos permitidos do projeto a um comando do `claude`.
pub fn apply_allowed_tools(mut spec: crate::agents::provider::CommandSpec, project: &Path) -> crate::agents::provider::CommandSpec {
    let is_claude = Path::new(&spec.program)
        .file_stem()
        .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("claude"));
    if is_claude {
        spec.args.extend(allowed_tools_args(&allowed_commands(project)));
    }
    spec
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servidor_em_subpasta_e_do_projeto_com_git() {
        let g = tempfile::tempdir().unwrap();
        let api = g.path().join("mini-erp/api");
        std::fs::create_dir_all(&api).unwrap();
        std::fs::create_dir_all(g.path().join("mini-erp/.git")).unwrap();
        assert_eq!(projeto_da_pasta(&api), g.path().join("mini-erp"));
        let solta = g.path().join("solta");
        std::fs::create_dir_all(&solta).unwrap();
        // Sem marca em nenhum ancestral dentro do temporário, sobe até achar
        // ou devolve a própria pasta: nunca devolve vazio.
        assert!(solta.starts_with(projeto_da_pasta(&solta)));
    }

    const NETSTAT: &str = "
Conexões ativas

  Proto  Endereço local         Endereço externo       Estado          PID
  TCP    0.0.0.0:135            0.0.0.0:0              ESCUTANDO       1100
  TCP    0.0.0.0:5173           0.0.0.0:0              LISTENING       4242
  TCP    127.0.0.1:5173         127.0.0.1:50000        ESTABLISHED     4242
  TCP    [::]:3000              [::]:0                 LISTENING       777
  TCP    [::1]:3000             [::]:0                 LISTENING       777
  TCP    0.0.0.0:445            0.0.0.0:0              LISTENING       0
";

    #[test]
    fn netstat_fixture() {
        assert_eq!(parse_netstat(NETSTAT), vec![(1100, 135), (4242, 5173), (777, 3000)]);
    }

    #[test]
    fn lsof_fixture() {
        let out = "p321\nf12\nn*:8080\np99\nf3\nn127.0.0.1:5432\nn[::1]:5432\n";
        assert_eq!(parse_lsof(out), vec![(321, 8080), (99, 5432)]);
    }

    fn row(pid: u32, parent: Option<u32>, st: u64) -> ProcRow {
        ProcRow { pid, parent, name: format!("p{pid}"), cmdline: format!("cmd {pid}"), started_at: st, cwd: None }
    }

    struct Fake {
        rows: Mutex<Vec<ProcRow>>,
        listen: Mutex<Vec<(u32, u16)>>,
    }
    impl ProcSource for Fake {
        fn processes(&self) -> Vec<ProcRow> {
            self.rows.lock().unwrap().clone()
        }
        fn listening(&self) -> Vec<(u32, u16)> {
            self.listen.lock().unwrap().clone()
        }
    }

    #[test]
    fn processes_of_owner() {
        let fake = Arc::new(Fake {
            rows: Mutex::new(vec![row(100, None, 1), row(101, Some(100), 2), row(102, Some(101), 3), row(200, None, 4), row(201, Some(200), 5)]),
            listen: Mutex::new(vec![(102, 5173)]),
        });
        let t = ProcTracker::new(fake.clone());
        t.track(100, Owner::Session(7));
        t.track(200, Owner::Terminal(1));
        t.poll();
        let p = t.processes_of(Owner::Session(7));
        // Sem a raiz (o próprio agente), ordenado pelo início.
        assert_eq!(p.iter().map(|x| x.pid).collect::<Vec<_>>(), [101, 102]);
        assert_eq!(p[1].port, Some(5173));
        assert_eq!(p[0].port, None);
        // O pai acompanha cada processo rastreado: é com ele que a tela de
        // builds liga um `rustc` ao `cargo` que o chamou, em vez de achar que a
        // execução acabou quando um elo da corrente morre.
        let owned = t.owned();
        let pai = |pid: u32| owned.iter().find(|x| x.pid == pid).and_then(|x| x.parent);
        assert_eq!(pai(102), Some(101));
        assert_eq!(pai(101), Some(100));

        // Órfão continua listado depois que a raiz morre.
        fake.rows.lock().unwrap().retain(|r| r.pid != 100 && r.pid != 101);
        t.poll();
        assert_eq!(t.processes_of(Owner::Session(7)).iter().map(|x| x.pid).collect::<Vec<_>>(), [102]);
        assert!(t.processes_of(Owner::Session(8)).is_empty());
    }

    fn named(pid: u32, parent: Option<u32>, st: u64, name: &str, cmd: &str) -> ProcRow {
        ProcRow { pid, parent, name: name.into(), cmdline: cmd.into(), started_at: st, cwd: None }
    }

    fn in_dir(mut r: ProcRow, dir: &Path) -> ProcRow {
        r.cwd = Some(dir.to_path_buf());
        r
    }

    /// Caso real (opencode): o agente manda os comandos para um daemon próprio,
    /// que já existia antes do Argus. O servidor e o túnel nascem na árvore do
    /// daemon, não na do processo lançado aqui — a pasta do projeto é o que
    /// permite reconhecê-los, e eles entram marcados como "pela pasta".
    #[test]
    fn adopts_the_server_running_in_the_project_folder() {
        let proj = std::path::PathBuf::from(if cfg!(windows) { r"C:\dev\manga-engine" } else { "/dev/manga-engine" });
        let fora = proj.parent().unwrap().join("outro");
        let fake = Arc::new(Fake {
            rows: Mutex::new(vec![
                // A árvore que o Argus lançou (o cliente do agente).
                named(100, None, 10, "opencode.exe", "opencode run --format json"),
                // A árvore do daemon, que nasceu antes e não desce da raiz acima.
                named(900, None, 1, "opencode.exe", "opencode serve --service"),
                in_dir(named(901, Some(900), 20, "node.exe", "node apps/web/dist/server.js"), &proj),
                named(902, Some(900), 21, "cloudflared.exe", "cloudflared.exe tunnel --url http://127.0.0.1:4173"),
                // Servidor de outra pasta: não é desta sessão.
                in_dir(named(950, Some(900), 22, "node.exe", "node outro.js"), &fora),
            ]),
            listen: Mutex::new(vec![(901, 4173), (950, 9999), (902, 20242)]),
        });
        let t = ProcTracker::new(fake.clone());
        t.track(100, Owner::Session(7));
        t.track_dir(Owner::Session(7), proj.clone());
        t.poll();

        let s = t.servers_of(Owner::Session(7));
        assert_eq!(s.iter().map(|x| x.port).collect::<Vec<_>>(), [4173], "só o servidor da pasta do projeto");
        assert_eq!(s[0].source, ServerSource::Folder);
        // O túnel é reconhecido pela linha de comando e vira selo da porta 4173.
        let e = s[0].exposure.as_ref().expect("túnel na porta 4173");
        assert_eq!((e.kind, e.pid), (crate::tunnels::TunnelKind::Cloudflared, 902));
        // Sem API local no teste, o endereço público fica desconhecido — mas a
        // exposição em si continua visível.
        assert_eq!(e.url, None);
        // A porta de métricas do próprio túnel não vira "servidor" da sessão.
        assert!(t.servers().iter().all(|x| x.port != 20242));

        // Servidor na árvore da sessão continua marcado como dela.
        fake.rows.lock().unwrap().push(in_dir(named(101, Some(100), 30, "node.exe", "node dev.js"), &proj));
        fake.listen.lock().unwrap().push((101, 5173));
        t.poll();
        let s = t.servers_of(Owner::Session(7));
        let dela = s.iter().find(|x| x.port == 5173).unwrap();
        assert_eq!(dela.source, ServerSource::Session);

        // Fim da sessão: nada dela fica para trás.
        t.forget(Owner::Session(7));
        t.poll();
        assert!(t.servers().is_empty());
    }

    /// Bug real: apareciam msedgewebview2, o argus-desktop instalado e conhost na
    /// sessão. Vinham de parent pid velho (reutilizado) e de PID de raiz reutilizado.
    #[test]
    fn session_never_lists_host_processes() {
        let fake = Arc::new(Fake {
            rows: Mutex::new(vec![
                named(500, Some(1), 100, "claude.exe", "claude -p"),
                named(501, Some(500), 101, "conhost.exe", "conhost.exe 0x4"),
                named(502, Some(500), 102, "docker.exe", "docker mcp gateway run"),
                named(503, Some(500), 105, "node.exe", "node server.js"),
                // Órfãos antigos cujo parent pid morto (500) foi reutilizado pelo agente.
                named(600, Some(500), 50, "msedgewebview2.exe", "msedgewebview2.exe --type=renderer"),
                named(601, Some(500), 60, "argus-desktop.exe", "argus-desktop.exe"),
                named(602, Some(500), 70, "node.exe", "node antigo.js"),
                // conhost filho legítimo pelo horário, mas é ruído.
                named(603, Some(503), 106, "conhost.exe", "conhost.exe"),
            ]),
            listen: Mutex::new(vec![]),
        });
        let t = ProcTracker::new(fake.clone());
        t.track(500, Owner::Session(1));
        t.poll();
        let p = t.processes_of(Owner::Session(1));
        assert_eq!(p.iter().map(|x| x.pid).collect::<Vec<_>>(), [502, 503]);
        assert!(p[0].mcp && !p[1].mcp);
        assert_eq!(t.owner_of(600), None);
        assert_eq!(t.owner_of(601), None);
        assert_eq!(t.owner_of(602), None);

        // O agente termina e o PID 500 é reutilizado pelo WebView2: a raiz cai e
        // os filhos do processo novo não entram na sessão.
        {
            let mut rows = fake.rows.lock().unwrap();
            rows.retain(|r| r.pid != 500);
            rows.push(named(500, Some(601), 200, "msedgewebview2.exe", "msedgewebview2.exe"));
            rows.push(named(700, Some(500), 201, "node.exe", "node do-webview.js"));
        }
        t.poll();
        let p = t.processes_of(Owner::Session(1));
        assert_eq!(p.iter().map(|x| x.pid).collect::<Vec<_>>(), [502, 503]);
        assert_eq!(t.owner_of(700), None);
        assert_eq!(t.root_of(Owner::Session(1)), None);
    }

    #[test]
    fn mcp_and_noise_detection() {
        assert!(is_mcp("docker mcp gateway run"));
        assert!(is_mcp("node screen-mirror-mcp/dist/cli.js"));
        assert!(!is_mcp("node vite --port 5173"));
        assert!(is_host_noise("Conhost.exe") && is_host_noise("msedgewebview2.exe") && !is_host_noise("node.exe"));
    }

    #[test]
    fn tree_descendants() {
        let rows = vec![row(1, None, 0), row(10, Some(1), 0), row(11, Some(10), 0), row(12, Some(11), 0), row(20, Some(2), 0)];
        let d = descendants(10, &rows);
        assert_eq!(d, [10, 11, 12].into_iter().collect());
    }

    #[test]
    fn owner_binding_survives_orphans() {
        let fake = Arc::new(Fake {
            rows: Mutex::new(vec![row(100, None, 1), row(101, Some(100), 2), row(102, Some(101), 3), row(200, None, 4), row(201, Some(200), 5)]),
            listen: Mutex::new(vec![(102, 5173), (201, 3000), (999, 80)]),
        });
        let t = ProcTracker::new(fake.clone());
        t.track(100, Owner::Session(7));
        t.track(200, Owner::Terminal(1));
        let s = t.poll();
        assert_eq!(s.len(), 2);
        assert_eq!(t.servers_of(Owner::Session(7))[0].port, 5173);
        assert_eq!(t.servers_of(Owner::Session(7))[0].url, "http://localhost:5173");
        assert_eq!(t.servers_of(Owner::Terminal(1))[0].pid, 201);
        assert_eq!(t.owned().len(), 5);
        assert_eq!(t.root_of(Owner::Terminal(1)), Some(200));

        // O claude encerra o turno: 100 e 101 morrem, 102 fica órfão (parent antigo).
        fake.rows.lock().unwrap().retain(|r| r.pid != 100 && r.pid != 101);
        t.poll();
        assert_eq!(t.owner_of(102), Some(Owner::Session(7)));
        assert_eq!(t.servers_of(Owner::Session(7)).len(), 1);

        // PID reutilizado por outro processo (start_time diferente): perde o vínculo.
        fake.rows.lock().unwrap().retain(|r| r.pid != 102);
        fake.rows.lock().unwrap().push(row(102, None, 99));
        t.poll();
        assert_eq!(t.owner_of(102), None);
        assert!(t.servers_of(Owner::Session(7)).is_empty());
    }

    #[test]
    fn kill_refuses_untracked() {
        let t = ProcTracker::new(Arc::new(Fake { rows: Mutex::new(vec![]), listen: Mutex::new(vec![]) }));
        assert!(t.kill(4).is_err());
    }

    #[test]
    fn worktree_pids_selects_only_worktree_processes() {
        let wt = Path::new(r"C:\Proj\.argus-worktrees\app-7");
        let mk = |pid: u32, cmd: &str, cwd: Option<&str>| ProcRow {
            pid,
            parent: None,
            name: format!("p{pid}"),
            cmdline: cmd.into(),
            started_at: 0,
            cwd: cwd.map(PathBuf::from),
        };
        let rows = vec![
            mk(1, "opencode serve", Some(r"C:\Proj\.argus-worktrees\app-7")), // cwd = worktree
            mk(2, "node x.js", Some(r"c:\proj\.argus-worktrees\APP-7\src\")), // cwd dentro (outra caixa)
            mk(3, r#"node "C:\Proj\.argus-worktrees\app-7\srv.js""#, Some(r"C:\")), // linha de comando cita
            mk(4, "node y.js", Some(r"C:\Proj\.argus-worktrees\app-70")), // prefixo parecido: fora
            mk(5, r"code C:\Proj\.argus-worktrees\app-70\a", None), // idem na linha de comando
            mk(6, "filho", None), // da sessão, cwd desconhecido
            mk(7, "filho", Some(r"C:\Outro")), // da sessão, mas roda fora
            mk(8, "explorer", Some(r"C:\Users")), // alheio
            mk(9, "argus", Some(r"C:\Proj\.argus-worktrees\app-7")), // o próprio Argus
            mk(10, r"\\?\C:\Proj\.argus-worktrees\app-7\bin\x.exe", None), // prefixo \\?\
        ];
        let owned: HashSet<u32> = [6, 7].into_iter().collect();
        assert_eq!(worktree_pids(&rows, &owned, wt, 9), vec![1, 2, 3, 6, 10]);
        // Raiz de disco nunca casa nada.
        assert!(worktree_pids(&rows, &owned, Path::new(r"C:\"), 9).is_empty());
    }

    #[test]
    fn allowed_tools() {
        assert!(allowed_tools_args(&[]).is_empty());
        let a = allowed_tools_args(&["npm run dev:*".into(), " ".into(), "Bash(cargo test:*)".into()]);
        assert_eq!(a, vec!["--allowedTools", "Bash(npm run dev:*)", "Bash(cargo test:*)"]);
    }

    #[test]
    fn split_cmd() {
        assert_eq!(split_cmdline(r#""C:\Program Files\node.exe" vite --port 5173"#), vec![r"C:\Program Files\node.exe", "vite", "--port", "5173"]);
    }
}
