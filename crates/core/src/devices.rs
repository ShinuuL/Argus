//! Celulares Android pelo Screen-Mirror, rodando como processo auxiliar (sidecar).
//!
//! Fase A da integração (ver `PENDENCIAS.md`): o Argus não reimplementa o ADB nem o
//! protocolo do scrcpy. Ele inicia `node src/cli.ts serve` do projeto Screen-Mirror,
//! sempre em `127.0.0.1` e numa porta livre escolhida aqui, confere a saúde por
//! `GET /api/meta` e encerra o processo quando a janela fecha ou o usuário pede.
//!
//! A interface embute o painel do próprio Screen-Mirror num iframe. Dentro do iframe a
//! origem é `127.0.0.1:<porta>`, então a validação de Host/Origin do Screen-Mirror (que
//! barra sites externos) continua valendo sem nenhuma mudança no projeto.
//!
//! Onde fica o Screen-Mirror, em ordem: `ARGUS_SCREEN_MIRROR`, a pasta salva em
//! `screen_mirror.json` (na pasta de dados do Argus) e `<pasta raiz>/Screen-Mirror`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::agents::provider::CommandSpec;

/// Variável que aponta a pasta do Screen-Mirror (tem prioridade sobre o resto).
pub const DIR_VAR: &str = "ARGUS_SCREEN_MIRROR";
/// Versão mínima do Node exigida pelo Screen-Mirror (`engines` do package.json).
pub const MIN_NODE: (u32, u32) = (22, 18);
const HOST: &str = "127.0.0.1";
const START_TIMEOUT: Duration = Duration::from_secs(20);

/// Estado do sidecar, como a interface vê.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorStatus {
    /// Pasta do Screen-Mirror encontrada (None = não configurado).
    pub dir: Option<PathBuf>,
    /// Versão do Node encontrada no PATH (None = ausente).
    pub node: Option<String>,
    /// Node presente, mas mais antigo que o mínimo.
    pub node_too_old: bool,
    /// `node_modules` ausente: falta `npm install` no Screen-Mirror.
    pub needs_install: bool,
    /// URL do painel quando o servidor está no ar.
    pub url: Option<String>,
    pub pid: Option<u32>,
    /// Último erro de inicialização ou saída inesperada.
    pub error: Option<String>,
    /// MCP do Screen-Mirror oferecido às conversas de agente.
    #[serde(default)]
    pub agents_mcp: bool,
}

/// Aparelho listado pelo Screen-Mirror (`GET /api/devices`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub serial: String,
    pub state: String,
    #[serde(default)]
    pub model: Option<String>,
    /// `usb` ou `wifi`.
    #[serde(default)]
    pub connection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DeviceList {
    pub devices: Vec<Device>,
    /// Seriais com espelhamento ativo.
    #[serde(default)]
    pub mirroring: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    dir: Option<PathBuf>,
    /// Oferecer o MCP do Screen-Mirror aos agentes (None = padrão, ligado).
    #[serde(default)]
    agents: Option<bool>,
}

struct Running {
    child: Child,
    port: u16,
}

/// Dono do processo do Screen-Mirror. Encerra o processo ao ser descartado.
pub struct ScreenMirror {
    config_file: Option<PathBuf>,
    running: Mutex<Option<Running>>,
    last_error: Mutex<Option<String>>,
}

impl ScreenMirror {
    /// `config_file`: onde a pasta escolhida pelo usuário fica salva (None = não salva).
    pub fn new(config_file: Option<PathBuf>) -> Self {
        Self { config_file, running: Mutex::new(None), last_error: Mutex::new(None) }
    }

    fn saved(&self) -> Saved {
        self.config_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Salva a pasta escolhida na interface (falha se não for um Screen-Mirror).
    pub fn set_dir(&self, dir: &Path) -> anyhow::Result<()> {
        if !is_screen_mirror(dir) {
            anyhow::bail!("{} não parece o projeto Screen-Mirror (faltam package.json ou src/cli.ts).", dir.display());
        }
        let file = self.config_file.as_ref().ok_or_else(|| anyhow::anyhow!("sem pasta de dados para salvar a configuração"))?;
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut saved = self.saved();
        saved.dir = Some(dir.to_path_buf());
        std::fs::write(file, serde_json::to_string_pretty(&saved)?)?;
        Ok(())
    }

    /// Liga/desliga o MCP do Screen-Mirror nas conversas de agente.
    pub fn set_agents(&self, on: bool) -> anyhow::Result<()> {
        let file = self.config_file.as_ref().ok_or_else(|| anyhow::anyhow!("sem pasta de dados para salvar a configuração"))?;
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut saved = self.saved();
        saved.agents = Some(on);
        std::fs::write(file, serde_json::to_string_pretty(&saved)?)?;
        Ok(())
    }

    /// Atualiza o que as conversas de agente recebem (chamar ao abrir a pasta raiz e
    /// depois de mudar a configuração). Devolve se o MCP ficou ligado.
    pub fn sync_agent_mcp(&self, root: Option<&Path>) -> bool {
        let dir = self.locate(root).filter(|_| self.saved().agents.unwrap_or(true));
        let claude_file = self.config_file.as_ref().and_then(|f| f.parent()).map(|d| d.join("mcp-screen-mirror.json"));
        set_agent_mcp(dir.as_deref(), claude_file.as_deref());
        dir.is_some()
    }

    /// Pasta do Screen-Mirror, pela ordem descrita no topo do módulo.
    pub fn locate(&self, root: Option<&Path>) -> Option<PathBuf> {
        let env = std::env::var_os(DIR_VAR).map(PathBuf::from);
        let candidates = [env, self.saved().dir, root.map(|r| r.join("Screen-Mirror"))];
        candidates.into_iter().flatten().find(|d| is_screen_mirror(d))
    }

    /// Porta do servidor, se estiver rodando (limpa o estado se o processo morreu).
    fn port(&self) -> Option<u16> {
        let mut guard = self.running.lock().unwrap();
        let exited = match guard.as_mut() {
            Some(r) => match r.child.try_wait() {
                Ok(Some(code)) => Some(format!("O Screen-Mirror encerrou sozinho ({code}).")),
                Ok(None) => return Some(r.port),
                Err(e) => Some(e.to_string()),
            },
            None => return None,
        };
        *guard = None;
        *self.last_error.lock().unwrap() = exited;
        None
    }

    pub fn status(&self, root: Option<&Path>) -> MirrorStatus {
        let dir = self.locate(root);
        let node = node_version();
        let node_too_old = node.as_deref().and_then(parse_version).is_some_and(|v| v < MIN_NODE);
        let needs_install = dir.as_ref().is_some_and(|d| !d.join("node_modules").is_dir());
        let port = self.port();
        let pid = self.running.lock().unwrap().as_ref().map(|r| r.child.id());
        MirrorStatus {
            dir,
            node,
            node_too_old,
            needs_install,
            url: port.map(|p| format!("http://{HOST}:{p}")),
            pid,
            error: self.last_error.lock().unwrap().clone(),
            agents_mcp: self.saved().agents.unwrap_or(true),
        }
    }

    /// Inicia o servidor (se já estiver no ar, só devolve o estado). Bloqueia até
    /// o `/api/meta` responder ou o tempo esgotar.
    pub fn start(&self, root: Option<&Path>) -> anyhow::Result<MirrorStatus> {
        if self.port().is_some() {
            return Ok(self.status(root));
        }
        let result = self.spawn(root);
        *self.last_error.lock().unwrap() = result.as_ref().err().map(|e| e.to_string());
        result?;
        Ok(self.status(root))
    }

    fn spawn(&self, root: Option<&Path>) -> anyhow::Result<()> {
        let dir = self.locate(root).ok_or_else(|| {
            anyhow::anyhow!("Screen-Mirror não encontrado. Escolha a pasta do projeto ou defina {DIR_VAR}.")
        })?;
        match node_version().as_deref().map(|v| (v, parse_version(v))) {
            None => anyhow::bail!("Node.js não encontrado no PATH (o Screen-Mirror precisa do {}.{} ou mais novo).", MIN_NODE.0, MIN_NODE.1),
            Some((v, Some(parsed))) if parsed < MIN_NODE => {
                anyhow::bail!("Node.js {v} é antigo demais; o Screen-Mirror precisa do {}.{} ou mais novo.", MIN_NODE.0, MIN_NODE.1)
            }
            _ => {}
        }
        if !dir.join("node_modules").is_dir() {
            anyhow::bail!("Dependências do Screen-Mirror não instaladas: rode `npm install` em {}.", dir.display());
        }
        let port = free_port()?;
        let mut cmd = Command::new("node");
        crate::login_path::clean_child_env(&mut cmd);
        cmd.args(["src/cli.ts", "serve", "--port", &port.to_string()])
            .current_dir(&dir)
            .env("SM_HOST", HOST)
            .env("SM_PORT", port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("falha ao iniciar o node: {e}"))?;
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if http_get(port, "/api/meta").is_ok() {
                break;
            }
            if let Some(code) = child.try_wait()? {
                let mut err = String::new();
                if let Some(mut s) = child.stderr.take() {
                    let _ = s.read_to_string(&mut err);
                }
                let err = err.trim();
                anyhow::bail!("O Screen-Mirror encerrou ao iniciar ({code}){}{}", if err.is_empty() { "" } else { ": " }, last_lines(err, 5));
            }
            if Instant::now() >= deadline {
                let _ = crate::procs::kill_tree(child.id());
                let _ = child.wait();
                anyhow::bail!("O Screen-Mirror não respondeu em {} s.", START_TIMEOUT.as_secs());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        // O stderr não é mais lido: descarta para o pipe não encher e travar o node.
        if let Some(mut s) = child.stderr.take() {
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut s, &mut std::io::sink());
            });
        }
        *self.running.lock().unwrap() = Some(Running { child, port });
        Ok(())
    }

    /// Encerra o servidor (e o que ele tiver iniciado, como sessões do scrcpy).
    pub fn stop(&self) {
        if let Some(mut r) = self.running.lock().unwrap().take() {
            let _ = crate::procs::kill_tree(r.child.id());
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
    }

    /// Aparelhos conectados (o servidor precisa estar no ar).
    pub fn devices(&self) -> anyhow::Result<DeviceList> {
        let port = self.port().ok_or_else(|| anyhow::anyhow!("O Screen-Mirror não está rodando."))?;
        Ok(serde_json::from_str(&http_get(port, "/api/devices")?)?)
    }
}

impl Drop for ScreenMirror {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Tem cara de Screen-Mirror: `package.json` com esse nome e o `src/cli.ts`.
pub fn is_screen_mirror(dir: &Path) -> bool {
    dir.join("src").join("cli.ts").is_file()
        && std::fs::read_to_string(dir.join("package.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .is_some_and(|v| v["name"] == "screen-mirror")
}

/// `v22.18.0` -> (22, 18).
pub fn parse_version(v: &str) -> Option<(u32, u32)> {
    let mut parts = v.trim().trim_start_matches('v').split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

fn node_version() -> Option<String> {
    let mut cmd = Command::new("node");
    crate::login_path::clean_child_env(&mut cmd);
    cmd.arg("--version").stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

/// Porta livre em 127.0.0.1 (o SO escolhe; liberada logo em seguida para o node).
fn free_port() -> anyhow::Result<u16> {
    Ok(TcpListener::bind((HOST, 0))?.local_addr()?.port())
}

/// GET mínimo em HTTP/1.0 para o servidor local. Sem cabeçalho Origin, com o Host
/// que o Screen-Mirror aceita. Devolve o corpo se o status for 2xx.
fn http_get(port: u16, path: &str) -> anyhow::Result<String> {
    let addr: SocketAddr = format!("{HOST}:{port}").parse()?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    write!(s, "GET {path} HTTP/1.0\r\nHost: {HOST}:{port}\r\nAccept: application/json\r\n\r\n")?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw)?;
    parse_response(&String::from_utf8_lossy(&raw))
}

fn parse_response(raw: &str) -> anyhow::Result<String> {
    let (head, body) = raw.split_once("\r\n\r\n").ok_or_else(|| anyhow::anyhow!("resposta HTTP incompleta"))?;
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| anyhow::anyhow!("status HTTP inválido"))?;
    if !(200..300).contains(&status) {
        anyhow::bail!("HTTP {status}: {}", body.trim());
    }
    Ok(body.to_string())
}

fn last_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

// ------------------------------------------------------------------ MCP nos agentes
//
// O MCP do Screen-Mirror (`node src/cli.ts mcp`, por stdio) é independente do servidor
// do painel: cada CLI de agente o inicia por conta própria. A política do Screen-Mirror
// (`~/.screen-mirror/policy.json`: modo, apps protegidos, pausa, confirmação para
// instalar APK) continua valendo em toda ação, venha de qual agente vier.
//
// Por CLI:
// - claude: `--mcp-config <arquivo>` (soma aos MCPs do usuário) e `--allowedTools
//   mcp__screen-mirror`, porque no modo `-p` ninguém aprova a ferramenta;
// - codex: `-c mcp_servers.screen-mirror.command=...` e `.args=[...]`;
// - opencode e gemini: ficam de fora. O gemini não tem opção de linha de comando para
//   MCP; no opencode 2.3.0 nem `OPENCODE_CONFIG_CONTENT` nem `OPENCODE_CONFIG` somaram
//   um servidor novo (conferido com `opencode mcp list` em 2026-11-16). Nesses dois, o
//   usuário registra o Screen-Mirror na configuração da própria CLI.
//
// Se o usuário já registrou o Screen-Mirror naquela CLI (global ou no projeto), nada é
// injetado, para não duplicar o servidor.

/// Nome do servidor MCP (prefixo das ferramentas: `mcp__screen-mirror__*`).
pub const MCP_NAME: &str = "screen-mirror";

#[derive(Debug, Clone)]
struct AgentMcp {
    dir: PathBuf,
    claude_file: Option<PathBuf>,
}

static AGENT_MCP: Mutex<Option<AgentMcp>> = Mutex::new(None);

/// Define (ou desliga, com `None`) o Screen-Mirror oferecido aos agentes. O arquivo
/// do claude é gravado aqui.
pub fn set_agent_mcp(dir: Option<&Path>, claude_file: Option<&Path>) {
    let next = dir.map(|d| {
        let claude_file = claude_file.and_then(|f| {
            let json = serde_json::json!({ "mcpServers": { MCP_NAME: server_json(d) } });
            if let Some(parent) = f.parent() {
                std::fs::create_dir_all(parent).ok()?;
            }
            std::fs::write(f, serde_json::to_string_pretty(&json).ok()?).ok()?;
            Some(f.to_path_buf())
        });
        AgentMcp { dir: d.to_path_buf(), claude_file }
    });
    *AGENT_MCP.lock().unwrap_or_else(|e| e.into_inner()) = next;
}

fn cli_path(dir: &Path) -> String {
    dir.join("src").join("cli.ts").to_string_lossy().into_owned()
}

fn server_json(dir: &Path) -> serde_json::Value {
    serde_json::json!({ "command": "node", "args": [cli_path(dir), "mcp"] })
}

fn program_stem(spec: &CommandSpec) -> String {
    Path::new(&spec.program).file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Acrescenta o MCP do Screen-Mirror ao comando de um turno, se estiver ligado.
pub fn apply_agent_mcp(spec: CommandSpec, workdir: &Path) -> CommandSpec {
    let Some(mcp) = AGENT_MCP.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return spec;
    };
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
    inject(spec, &mcp, workdir, home.as_deref())
}

fn inject(mut spec: CommandSpec, mcp: &AgentMcp, workdir: &Path, home: Option<&Path>) -> CommandSpec {
    match program_stem(&spec).as_str() {
        "claude" => {
            let Some(file) = &mcp.claude_file else { return spec };
            if claude_has_it(workdir, home) {
                return spec;
            }
            spec.args.push("--mcp-config".into());
            spec.args.push(file.to_string_lossy().into_owned());
            spec.args.push("--allowedTools".into());
            spec.args.push(format!("mcp__{MCP_NAME}"));
        }
        "codex" => {
            if home.is_some_and(|h| mentions(&h.join(".codex").join("config.toml"))) {
                return spec;
            }
            // Logo depois de `exec`, antes do `resume` e do `-` do prompt.
            let at = spec.args.iter().position(|a| a == "exec").map_or(0, |i| i + 1);
            let args = serde_json::to_string(&[cli_path(&mcp.dir), "mcp".into()]).unwrap_or_default();
            let extra = [
                "-c".to_string(),
                format!("mcp_servers.{MCP_NAME}.command=\"node\""),
                "-c".to_string(),
                format!("mcp_servers.{MCP_NAME}.args={args}"),
            ];
            spec.args.splice(at..at, extra);
        }
        _ => {}
    }
    spec
}

/// O arquivo cita o Screen-Mirror (por nome do servidor ou caminho).
fn mentions(file: &Path) -> bool {
    std::fs::read_to_string(file).is_ok_and(|s| s.to_ascii_lowercase().contains(MCP_NAME))
}

/// O claude já tem o Screen-Mirror: global ou do projeto em `~/.claude.json`, ou no
/// `.mcp.json` da pasta de trabalho.
fn claude_has_it(workdir: &Path, home: Option<&Path>) -> bool {
    if mentions(&workdir.join(".mcp.json")) {
        return true;
    }
    let Some(v) = home
        .and_then(|h| std::fs::read_to_string(h.join(".claude.json")).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
    else {
        return false;
    };
    let has = |servers: &serde_json::Value| {
        servers.as_object().is_some_and(|m| {
            m.iter().any(|(k, v)| k.to_ascii_lowercase().contains(MCP_NAME) || v.to_string().to_ascii_lowercase().contains(MCP_NAME))
        })
    };
    if has(&v["mcpServers"]) {
        return true;
    }
    // As chaves de `projects` usam barras normais no Windows.
    let wd = workdir.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    v["projects"]
        .as_object()
        .is_some_and(|p| p.iter().any(|(k, cfg)| k.replace('\\', "/").to_ascii_lowercase() == wd && has(&cfg["mcpServers"])))
}


// ------------------------------------------------------------------ APK do projeto
//
// A5: instala no celular o APK gerado pelo projeto ativo. O Argus chama o `adb install -r`
// direto (sem passar pelo upload HTTP do Screen-Mirror), achando o adb na mesma ordem do
// Screen-Mirror: `ADB_PATH`, `ANDROID_HOME`/`ANDROID_SDK_ROOT`, o SDK padrão do Android
// Studio, o PATH e o `vendor/platform-tools` do Screen-Mirror.

/** APK encontrado nas pastas de saída do build. */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Apk {
    pub path: PathBuf,
    /// Caminho relativo ao projeto, para exibir.
    pub label: String,
    pub size: u64,
    /// Segundos desde a época Unix.
    pub modified: u64,
}

/// Pastas onde Gradle e Flutter deixam os APKs, relativas ao projeto.
const APK_DIRS: &[&str] = &[
    "build/app/outputs/flutter-apk",
    "build/app/outputs/apk",
    "app/build/outputs/apk",
    "android/app/build/outputs/apk",
    "build/outputs/apk",
];

/// APKs do projeto, o mais novo primeiro. Também olha `<módulo>/build/outputs/apk`
/// de cada subpasta de primeiro nível (projetos Gradle com vários módulos).
pub fn find_apks(project: &Path) -> Vec<Apk> {
    let mut dirs: Vec<PathBuf> = APK_DIRS.iter().map(|d| project.join(d)).collect();
    if let Ok(rd) = std::fs::read_dir(project) {
        for e in rd.flatten() {
            let d = e.path().join("build").join("outputs").join("apk");
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
    }
    let mut out: Vec<Apk> = Vec::new();
    for d in dirs.into_iter().filter(|d| d.is_dir()) {
        collect_apks(project, &d, 0, &mut out);
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.label.cmp(&b.label)));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

fn collect_apks(project: &Path, dir: &Path, depth: usize, out: &mut Vec<Apk>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() {
            // APKs de teste instrumentado não são o app.
            if depth < 4 && !e.file_name().to_string_lossy().eq_ignore_ascii_case("androidTest") {
                collect_apks(project, &p, depth + 1, out);
            }
            continue;
        }
        let is_apk = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("apk"));
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        if !is_apk || name.contains("androidtest") || name.contains("-unaligned") {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let label = p.strip_prefix(project).unwrap_or(&p).to_string_lossy().replace('\\', "/");
        out.push(Apk { path: p, label, size: meta.len(), modified });
    }
}

/// Caminho do adb, na mesma ordem do Screen-Mirror.
pub fn adb_path(mirror_dir: Option<&Path>) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "adb.exe" } else { "adb" };
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
    let mut candidates: Vec<PathBuf> = Vec::new();
    candidates.extend(env("ADB_PATH"));
    for k in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        candidates.extend(env(k).map(|d| d.join("platform-tools").join(exe)));
    }
    candidates.extend(env("LOCALAPPDATA").map(|d| d.join("Android").join("Sdk").join("platform-tools").join(exe)));
    candidates.extend(env("HOME").map(|d| d.join("Android").join("Sdk").join("platform-tools").join(exe)));
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    which::which("adb").ok().or_else(|| mirror_dir.map(|d| d.join("vendor").join("platform-tools").join(exe)).filter(|p| p.is_file()))
}

/// Serial aceito na linha de comando do adb (USB, `ip:porta` ou nome mDNS).
pub fn valid_serial(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:-@".contains(c))
}

impl ScreenMirror {
    /// `adb -s <serial> install -r <apk>`. O APK precisa estar dentro do projeto e ter
    /// vindo de `find_apks` (a interface só oferece esses).
    pub fn install_apk(&self, root: Option<&Path>, project: &Path, apk: &Path, serial: &str) -> anyhow::Result<String> {
        if !valid_serial(serial) {
            anyhow::bail!("Serial de aparelho inválido.");
        }
        let apk = apk.canonicalize().map_err(|e| anyhow::anyhow!("APK não encontrado: {e}"))?;
        let inside = find_apks(project).iter().any(|a| a.path.canonicalize().is_ok_and(|p| p == apk));
        if !inside {
            anyhow::bail!("Esse APK não está nas pastas de build do projeto.");
        }
        let adb = adb_path(self.locate(root).as_deref())
            .ok_or_else(|| anyhow::anyhow!("adb não encontrado. Instale o Android platform-tools ou defina ADB_PATH."))?;
        let mut cmd = Command::new(adb);
        crate::login_path::clean_child_env(&mut cmd);
        cmd.arg("-s").arg(serial).arg("install").arg("-r").arg(&apk).stdin(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let out = cmd.output().map_err(|e| anyhow::anyhow!("falha ao rodar o adb: {e}"))?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string();
        // O adb antigo devolve 0 mesmo com "Failure [...]".
        if !out.status.success() || text.contains("Failure") {
            crate::audit::log(
                crate::audit::Event::new(crate::audit::ActorType::User, crate::audit::Origin::Desktop, "apk.instalou")
                    .project(project.to_string_lossy().into_owned())
                    .resource("apk", apk.to_string_lossy().into_owned())
                    .decision(crate::audit::Decision::Allowed)
                    .result(crate::audit::Outcome::Failure)
                    .detail("serial", serial.to_string())
                    .detail("erro", last_lines(&text, 4)),
            );
            anyhow::bail!("{}", last_lines(&text, 4));
        }
        let resumo = last_lines(&text, 2);
        crate::audit::log(
            crate::audit::Event::new(crate::audit::ActorType::User, crate::audit::Origin::Desktop, "apk.instalou")
                .project(project.to_string_lossy().into_owned())
                .resource("apk", apk.to_string_lossy().into_owned())
                .decision(crate::audit::Decision::Allowed)
                .result(crate::audit::Outcome::Success)
                .detail("serial", serial.to_string())
                .detail("saida", resumo.clone()),
        );
        Ok(resumo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injects_mcp_per_cli() {
        let t = tempfile::tempdir().unwrap();
        let (home, work, sm) = (t.path().join("home"), t.path().join("w"), t.path().join("sm"));
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let file = t.path().join("mcp.json");
        let mcp = AgentMcp { dir: sm, claude_file: Some(file.clone()) };

        let c = inject(CommandSpec::new("claude").arg("-p"), &mcp, &work, Some(&home));
        assert_eq!(c.args[1..], ["--mcp-config".to_string(), file.to_string_lossy().into_owned(), "--allowedTools".into(), "mcp__screen-mirror".into()]);

        let c = inject(CommandSpec::new("codex").arg("exec").arg("--json").arg("-"), &mcp, &work, Some(&home));
        assert_eq!(c.args[..3], ["exec", "-c", "mcp_servers.screen-mirror.command=\"node\""]);
        assert!(c.args[4].starts_with("mcp_servers.screen-mirror.args=[") && c.args[4].ends_with(",\"mcp\"]"));
        assert_eq!(c.args.last().unwrap(), "-");

        for cli in ["gemini", "opencode"] {
            let c = inject(CommandSpec::new(cli).arg("run"), &mcp, &work, Some(&home));
            assert!(c.args == ["run"] && c.env.is_empty(), "{cli} não recebe nada");
        }
    }

    #[test]
    fn skips_when_already_configured() {
        let t = tempfile::tempdir().unwrap();
        let (home, work) = (t.path().join("home"), t.path().join("w"));
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let mcp = AgentMcp { dir: t.path().join("sm"), claude_file: Some(t.path().join("mcp.json")) };
        let claude = || CommandSpec::new("claude").arg("-p");

        // claude: projeto registrado em ~/.claude.json
        let key = work.to_string_lossy().replace('\\', "/");
        let cfg = serde_json::json!({ "projects": { key: { "mcpServers": { "screen-mirror": {} } } } });
        std::fs::write(home.join(".claude.json"), cfg.to_string()).unwrap();
        assert_eq!(inject(claude(), &mcp, &work, Some(&home)).args, ["-p"]);
        // ...outra pasta de trabalho recebe
        let other = t.path().join("outra");
        std::fs::create_dir_all(&other).unwrap();
        assert!(inject(claude(), &mcp, &other, Some(&home)).args.len() > 1);
        // ...a não ser que o .mcp.json dela já tenha
        std::fs::write(other.join(".mcp.json"), r#"{"mcpServers":{"screen-mirror":{}}}"#).unwrap();
        assert_eq!(inject(claude(), &mcp, &other, Some(&home)).args, ["-p"]);

        std::fs::write(home.join(".codex/config.toml"), "[mcp_servers.screen-mirror]\ncommand = \"node\"").unwrap();
        assert_eq!(inject(CommandSpec::new("codex").arg("exec"), &mcp, &work, Some(&home)).args, ["exec"]);
    }


    #[test]
    fn finds_project_apks() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        let put = |rel: &str| {
            let f = p.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, b"apk").unwrap();
        };
        put("app/build/outputs/apk/debug/app-debug.apk");
        put("app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk");
        put("build/app/outputs/flutter-apk/app-release.apk");
        put("wear/build/outputs/apk/debug/wear-debug.apk");
        put("app/build/outputs/apk/debug/output-metadata.json");
        put("src/main/res/raw/fake.apk"); // fora das pastas de build
        let mut labels: Vec<String> = find_apks(p).into_iter().map(|a| a.label).collect();
        labels.sort();
        assert_eq!(labels, ["app/build/outputs/apk/debug/app-debug.apk", "build/app/outputs/flutter-apk/app-release.apk", "wear/build/outputs/apk/debug/wear-debug.apk"]);
    }

    #[test]
    fn serials() {
        assert!(valid_serial("R9QY3071WRL"));
        assert!(valid_serial("192.168.0.5:5555"));
        assert!(valid_serial("adb-R9QY-abc._adb-tls-connect._tcp"));
        assert!(!valid_serial(""));
        assert!(!valid_serial("x; rm -rf /"));
    }

    #[test]
    fn install_rejects_apk_outside_build_dirs() {
        let t = tempfile::tempdir().unwrap();
        let stray = t.path().join("solto.apk");
        std::fs::write(&stray, b"apk").unwrap();
        let sm = ScreenMirror::new(None);
        let err = sm.install_apk(None, t.path(), &stray, "R9QY3071WRL").unwrap_err().to_string();
        assert!(err.contains("pastas de build"), "{err}");
        assert!(sm.install_apk(None, t.path(), &stray, "a b").is_err());
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v22.18.0"), Some((22, 18)));
        assert_eq!(parse_version("24.1.3\n"), Some((24, 1)));
        assert_eq!(parse_version("abc"), None);
        assert!(parse_version("v22.17.1").unwrap() < MIN_NODE);
        assert!(parse_version("v23.0.0").unwrap() >= MIN_NODE);
    }

    #[test]
    fn http_parsing() {
        assert_eq!(parse_response("HTTP/1.1 200 OK\r\nA: b\r\n\r\n{\"x\":1}").unwrap(), "{\"x\":1}");
        assert!(parse_response("HTTP/1.1 403 Forbidden\r\n\r\nnão").is_err());
        assert!(parse_response("lixo").is_err());
    }

    #[test]
    fn device_list_json() {
        let l: DeviceList = serde_json::from_str(
            r#"{"devices":[{"serial":"abc","state":"device","model":"Pixel"},{"serial":"x","state":"unauthorized"}],"mirroring":["abc"]}"#,
        )
        .unwrap();
        assert_eq!(l.devices.len(), 2);
        assert_eq!(l.devices[1].model, None);
        assert_eq!(l.mirroring, vec!["abc"]);
    }

    #[test]
    fn recognizes_project() {
        let d = tempfile::tempdir().unwrap();
        assert!(!is_screen_mirror(d.path()));
        std::fs::create_dir(d.path().join("src")).unwrap();
        std::fs::write(d.path().join("src/cli.ts"), "").unwrap();
        std::fs::write(d.path().join("package.json"), r#"{"name":"outro"}"#).unwrap();
        assert!(!is_screen_mirror(d.path()));
        std::fs::write(d.path().join("package.json"), r#"{"name":"screen-mirror"}"#).unwrap();
        assert!(is_screen_mirror(d.path()));

        let sm = ScreenMirror::new(Some(d.path().join("cfg.json")));
        assert!(sm.set_dir(&d.path().join("src")).is_err());
        sm.set_dir(d.path()).unwrap();
        // A variável de ambiente tem prioridade; só confere a pasta salva sem ela.
        if std::env::var_os(DIR_VAR).is_none() {
            assert_eq!(sm.locate(None).as_deref(), Some(d.path()));
        }
    }
}
