//! Provedor Claude Code (CLI oficial `claude`).

use super::context::ContextUsage;
use super::provider::*;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// O parser guarda quais subagentes estão abertos (ids de tool_use, únicos
/// entre sessões), por isso o provedor pode ser compartilhado entre tarefas.
#[derive(Debug, Default, Clone)]
pub struct ClaudeProvider {
    parser: Arc<Mutex<StreamParser>>,
    /// Opções que a CLI instalada aceita (lidas do `--help` na primeira vez).
    flags: Arc<OnceLock<CliFlags>>,
}

/// Opções recentes do `claude` que o Argus usa quando existem. Uma CLI antiga
/// recusaria a opção desconhecida e todo turno falharia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliFlags {
    pub exclude_dynamic: bool,
    pub partial_messages: bool,
    /// `--permission-mode plan` (modo Planejar da conversa).
    pub plan: bool,
    /// `--permission-mode bypassPermissions`; sem ele o Bypass usa
    /// `--dangerously-skip-permissions`.
    pub bypass: bool,
    /// `--effort <level>` (nível de esforço da sessão).
    pub effort: bool,
    /// `--max-budget-usd` e `--fallback-model`.
    pub limits: bool,
    /// `--agents <json>`: define o elenco de subagentes da sessão. É por onde o
    /// Enxame põe nome próprio e terreno no prompt de sistema de cada papel.
    pub agents: bool,
    /// `--include-hook-events`: todo hook vira evento no stream (sem ele, só o
    /// `SessionStart`). É o que deixa o chat mostrar cada hook disparando.
    pub hook_events: bool,
    /// `--permission-prompt-tool stdio`: a CLI pergunta por `control_request`
    /// e espera `control_response` no stdin.
    pub permission_prompt_tool: bool,
}

/// Roda `claude agents --json [--all]` e devolve o stdout, se der.
///
/// Nenhum token é gasto: é uma listagem local. A existência do subcomando é
/// descoberta pelo próprio resultado — uma CLI que não o tem sai com erro. Isso
/// evita decidir pelo `--help`, onde a palavra "agents" também aparece no texto
/// de `--agents` e daria um falso positivo.
fn rodar_agents_json(dir: Option<&Path>, all: bool) -> Option<String> {
    let exe = which_bin("claude")?;
    let mut cmd = std::process::Command::new(&exe);
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args(if all { ["agents", "--json", "--all"].as_slice() } else { ["agents", "--json"].as_slice() })
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Sessões vivas da CLI instalada (`claude agents --json --all`).
///
/// A partir da 2.1.358 o subcomando lista sessões interativas e em segundo
/// plano da máquina, não subagentes disponíveis. Tenta `--all` (que inclui
/// sessões ociosas) e cai para `--json` em CLI que não aceita a opção.
pub fn sessoes_da_cli(dir: Option<&Path>) -> Vec<super::elenco::SessaoDaCli> {
    let json = rodar_agents_json(dir, true).or_else(|| rodar_agents_json(dir, false));
    json.as_deref().map(super::elenco::sessoes_da_cli).unwrap_or_default()
}

/// Subagentes disponíveis: os definidos em arquivo (`.claude/agents`) e, em CLI
/// antiga que ainda reporte embutidos por `claude agents --json`, esses também.
///
/// A CLI nova devolve sessões nesse comando — `agentes_da_cli` reconhece e
/// descarta o formato novo, então não aparece conversa como "subagente".
pub fn subagentes_disponiveis(dir: Option<&Path>) -> Vec<super::elenco::AgenteDaCli> {
    let mut out: Vec<super::elenco::AgenteDaCli> = crate::agentdefs::list_agents(dir)
        .into_iter()
        .map(|a| super::elenco::AgenteDaCli {
            nome: a.name,
            descricao: a.description,
            de_arquivo: true,
        })
        .collect();
    if let Some(json) = rodar_agents_json(dir, false) {
        out.extend(super::elenco::agentes_da_cli(&json));
    }
    out.sort_by(|a, b| a.nome.cmp(&b.nome));
    out.dedup_by(|a, b| a.nome == b.nome);
    out
}

/// Compatibilidade: o nome antigo agora entrega só subagentes, nunca sessões.
pub fn agentes_instalados(dir: Option<&Path>) -> Vec<super::elenco::AgenteDaCli> {
    subagentes_disponiveis(dir)
}

/// Monta o comando para agir sobre uma sessão da CLI (`attach`, `logs`, `stop`,
/// `respawn`). Só essas ações e ids simples são aceitos: nada entra no shell.
pub fn sessao_comando(acao: &str, sessao: &str, dir: Option<&Path>) -> Result<(String, Vec<String>), String> {
    let args = sessao_args(acao, sessao)?;
    let exe = which_bin("claude").ok_or("claude não encontrado")?;
    let _ = dir;
    Ok((exe.to_string_lossy().into_owned(), args))
}

/// Valida a ação e o id, sem depender de a CLI estar instalada.
fn sessao_args(acao: &str, sessao: &str) -> Result<Vec<String>, String> {
    if !matches!(acao, "attach" | "logs" | "stop" | "respawn") {
        return Err("ação não permitida".into());
    }
    if sessao.is_empty() || sessao.starts_with('-')
        || !sessao.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("id de sessão inválido".into());
    }
    let mut args = vec![acao.to_string(), sessao.to_string()];
    if acao == "logs" {
        args.push("--no-pager".into());
    }
    Ok(args)
}

/// Executa uma ação não interativa (`logs`, `stop`, `respawn`) sobre uma sessão
/// da CLI e devolve a saída já limitada e com credenciais mascaradas.
pub fn sessao_acionar(acao: &str, sessao: &str, dir: Option<&Path>) -> Result<String, String> {
    if acao == "attach" {
        return Err("attach abre um terminal interativo".into());
    }
    let (exe, args) = sessao_comando(acao, sessao, dir)?;
    let mut cmd = std::process::Command::new(&exe);
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args(&args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("Falha ao executar claude {acao}: {e}"))?;
    let texto = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    let mut combinado = if out.status.success() {
        texto.into_owned()
    } else {
        format!("{texto}\n{err}").trim().to_string()
    };
    if combinado.is_empty() {
        combinado = if out.status.success() { "ok".into() } else { "O comando falhou.".into() };
    }
    let combinado = crate::agentlog::redact(&combinado);
    Ok(combinado.chars().take(20_000).collect())
}

impl CliFlags {
    pub const ALL: CliFlags = CliFlags {
        exclude_dynamic: true,
        partial_messages: true,
        plan: true,
        bypass: true,
        effort: true,
        limits: true,
        agents: true,
        hook_events: true,
        permission_prompt_tool: true,
    };

    /// Lê do texto do `claude --help`.
    pub fn from_help(help: &str) -> Self {
        CliFlags {
            exclude_dynamic: help.contains("--exclude-dynamic-system-prompt-sections"),
            partial_messages: help.contains("--include-partial-messages"),
            plan: help.contains("\"plan\""),
            bypass: help.contains("bypassPermissions"),
            effort: help.contains("--effort"),
            limits: help.contains("--max-budget-usd") && help.contains("--fallback-model"),
            agents: help.contains("--agents"),
            hook_events: help.contains("--include-hook-events"),
            permission_prompt_tool: help.contains("--permission-prompt-tool"),
        }
    }
}

fn project_sets_subagent_model(cwd: &Path) -> bool {
    ["settings.json", "settings.local.json"].iter().any(|file| {
        let path = cwd.join(".claude").join(file);
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|settings| {
                settings
                    .pointer("/env/CLAUDE_CODE_SUBAGENT_MODEL")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .map(str::to_string)
            })
            .is_some_and(|value| !value.is_empty())
    })
}

impl ClaudeProvider {
    pub fn new() -> Self {
        Self::default()
    }

    /// Provedor com as opções já decididas (testes).
    pub fn with_flags(flags: CliFlags) -> Self {
        let p = Self::default();
        let _ = p.flags.set(flags);
        p
    }

    fn flags(&self) -> CliFlags {
        *self.flags.get_or_init(|| {
            let help = which_bin("claude")
                .and_then(|b| run_capture(&b, &["--help"]))
                .map(|(_, out)| out)
                .unwrap_or_default();
            CliFlags::from_help(&help)
        })
    }

    /// Comando base do claude, usado tanto no turno comum quanto no host.
    /// `stream_input` liga `--input-format stream-json`: nesse modo o prompt não
    /// vai na linha de comando, o stdin fica aberto e cada mensagem vira um turno.
    fn base_command(
        &self,
        cwd: &Path,
        session: Option<&str>,
        opts: &TurnOptions,
        stream_input: bool,
    ) -> CommandSpec {
        let mut c = CommandSpec::new("claude").arg("-p");
        if std::env::var_os("CLAUDE_CODE_SUBAGENT_MODEL").is_none()
            && !project_sets_subagent_model(cwd)
        {
            c.env
                .push(("CLAUDE_CODE_SUBAGENT_MODEL".into(), "sonnet".into()));
        }
        if let Some(s) = session {
            c = c.arg("--resume").arg(s);
            if opts.fork {
                c = c.arg("--fork-session");
            }
        }
        // O modelo vale por processo: acompanha também o `--resume`.
        if let Some(m) = opts.model.as_deref().filter(|m| valid_model_name(m)) {
            c = c.arg("--model").arg(m);
        }
        let flags = self.flags();
        // O esforço vale por processo, como o modelo.
        if let Some(e) = opts
            .effort
            .as_deref()
            .filter(|e| flags.effort && crate::agents::todos::valid_effort(e))
        {
            c = c.arg("--effort").arg(e);
        }
        // Paridade com a extensão: a CLI pergunta no stdio e o Argus responde.
        // Só no modo interativo (host com stdin/stdout em stream-json).
        if stream_input && flags.permission_prompt_tool {
            c = c.arg("--permission-prompt-tool").arg("stdio");
        }
        if flags.limits {
            if let Some(b) = opts.max_budget_usd.filter(|b| b.is_finite() && *b > 0.0) {
                c = c.arg("--max-budget-usd").arg(format!("{b:.2}"));
            }
            if let Some(m) = opts
                .fallback_model
                .as_deref()
                .filter(|m| valid_model_name(m))
            {
                c = c.arg("--fallback-model").arg(m);
            }
        }
        // O aviso de ambiente também vale por processo (todo turno o repete).
        if let Some(n) = opts.system_note.as_deref().filter(|n| !n.is_empty()) {
            c = c.arg("--append-system-prompt").arg(n);
        }
        // Elenco do Enxame: nome próprio, terreno e o mural no prompt de
        // sistema de cada papel. O Argus não cria o subagente — quem chama é o
        // agente principal; o que define é quem existe e o que ele já sabe.
        if flags.agents {
            if let Some(j) = crate::agents::elenco::agents_json(&opts.elenco) {
                c = c.arg("--agents").arg(j);
            }
        }
        // Em `-p` não há quem aprove permissões: sem isto toda edição de arquivo
        // é negada. `acceptEdits` libera só edições (Bash continua bloqueado).
        // As seções do prompt de sistema que mudam a cada turno (git status, cwd,
        // memória) vão para a primeira mensagem. Sem isto, o git status muda quando
        // o agente edita um arquivo, o prompt de sistema muda junto e o cache da
        // conversa inteira é regravado no turno seguinte.
        if flags.exclude_dynamic {
            c = c.arg("--exclude-dynamic-system-prompt-sections");
        }
        use crate::permissions::AccessMode;
        c = match opts.access {
            // Planejar sem o `--permission-mode plan` da CLI: nele o claude troca o
            // modelo escolhido (haiku) pelo sonnet por conta própria (visto no 2.1.220,
            // 8 passos e US$ 0,81 para criar um arquivo). Aqui: modo padrão (no `-p`,
            // o que não está liberado é negado), só leitura liberada e escrita negada.
            // O chat geral soma ao Planejar a web, gravar na pasta pessoal, abrir
            // arquivos e mexer nos processos do usuário (`chat_geral::claude_args`).
            AccessMode::Plan if crate::chat_geral::is(cwd) => c
                .arg("--permission-mode")
                .arg("default")
                .args(crate::chat_geral::claude_args()),
            AccessMode::Plan => c
                .arg("--permission-mode")
                .arg("default")
                .args(crate::permissions::plan_args()),
            AccessMode::Bypass if flags.bypass => {
                c.arg("--permission-mode").arg("bypassPermissions")
            }
            AccessMode::Bypass => c.arg("--dangerously-skip-permissions"),
            // Sem `plan` na CLI, Planejar cai no padrão (`acceptEdits`).
            _ => c.arg("--permission-mode").arg("acceptEdits"),
        };
        if stream_input {
            c = c.arg("--input-format").arg("stream-json");
        }
        c = c.arg("--output-format").arg("stream-json").arg("--verbose");
        // O texto chega aos pedaços enquanto é gerado (vira `TextDelta`).
        if flags.partial_messages {
            c = c.arg("--include-partial-messages");
        }
        if flags.hook_events {
            c = c.arg("--include-hook-events");
        }
        c.cwd(cwd)
    }
}

impl AgentProvider for ClaudeProvider {
    fn id(&self) -> &str {
        "claude"
    }
    fn display_name(&self) -> &str {
        "Claude Code"
    }
    /// Apelido que a CLI aceita em `--model` e resolve para o Haiku (ver a
    /// lista de modelos em `REAL_INIT`, nos testes).
    fn cheap_model(&self) -> Option<String> {
        Some("haiku".into())
    }
    fn default_model(&self) -> Option<String> {
        Some("opus".into())
    }
    fn detect(&self) -> Option<PathBuf> {
        which_bin("claude")
    }

    fn warmup(&self) {
        // `flags` já é um `OnceLock`: a primeira chamada lê `claude --help` e
        // as seguintes não custam nada. Sem o pre-warm, esse custo caía sempre
        // no primeiro turno.
        let _ = self.flags();
    }

    fn login_status(&self) -> LoginStatus {
        let Some(bin) = self.detect() else {
            return LoginStatus::NotInstalled;
        };
        if let Some((_, out)) = run_capture(&bin, &["auth", "status"]) {
            if let Some(b) = parse_auth_status(&out) {
                return if b {
                    LoginStatus::LoggedIn
                } else {
                    LoginStatus::LoggedOut
                };
            }
        }
        // Fallback: verifica só a EXISTÊNCIA do arquivo, nunca lê o conteúdo.
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
        match home {
            Some(ref h)
                if PathBuf::from(h)
                    .join(".claude")
                    .join(".credentials.json")
                    .exists() =>
            {
                LoginStatus::LoggedIn
            }
            _ => LoginStatus::Unknown,
        }
    }

    fn login_command(&self) -> CommandSpec {
        CommandSpec::new("claude").arg("auth").arg("login")
    }

    fn task_command(
        &self,
        prompt: &str,
        cwd: &Path,
        session: Option<&str>,
        opts: &TurnOptions,
    ) -> CommandSpec {
        // `claude -p` sem argumento de prompt lê o prompt da entrada padrão.
        self.base_command(cwd, session, opts, false).stdin(prompt)
    }

    fn host_command(
        &self,
        cwd: &Path,
        session: Option<&str>,
        opts: &TurnOptions,
    ) -> Option<CommandSpec> {
        // Mesmo comando do turno comum, com entrada em stream-json e sem prompt:
        // o stdin fica aberto e cada turno entra como uma mensagem.
        Some(self.base_command(cwd, session, opts, true))
    }

    /// Conferido no claude 2.1.335: a mensagem escrita no stdin durante o turno
    /// fica `queued`, entra depois do resultado da ferramenta em curso e o
    /// `result` final lista o uuid das duas em `user_message_uuids`.
    fn host_steer(&self) -> bool {
        true
    }

    fn host_interrupt_message(&self, request_id: &str) -> Option<String> {
        Some(interrupt_request(request_id))
    }
    fn host_set_model_message(&self, request_id: &str, model: &str) -> Option<String> {
        Some(set_model_request(request_id, model))
    }
    fn host_set_permission_mode_message(&self, request_id: &str, mode: &str) -> Option<String> {
        Some(set_permission_mode_request(request_id, mode))
    }
    fn host_mcp_status_message(&self, request_id: &str) -> Option<String> {
        Some(mcp_status_request(request_id))
    }

    fn host_turn_ended(&self, line: &str) -> bool {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            return false;
        };
        v.get("type").and_then(Value::as_str) == Some("result")
    }

    fn host_turn_started(&self, line: &str) -> bool {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            return false;
        };
        // Linha de subagente (em segundo plano, depois do `result`) não é turno da
        // conversa: sem isto a primeira mensagem dele abria um "turno de segundo
        // plano", a sessão voltava a "trabalhando" e o que o usuário digitasse ia
        // para a fila, justo o que o `run_in_background` existe para evitar.
        if v.get("parent_tool_use_id")
            .and_then(Value::as_str)
            .is_some_and(|p| !p.is_empty())
        {
            return false;
        }
        match v.get("type").and_then(Value::as_str) {
            Some("assistant") | Some("stream_event") => true,
            Some("system") => v.get("subtype").and_then(Value::as_str) == Some("init"),
            _ => false,
        }
    }
    fn parse_line(&self, line: &str) -> Vec<AgentEvent> {
        self.parser
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .parse(line)
    }

    fn begin_turn(&self, session: Option<&str>) {
        if let Some(s) = session {
            self.parser
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .totals
                .remove(s);
        }
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, String> {
        probe_models()
    }

    fn turn_tracker(&self) -> Box<dyn TurnTracker> {
        Box::new(PartialUsage::default())
    }
}

/// Uso parcial de um processo do claude: soma o `usage` das mensagens
/// `assistant` vistas depois do último `result`. Se o processo morre sem
/// `result` (turno cancelado, CLI que caiu), esse uso vira linhas de consumo
/// sem custo informado (o custo equivalente é calculado em `metrics`).
///
/// O stream-json repete a mesma mensagem (mesmo `message.id`, mesmo `usage`)
/// numa linha por bloco de conteúdo, por isso o uso é guardado por id; cada
/// campo fica com o maior valor visto (a contagem de saída só cresce). Inclui
/// as mensagens dos subagentes, como o `modelUsage` do `result`.
#[derive(Debug, Default)]
pub struct PartialUsage {
    /// Ordem de chegada das mensagens.
    order: Vec<String>,
    by_msg: HashMap<String, TokenUsage>,
    /// Mensagem em stream (`--include-partial-messages`) e caracteres já recebidos:
    /// a contagem de saída só chega no fim; cancelado no meio, estima ~4 caracteres por token.
    streaming: Option<(String, u64)>,
    /// Viu `result` que o parser descartou (o "fantasma" vazio) e nenhum de verdade.
    so_fantasma: bool,
    /// Viu `result` de verdade neste processo.
    viu_result: bool,
}

impl PartialUsage {
    fn take_by_model(&mut self) -> Vec<TokenUsage> {
        let mut out: Vec<TokenUsage> = Vec::new();
        for id in self.order.drain(..) {
            let Some(u) = self.by_msg.remove(&id) else {
                continue;
            };
            match out.iter_mut().find(|o| o.model == u.model) {
                Some(o) => {
                    o.input_tokens += u.input_tokens;
                    o.output_tokens += u.output_tokens;
                    o.cache_read += u.cache_read;
                    o.cache_write += u.cache_write;
                }
                None => out.push(u),
            }
        }
        self.by_msg.clear();
        out.into_iter().filter(|u| !u.is_empty()).collect()
    }
}

impl TurnTracker for PartialUsage {
    fn observe(&mut self, line: &str, _events: &[AgentEvent]) {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            return;
        };
        match v.get("type").and_then(Value::as_str) {
            // O `result` já informa o acumulado do processo (o parser desconta o
            // anterior): o que foi visto até aqui está contado.
            Some("result") => {
                if _events
                    .iter()
                    .any(|e| matches!(e, AgentEvent::Result { .. }))
                {
                    self.viu_result = true;
                } else {
                    self.so_fantasma = true;
                }
                self.order.clear();
                self.by_msg.clear();
                self.streaming = None;
            }
            Some("stream_event") => {
                let Some(ev) = v.get("event") else { return };
                match ev.get("type").and_then(Value::as_str) {
                    Some("message_start") => {
                        let Some(id) = ev.pointer("/message/id").and_then(Value::as_str) else {
                            return;
                        };
                        self.streaming = Some((id.to_string(), 0));
                        // Mesmo formato da linha `assistant`: reaproveita a contagem.
                        if let Some(msg) = ev.get("message") {
                            let line = serde_json::json!({ "type": "assistant", "message": msg })
                                .to_string();
                            self.observe(&line, _events);
                        }
                    }
                    Some("content_block_delta") => {
                        let text = ev
                            .pointer("/delta/text")
                            .or_else(|| ev.pointer("/delta/partial_json"))
                            .and_then(Value::as_str);
                        if let (Some(t), Some((id, chars))) = (text, self.streaming.as_mut()) {
                            *chars += t.chars().count() as u64;
                            let est = chars.div_ceil(4);
                            if let Some(u) = self.by_msg.get_mut(id.as_str()) {
                                u.output_tokens = u.output_tokens.max(est);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                let Some(us) = v.pointer("/message/usage") else {
                    return;
                };
                let id = v
                    .pointer("/message/id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                // Sem id não há como juntar as repetições: conta a linha sozinha.
                let id = if id.is_empty() {
                    format!("#{}", self.order.len())
                } else {
                    id.to_string()
                };
                let model = v
                    .pointer("/message/model")
                    .and_then(Value::as_str)
                    .filter(|m| !m.starts_with('<'));
                let cur = TokenUsage {
                    input_tokens: u(us, "input_tokens"),
                    output_tokens: u(us, "output_tokens"),
                    cache_read: u(us, "cache_read_input_tokens"),
                    cache_write: u(us, "cache_creation_input_tokens"),
                    model: model.map(str::to_string),
                    cost_usd: None,
                };
                match self.by_msg.get_mut(&id) {
                    Some(p) => {
                        p.input_tokens = p.input_tokens.max(cur.input_tokens);
                        p.output_tokens = p.output_tokens.max(cur.output_tokens);
                        p.cache_read = p.cache_read.max(cur.cache_read);
                        p.cache_write = p.cache_write.max(cur.cache_write);
                    }
                    None => {
                        self.order.push(id.clone());
                        self.by_msg.insert(id, cur);
                    }
                }
            }
            _ => {}
        }
    }

    fn finish(&mut self, end: TurnEnd) -> Vec<AgentEvent> {
        // Só sobra uso quando nenhum `result` cobriu as últimas mensagens.
        let mut evs: Vec<AgentEvent> = self
            .take_by_model()
            .into_iter()
            .map(AgentEvent::Usage)
            .collect();
        // Processo que saiu bem tendo mandado só o `result` vazio descartado
        // pelo parser (nada novo aconteceu): o turno terminou, não ficou "sem
        // resultado". Sem isto, o chat ganhava o aviso de resposta cortada.
        if self.so_fantasma && !self.viu_result && matches!(end, TurnEnd::Exited { ok: true }) {
            evs.push(AgentEvent::Result {
                ok: true,
                summary: String::new(),
                cost: None,
            });
        }
        self.so_fantasma = false;
        self.viu_result = false;
        evs
    }
}

/// Resposta ao pedido de controle `initialize`, lida de uma linha do stream-json.
#[derive(Debug, Clone, PartialEq)]
pub enum InitReply {
    /// Lista de modelos aceitos (sem o "default").
    Models(Vec<ModelInfo>),
    /// A CLI respondeu com erro (ou sem a lista de modelos).
    Error(String),
}

/// Lê a lista de modelos da resposta ao pedido de controle `initialize` do
/// stream-json (conferido no claude 2.1.220: `response.response.models`, cada
/// item com `value`, `resolvedModel`, `displayName` e `description`). O item
/// "default" vem marcado (`default: true`), com o modelo que ele resolve na dica. Nenhum outro campo da resposta
/// (conta, organização) é lido.
pub fn models_from_initialize(v: &Value) -> Option<Vec<ModelInfo>> {
    match init_reply(v)? {
        InitReply::Models(m) => Some(m),
        InitReply::Error(_) => None,
    }
}

/// Pedido de permissão vindo da CLI (`--permission-prompt-tool stdio`).
pub fn parse_control_request(v: &Value) -> Option<AgentEvent> {
    let request_id = v.get("request_id").and_then(Value::as_str)?.to_string();
    let req = v.get("request")?;
    if req.get("subtype").and_then(Value::as_str) != Some("can_use_tool") {
        return None;
    }
    let tool = req
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or("ferramenta")
        .to_string();
    let input = req.get("input").cloned().unwrap_or(Value::Null);
    let suggestions = req
        .get("permission_suggestions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let tool_use_id = req
        .get("tool_use_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let decision_reason = req
        .get("decision_reason")
        .and_then(Value::as_str)
        .map(str::to_string);
    let blocked_path = req
        .get("blocked_path")
        .and_then(Value::as_str)
        .map(str::to_string);
    Some(AgentEvent::PermissionRequest {
        request: request_id,
        tool,
        input,
        suggestions,
        tool_use_id,
        decision_reason,
        blocked_path,
    })
}

/// Pedido de interrupção do turno atual (control_request), mantém o processo vivo.
pub fn interrupt_request(request_id: &str) -> String {
    serde_json::json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "interrupt" }
    })
    .to_string()
}

/// Troca o modelo da sessão viva (control_request set_model).
pub fn set_model_request(request_id: &str, model: &str) -> String {
    serde_json::json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "set_model", "model": model }
    })
    .to_string()
}

/// Troca o modo de permissão da sessão viva (control_request set_permission_mode).
pub fn set_permission_mode_request(request_id: &str, mode: &str) -> String {
    serde_json::json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "set_permission_mode", "mode": mode }
    })
    .to_string()
}

/// Pede o status dos servidores MCP (control_request mcp_status).
pub fn mcp_status_request(request_id: &str) -> String {
    serde_json::json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "mcp_status" }
    })
    .to_string()
}

/// Resumo em pt-BR da resposta do `mcp_status` (`{ mcpServers: [{ name, status }], connectorsPending? }`,
/// conferido na CLI 2.1.335): contagem por estado e os nomes de cada grupo.
pub fn mcp_status_summary(r: &Value) -> String {
    const GRUPOS: [(&str, &str); 5] = [
        ("connected", "conectados"),
        ("needs-auth", "pedem login"),
        ("failed", "falharam"),
        ("pending", "conectando"),
        ("disabled", "desligados"),
    ];
    let servers = r
        .get("mcpServers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let pending = r
        .get("connectorsPending")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let carregando =
        " Os conectores da conta ainda estão carregando; peça de novo em alguns segundos.";
    if servers.is_empty() {
        return format!(
            "Nenhum servidor MCP nesta conversa.{}",
            if pending { carregando } else { "" }
        );
    }
    let mut grupos: Vec<(String, Vec<String>)> = Vec::new();
    for sv in &servers {
        let st = s(sv, "status");
        let rotulo = GRUPOS
            .iter()
            .find(|(k, _)| *k == st)
            .map(|(_, r)| r.to_string())
            .unwrap_or_else(|| st.to_string());
        let nome = s(sv, "name").to_string();
        match grupos.iter_mut().find(|(r, _)| *r == rotulo) {
            Some((_, v)) => v.push(nome),
            None => grupos.push((rotulo, vec![nome])),
        }
    }
    let ordem = |r: &str| {
        GRUPOS
            .iter()
            .position(|(_, g)| *g == r)
            .unwrap_or(GRUPOS.len())
    };
    grupos.sort_by_key(|(r, _)| ordem(r));
    let contagem: Vec<String> = grupos
        .iter()
        .map(|(r, v)| format!("{} {r}", v.len()))
        .collect();
    let mut out = format!("Servidores MCP desta conversa: {}.", contagem.join(", "));
    if pending {
        out.push_str(carregando);
    }
    for (r, v) in &grupos {
        let mut r = r.clone();
        if let Some(c) = r.get(0..1) {
            r = c.to_uppercase() + &r[1..];
        }
        out.push_str(&format!("\n{r}: {}.", v.join(", ")));
    }
    out
}

/// Resposta ao `can_use_tool` (vai no stdin da CLI).
pub fn permission_response(
    request_id: &str,
    allow: bool,
    input: Value,
    message: Option<String>,
    updated_permissions: Option<Value>,
) -> String {
    let response = if allow {
        let mut o = serde_json::Map::new();
        o.insert("behavior".into(), Value::String("allow".into()));
        o.insert("updatedInput".into(), input);
        if let Some(up) = updated_permissions {
            o.insert("updatedPermissions".into(), up);
        }
        Value::Object(o)
    } else {
        let mut o = serde_json::Map::new();
        o.insert("behavior".into(), Value::String("deny".into()));
        o.insert(
            "message".into(),
            Value::String(message.unwrap_or_else(|| "Negado pelo usuário no Argus.".into())),
        );
        Value::Object(o)
    };
    serde_json::json!({
        "type": "control_response",
        "response": { "subtype": "success", "request_id": request_id, "response": response }
    })
    .to_string()
}

/// Classifica uma linha como resposta ao `initialize`: lista de modelos ou erro
/// (`subtype: "error"`, ou sucesso sem `models`). Outras linhas: None.
fn init_reply(v: &Value) -> Option<InitReply> {
    if v.get("type").and_then(Value::as_str) != Some("control_response") {
        return None;
    }
    let r = v.get("response")?;
    if r.get("subtype").and_then(Value::as_str) == Some("error") {
        let msg = s(r, "error");
        return Some(InitReply::Error(if msg.is_empty() {
            "a CLI recusou o pedido de inicialização".into()
        } else {
            msg.to_string()
        }));
    }
    let Some(list) = r.pointer("/response/models").and_then(Value::as_array) else {
        return Some(InitReply::Error(
            "a resposta da CLI não traz a lista de modelos (versão da CLI diferente?)".into(),
        ));
    };
    let mut models: Vec<ModelInfo> = list
        .iter()
        .filter_map(|m| {
            let value = m.get("value")?.as_str()?;
            let is_default = value == "default";
            if !is_default && !valid_model_name(value) {
                return None;
            }
            let desc = s(m, "description");
            let (head, tail) = desc.split_once(" · ").unwrap_or(("", desc));
            let display = s(m, "displayName");
            let resolved = s(m, "resolvedModel");
            let wide = value.to_ascii_lowercase().ends_with("[1m]")
                || display.to_ascii_lowercase().contains("1m context")
                || desc.to_ascii_lowercase().contains("1m context")
                || resolved.to_ascii_lowercase().contains("[1m]");
            let versioned_name = [head, display]
                .into_iter()
                .find_map(versioned_model_name)
                .or_else(|| pretty_resolved_model(resolved))
                .or_else(|| versioned_model_name(resolved));
            if is_default {
                // Qual modelo o padrão resolve, se a CLI disse.
                let which = if let Some(name) = versioned_name {
                    if wide {
                        format!("{name} · 1M")
                    } else {
                        name
                    }
                } else if !desc.trim().is_empty() {
                    desc.trim().to_string()
                } else {
                    "o padrão da CLI".to_string()
                };
                return Some(ModelInfo {
                    default: true,
                    ..ModelInfo::new(
                        value,
                        "Padrão (recomendado)",
                        format!("{which} — usado quando nenhum é escolhido"),
                    )
                });
            }
            let name = versioned_name
                .or_else(|| clean_model_display(display))
                .unwrap_or_else(|| value.to_string());
            let badge = if wide { "1M" } else { "" };
            let hint = if tail.trim().is_empty() && !looks_like_versioned_model(desc) {
                desc.trim()
            } else {
                tail.trim()
            };
            let hint = if wide {
                [hint, "Janela de 1M; custo maior."]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                hint.to_string()
            };
            Some(ModelInfo {
                badge: badge.into(),
                ..ModelInfo::new(value, name, hint)
            })
        })
        .collect();
    if let Some(index) = models
        .iter()
        .position(|m| m.value.eq_ignore_ascii_case("opus[1m]"))
    {
        if !models.iter().any(|m| m.value.eq_ignore_ascii_case("opus")) {
            let mut standard = models[index].clone();
            standard.value = "opus".into();
            standard.badge.clear();
            standard.hint = "Janela padrão; custo menor que 1M.".into();
            models.insert(index, standard);
        }
    }
    Some(InitReply::Models(models))
}

fn looks_like_versioned_model(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    ["opus", "sonnet", "haiku", "fable"]
        .iter()
        .any(|family| lower.contains(family))
        && value.chars().any(|c| c.is_ascii_digit())
}

fn versioned_model_name(value: &str) -> Option<String> {
    let value = value
        .trim()
        .replace(" (1M context)", "")
        .replace(" with 1M context", "");
    looks_like_versioned_model(&value).then_some(value)
}

fn clean_model_display(value: &str) -> Option<String> {
    let value = value.trim().replace(" (1M context)", "");
    (!value.is_empty()).then_some(value)
}

fn pretty_resolved_model(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let (family, tail) = ["opus", "sonnet", "haiku", "fable"]
        .iter()
        .find_map(|family| {
            let prefix = format!("claude-{family}-");
            lower.strip_prefix(&prefix).map(|tail| (*family, tail))
        })?;
    let numbers: Vec<&str> = tail
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .collect();
    let major = *numbers.first()?;
    let family = match family {
        "opus" => "Opus",
        "sonnet" => "Sonnet",
        "haiku" => "Haiku",
        _ => "Fable",
    };
    Some(match numbers.get(1).filter(|n| n.len() < 5) {
        Some(minor) => format!("{family} {major}.{minor}"),
        None => format!("{family} {major}"),
    })
}

/// Quanto esperar a resposta ao `initialize`. A CLI roda os hooks de início de
/// sessão do usuário antes de responder (visto: de 5 a 18 s numa máquina com
/// três hooks), por isso a folga é grande.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

/// Explica por que `which_bin` não achou a CLI. O instalador nativo deixa um
/// link em `~/.local/bin/claude`; se a pasta de versões for apagada, o link fica
/// pendurado e `which_bin` não distingue isso de "CLI nunca instalada".
fn claude_indisponivel(path: Option<&std::ffi::OsStr>) -> String {
    let generica = "A CLI claude não está instalada (não foi achada no PATH).".to_string();
    let Some(path) = path else { return generica };
    for dir in std::env::split_paths(path) {
        let link = dir.join("claude");
        let Ok(meta) = std::fs::symlink_metadata(&link) else {
            continue;
        };
        if !meta.file_type().is_symlink() || link.exists() {
            continue;
        }
        let destino = std::fs::read_link(&link)
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        return if destino.is_empty() {
            format!(
                "O link da CLI claude em {} está quebrado. Reinstale a CLI para continuar.",
                link.display()
            )
        } else {
            format!("O link da CLI claude em {} está quebrado: {} não existe. Reinstale a CLI para continuar.", link.display(), destino)
        };
    }
    generica
}

/// Sobe um `claude -p` que não grava sessão, manda só o pedido de controle
/// `initialize` (nenhuma mensagem: nenhum modelo é chamado), lê a resposta e
/// mata o processo. Falhas (CLI que encerra antes, resposta de erro, tempo
/// esgotado) voltam com o fim da saída de erro da CLI, para a interface mostrar.
fn probe_models() -> Result<Vec<ModelInfo>, String> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};
    use std::sync::mpsc::RecvTimeoutError;

    let exe = which_bin("claude")
        .ok_or_else(|| claude_indisponivel(std::env::var_os("PATH").as_deref()))?;
    let mut cmd = Command::new(&exe);
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
    ])
    .current_dir(std::env::temp_dir())
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Não foi possível executar {}: {e}", exe.display()))?;
    // O stdin fica aberto até a resposta: fechá-lo antes encerraria a CLI.
    let mut stdin = child.stdin.take();
    if let Some(stdin) = stdin.as_mut() {
        let line = serde_json::json!({ "type": "control_request", "request_id": "argus-modelos", "request": { "subtype": "initialize" } });
        let _ = stdin.write_all(format!("{line}\n").as_bytes());
        let _ = stdin.flush();
    }
    // Só o fim da saída de erro é guardado, para explicar uma falha.
    let errbuf = Arc::new(Mutex::new(String::new()));
    if let Some(mut stderr) = child.stderr.take() {
        let errbuf = errbuf.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut b = errbuf.lock().unwrap_or_else(|e| e.into_inner());
                b.push_str(&String::from_utf8_lossy(&chunk[..n]));
                if b.len() > 8192 {
                    let mut cut = b.len() - 4096;
                    while !b.is_char_boundary(cut) {
                        cut += 1;
                    }
                    b.drain(..cut);
                }
            }
        });
    }
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("O claude não abriu a saída.".into());
    };
    let (tx, rx) = std::sync::mpsc::channel::<Option<InitReply>>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(reply) = init_reply(&v) {
                let _ = tx.send(Some(reply));
                return;
            }
        }
        // A saída fechou sem resposta: a CLI encerrou.
        let _ = tx.send(None);
    });
    let got = rx.recv_timeout(PROBE_TIMEOUT);
    let _ = child.kill();
    let _ = child.wait();
    drop(stdin);
    let tail = || {
        let b = errbuf.lock().unwrap_or_else(|e| e.into_inner());
        let t = strip_ansi(&b)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let n = t.chars().count();
        let t: String = t.chars().skip(n.saturating_sub(400)).collect();
        if t.is_empty() {
            String::new()
        } else {
            format!(" Saída da CLI: {t}")
        }
    };
    match got {
        Ok(Some(InitReply::Models(m))) if !m.is_empty() => Ok(m),
        Ok(Some(InitReply::Models(_))) => Err("A CLI claude respondeu sem nenhum modelo.".into()),
        Ok(Some(InitReply::Error(e))) => Err(format!("A CLI claude recusou a consulta: {e}.")),
        Ok(None) | Err(RecvTimeoutError::Disconnected) => Err(format!(
            "A CLI claude encerrou sem informar os modelos.{}",
            tail()
        )),
        Err(RecvTimeoutError::Timeout) => Err(format!(
            "O claude não informou a lista de modelos em {} s.{}",
            PROBE_TIMEOUT.as_secs(),
            tail()
        )),
    }
}

/// Motivo legível de um `system/permission_denied`. A negação pela lista de
/// comandos liberados (`rule`) não ganha motivo: o cartão já explica esse caso.
fn denial_reason(v: &Value) -> Option<String> {
    let kind = v
        .get("decision_reason_type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let raw = v
        .get("decision_reason")
        .and_then(Value::as_str)
        .or_else(|| v.get("message").and_then(Value::as_str))
        .map(str::trim)
        .filter(|r| !r.is_empty());
    let text = match (kind, raw) {
        ("rule", _) => return None,
        ("classifier", Some(r)) => format!("Negado pelo classificador do modo Auto: {r}"),
        ("classifier", None) => "Negado pelo classificador do modo Auto.".to_string(),
        (_, Some(r)) => r.to_string(),
        (_, None) => return None,
    };
    Some(truncate_chars(&text, 400))
}

/// Hook que começou (`system/hook_started`): item discreto no chat.
fn hook_started(v: &Value) -> AgentEvent {
    let txt = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let name = Some(txt("hook_name"))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "hook".into());
    let event = Some(txt("hook_event"))
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| name.split(':').next().unwrap_or("").to_string());
    AgentEvent::Hook {
        name,
        event,
        outcome: "started".into(),
        code: None,
        detail: String::new(),
    }
}

/// Hook que terminou (`system/hook_response`): vira um item do chat (nome,
/// evento, resultado). O "falhou (código 0)" de antes era hook cancelado.
fn hook_de(v: &Value) -> AgentEvent {
    let txt = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let name = Some(txt("hook_name"))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "hook".into());
    let event = Some(txt("hook_event"))
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| name.split(':').next().unwrap_or("").to_string());
    let outcome = Some(txt("outcome"))
        .filter(|o| !o.is_empty())
        .unwrap_or_else(|| "success".into());
    let code = v.get("exit_code").and_then(Value::as_i64);
    let detail = ["stderr", "output", "stdout"]
        .iter()
        .find_map(|k| {
            v.get(*k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let detail: String = detail.chars().take(400).collect();
    AgentEvent::Hook {
        name,
        event,
        outcome,
        code,
        detail,
    }
}

/// Nova tentativa na API (`system/api_retry`), num formato tolerante: os campos que vierem.
fn aviso_de_retry(v: &Value) -> AgentEvent {
    let num = |k: &str| v.get(k).and_then(Value::as_u64);
    let mut text = String::from("A API falhou; tentando de novo");
    if let Some(a) = num("attempt") {
        text.push_str(&format!(" ({a}"));
        if let Some(m) = num("max_retries") {
            text.push_str(&format!(" de {m}"));
        }
        text.push(')');
    }
    if let Some(ms) = num("retry_delay_ms") {
        text.push_str(&format!(" em {:.0} s", ms as f64 / 1000.0));
    }
    let err = v.get("error_status").and_then(|e| {
        e.as_u64()
            .map(|n| n.to_string())
            .or_else(|| e.as_str().map(str::to_string))
    });
    let msg = v.get("error").and_then(|e| {
        e.as_str()
            .map(str::to_string)
            .or_else(|| e.get("message").and_then(Value::as_str).map(str::to_string))
    });
    match (err, msg) {
        (Some(s), Some(m)) => text.push_str(&format!(": {s} {m}")),
        (Some(s), None) => text.push_str(&format!(": {s}")),
        (None, Some(m)) => text.push_str(&format!(": {m}")),
        _ => {}
    }
    AgentEvent::Notice {
        level: "warn".into(),
        text,
    }
}

fn ev_is_empty_denial(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::Denied { tool, .. } if tool.is_empty())
}

/// Lê `loggedIn` da saída JSON de `claude auth status` (só o booleano).
fn parse_auth_status(out: &str) -> Option<bool> {
    out.lines()
        .chain(std::iter::once(out))
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .find_map(|v| v.get("loggedIn").and_then(Value::as_bool))
}

fn u(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn is_subagent_tool(name: &str) -> bool {
    matches!(name, "Task" | "Agent")
}

/// Junta os blocos de texto de um `content` (string ou lista de blocos),
/// sem o rodapé técnico "agentId: ..." que a CLI anexa para o modelo.
fn content_text(c: Option<&Value>) -> String {
    match c {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .filter(|t| !t.starts_with("agentId:"))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Parse de uma linha solta do `--output-format stream-json`, sem memória
/// entre linhas: marca os eventos internos e o início dos subagentes, mas não
/// reconhece o fim deles (isso exige o [`StreamParser`]).
pub fn parse_stream_json(line: &str) -> Vec<AgentEvent> {
    StreamParser::default().parse(line)
}

/// `SubagentStats` a partir do `tool_use_result` do fim de um subagente
/// (`totalDurationMs`, `totalTokens`, `totalToolUseCount`) ou do `usage` de um
/// `task_notification` (`duration_ms`, `total_tokens`, `tool_uses`). None se
/// nenhum número vier.
fn subagent_stats(id: &str, v: &Value) -> Option<AgentEvent> {
    let usage = v.get("usage");
    let num = |keys: &[&str]| {
        keys.iter().find_map(|k| {
            v.get(*k)
                .or_else(|| usage.and_then(|u| u.get(*k)))
                .and_then(Value::as_u64)
        })
    };
    let duration_ms = num(&["totalDurationMs", "duration_ms"]);
    let tokens = num(&["totalTokens", "total_tokens"]);
    let tool_uses = num(&["totalToolUseCount", "tool_uses"]);
    let model = v
        .get("resolvedModel")
        .or_else(|| v.get("model"))
        .or_else(|| usage.and_then(|u| u.get("model")))
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    if model.is_none() && duration_ms.is_none() && tokens.is_none() && tool_uses.is_none() {
        return None;
    }
    Some(AgentEvent::SubagentStats {
        id: id.to_string(),
        model,
        duration_ms,
        tokens,
        tool_uses,
    })
}

/// O relatório do subagente quando ele veio pelo *hand-back*, não embutido.
///
/// A partir da CLI 2.1.332 um subagente pode devolver o relatório por um canal
/// próprio: o `tool_result` do `Agent` deixa de trazer o texto e vira um
/// ponteiro — *"This agent's report was delivered to you as a message from
/// `<id>` (its SubagentHandback call). Read it there; it is not repeated
/// here."* O relatório fica em `tool_use_result.handbackReport.text`, e
/// `handback` marca o modo (`"send"`).
///
/// Sem isto o Argus gravava o ponteiro como se fosse o resultado: a conversa
/// ficava com "leia noutro lugar" no lugar do trabalho do subagente, e não
/// havia outro lugar na tela. Diagnosticado em 01/12/2026 com um transcript
/// de validação na mão (entrypoint `sdk-cli`, versão 2.1.332 —
/// o mesmo modo que o Argus usa).
fn handback_report(v: &Value) -> String {
    let r = v.get("handbackReport").or_else(|| v.get("handback_report"));
    match r {
        // `{ "text": "…" }` é a forma vista no transcript real.
        Some(Value::Object(_)) => content_text(r.and_then(|r| r.get("text"))),
        // Tolera o texto solto e a lista de blocos, que é como o resto do
        // protocolo costuma entregar conteúdo.
        Some(v @ (Value::String(_) | Value::Array(_))) => content_text(Some(v)),
        _ => String::new(),
    }
}

/// Parser com estado do stream-json do claude.
///
/// Formato conferido numa execução real (claude 2.1.220, fixture
/// `tests/fixtures/claude_subagent.jsonl`):
/// - o subagente nasce num bloco `tool_use` de nome `Agent` (versões antigas:
///   `Task`), com `input.{description, prompt, subagent_type}`; o `id` desse
///   bloco é o id do subagente;
/// - as mensagens `assistant`/`user` internas do subagente trazem
///   `parent_tool_use_id` igual a esse id (nulo no agente principal);
/// - o subagente termina no `tool_result` com o mesmo `tool_use_id`, numa
///   mensagem `user` do nível de quem o chamou; o topo dessa linha traz
///   `tool_use_result` com `status` e `content`.
///
/// Um mesmo processo pode imprimir MAIS DE UM `result`: quando um comando em
/// segundo plano termina depois da resposta, a CLI acorda sozinha, trabalha
/// mais um pouco e imprime outro `result`, cujo `modelUsage`/`total_cost_usd`
/// é o ACUMULADO do processo (visto numa execução real: 71055 tokens de cache
/// gravados no primeiro, 75008 no segundo). Por isso o parser guarda o último
/// total por sessão e emite só a diferença.
#[derive(Debug, Default)]
pub struct StreamParser {
    /// Subagentes abertos: id -> lançado em segundo plano (termina por
    /// `task_notification`, não pelo `tool_result`).
    open: HashMap<String, bool>,
    /// Ids de todo tool_use que criou subagente: o `tool_result` deles não vira `ToolResult`.
    spawned: std::collections::HashSet<String>,
    /// Último total acumulado informado por sessão, no processo em andamento
    /// (zerado por `begin_turn` quando um processo novo começa).
    totals: HashMap<String, SessionTotals>,
    /// Último pedido do agente principal por sessão: (id da mensagem, uso).
    ctx: HashMap<String, (String, ContextUsage)>,
    /// Tamanho da janela por modelo, informado pela CLI (`modelUsage.*.contextWindow`).
    windows: HashMap<String, u64>,
    /// `task_id` da CLI -> id do subagente solto (do `task_started`). O
    /// `task_updated` só traz o `task_id`.
    task_ids: HashMap<String, String>,
    /// Último texto de cada subagente aberto: vira o resultado quando o fim
    /// não vem pelo `task_notification` (que é quem traz o resumo).
    last_text: HashMap<String, String>,
    /// Subagentes soltos que o `task_updated` já deu por terminados e que
    /// ainda esperam o `task_notification`: id -> (ok, sessão).
    finished: HashMap<String, (bool, String)>,
    /// Motivo de cada negação informado pelo `system/permission_denied`, por
    /// `tool_use_id`: completa o `Denied` que só sai no `result`.
    denial_reasons: HashMap<String, String>,
    /// Chamadas que o próprio usuário recusou no cartão de permissão
    /// (`tool_result_meta[].permission_decision.source = "user_reject"`). O
    /// `result` as lista em `permission_denials` como qualquer negação, mas não
    /// são falta de permissão: não viram `Denied` (nem "Precisa de atenção").
    user_rejected: std::collections::HashSet<String>,
    /// Dono (subagente) do último `tool_use` visto. A CLI não diz de quem é um
    /// hook de ferramenta, mas o `PreToolUse`/`PostToolUse` sai logo depois do
    /// `tool_use` que o disparou: herda o dono dele.
    last_tool_scope: Option<String>,
    /// Dono de cada hook em andamento (`hook_id`): o `hook_response` vai para
    /// o mesmo lugar do `hook_started`.
    hook_scope: HashMap<String, Option<String>>,
}

/// Janela informada pela CLI para `model`: o nome exato ou, como a chave do
/// `modelUsage` pode trazer sufixos (`[1m]`, data), o que começar igual.
fn window_of(windows: &HashMap<String, u64>, model: &str) -> Option<u64> {
    if let Some(w) = windows.get(model) {
        return Some(*w);
    }
    let base = |m: &str| m.trim_end_matches("[1m]").to_string();
    let m = base(model);
    windows
        .iter()
        .filter(|(k, _)| {
            let k = base(k);
            !k.is_empty() && !m.is_empty() && (k.starts_with(&m) || m.starts_with(&k))
        })
        .map(|(_, w)| *w)
        .max()
}

#[derive(Debug, Default)]
struct SessionTotals {
    /// Por modelo (None = uso agregado, sem modelo).
    models: HashMap<Option<String>, TokenUsage>,
    cost: f64,
}

/// `cur - prev`, se `cur` for o acumulado de `prev` (nenhum campo diminuiu);
/// senão `cur` como veio (processo novo).
fn usage_delta(cur: &TokenUsage, prev: Option<&TokenUsage>) -> TokenUsage {
    let Some(p) = prev else { return cur.clone() };
    let grew = cur.input_tokens >= p.input_tokens
        && cur.output_tokens >= p.output_tokens
        && cur.cache_read >= p.cache_read
        && cur.cache_write >= p.cache_write
        && cur.cost_usd.unwrap_or(0.0) + 1e-12 >= p.cost_usd.unwrap_or(0.0);
    if !grew {
        return cur.clone();
    }
    TokenUsage {
        input_tokens: cur.input_tokens - p.input_tokens,
        output_tokens: cur.output_tokens - p.output_tokens,
        cache_read: cur.cache_read - p.cache_read,
        cache_write: cur.cache_write - p.cache_write,
        model: cur.model.clone(),
        cost_usd: cur
            .cost_usd
            .map(|c| (c - p.cost_usd.unwrap_or(0.0)).max(0.0)),
    }
}

impl StreamParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ocupação de contexto de uma mensagem `assistant` do agente principal. A
    /// mesma mensagem sai numa linha por bloco (mesmo `message.id`): cada campo
    /// fica com o maior valor visto. Devolve Some só quando o valor mudou.
    fn context_of(&mut self, v: &Value) -> Option<ContextUsage> {
        let us = v.pointer("/message/usage")?;
        let session = v
            .get("session_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let id = v
            .pointer("/message/id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let model = v
            .pointer("/message/model")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty() && !m.starts_with('<'))
            .map(str::to_string);
        // Mensagem sintética (erro local, sem chamada ao modelo): não muda o contexto.
        model.as_ref()?;
        let mut cur = ContextUsage {
            input_tokens: u(us, "input_tokens"),
            cache_read: u(us, "cache_read_input_tokens"),
            cache_write: u(us, "cache_creation_input_tokens"),
            output_tokens: u(us, "output_tokens"),
            window: model.as_deref().and_then(|m| window_of(&self.windows, m)),
            model,
        };
        if cur.total() == 0 && cur.output_tokens == 0 {
            return None;
        }
        if let Some((pid, p)) = self.ctx.get(&session) {
            if !id.is_empty() && *pid == id {
                cur.input_tokens = cur.input_tokens.max(p.input_tokens);
                cur.cache_read = cur.cache_read.max(p.cache_read);
                cur.cache_write = cur.cache_write.max(p.cache_write);
                cur.output_tokens = cur.output_tokens.max(p.output_tokens);
            }
            if *p == cur && *pid == id {
                return None;
            }
        }
        self.ctx.insert(session, (id, cur.clone()));
        Some(cur)
    }

    /// Fecha os subagentes soltos da sessão `sid` que terminaram sem
    /// `task_notification` (ver `task_updated`). O resultado é o último texto
    /// que o subagente escreveu.
    fn close_finished(&mut self, sid: &str) -> Vec<AgentEvent> {
        let ids: Vec<String> = self
            .finished
            .iter()
            .filter(|(_, (_, s))| s == sid)
            .map(|(id, _)| id.clone())
            .collect();
        let mut evs = Vec::new();
        for id in ids {
            let Some((ok, _)) = self.finished.remove(&id) else {
                continue;
            };
            if self.open.remove(&id).is_some() {
                let result = self.last_text.remove(&id).unwrap_or_default();
                evs.push(AgentEvent::SubagentEnd { id, ok, result });
            }
        }
        evs
    }

    pub fn parse(&mut self, line: &str) -> Vec<AgentEvent> {
        let line = line.trim();
        if line.is_empty() {
            return vec![];
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return vec![AgentEvent::Raw(line.to_string())];
        };
        // Não nulo = a mensagem pertence ao subagente com esse id.
        let parent = v.get("parent_tool_use_id").and_then(Value::as_str);
        match v.get("type").and_then(Value::as_str) {
            Some("control_request") => parse_control_request(&v).into_iter().collect(),
            Some("assistant") => self.ler_assistant(&v, parent),
            // Mensagens `user` só interessam pelo `tool_result` que encerra um subagente.
            Some("user") => self.ler_user(&v, parent),
            Some("result") => self.ler_result(&v),
            Some("system") => self.ler_system(&v),
            // Texto parcial do agente principal (os subagentes trazem `parent_tool_use_id`).
            Some("stream_event") => {
                let main = v.get("parent_tool_use_id").map_or(true, Value::is_null);
                let ev = v.get("event");
                let delta = ev.and_then(|e| e.get("type")).and_then(Value::as_str)
                    == Some("content_block_delta");
                let kind = ev
                    .and_then(|e| e.pointer("/delta/type"))
                    .and_then(Value::as_str);
                if !main || !delta {
                    return vec![];
                }
                match kind {
                    Some("text_delta") => match ev
                        .and_then(|e| e.pointer("/delta/text"))
                        .and_then(Value::as_str)
                    {
                        Some(t) if !t.is_empty() => vec![AgentEvent::TextDelta(t.to_string())],
                        _ => vec![],
                    },
                    // Raciocínio ao vivo (vem em `delta.thinking`).
                    Some("thinking_delta") => match ev
                        .and_then(|e| e.pointer("/delta/thinking"))
                        .and_then(Value::as_str)
                    {
                        Some(t) if !t.is_empty() => vec![AgentEvent::ThinkingDelta(t.to_string())],
                        _ => vec![],
                    },
                    _ => vec![],
                }
            }
            // Limite do plano (conferido no 2.1.220: `rate_limit_info` com
            // `rateLimitType`, `utilization`, `resetsAt` e `status`).
            Some("rate_limit_event") => {
                let Some(i) = v.get("rate_limit_info") else {
                    return vec![];
                };
                let Some(window) = i.get("rateLimitType").and_then(Value::as_str) else {
                    return vec![];
                };
                vec![AgentEvent::RateLimit {
                    window: window.to_string(),
                    utilization: i.get("utilization").and_then(Value::as_f64),
                    resets_at: i.get("resetsAt").and_then(Value::as_u64),
                    status: i
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                }]
            }
            Some(_) => vec![],
            None => vec![AgentEvent::Raw(line.to_string())],
        }
    }

    /// Mensagem do agente: texto, raciocínio e chamadas de ferramenta (a de subagente abre o cartão).
    fn ler_assistant(&mut self, v: &Value, parent: Option<&str>) -> Vec<AgentEvent> {
        let ctx = if parent.is_none() {
            self.context_of(v)
        } else {
            None
        };
        let Some(content) = v.pointer("/message/content").and_then(Value::as_array) else {
            return ctx.map(AgentEvent::Context).into_iter().collect();
        };
        let mut evs = Vec::new();
        for block in content {
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let t = s(block, "text");
                    if !t.is_empty() {
                        if let Some(p) = parent.filter(|p| self.open.contains_key(*p)) {
                            self.last_text.insert(p.to_string(), t.to_string());
                        }
                        evs.push(AgentEvent::Text(t.to_string()).scoped(parent));
                    }
                }
                Some("thinking") => {
                    let t = s(block, "thinking").trim();
                    if !t.is_empty() {
                        evs.push(AgentEvent::Thinking(t.to_string()).scoped(parent));
                    }
                }
                Some("tool_use") => {
                    let name = block.get("name").and_then(Value::as_str).unwrap_or("?");
                    let input = block.get("input").cloned().unwrap_or(Value::Null);
                    let start = match block.get("id").and_then(Value::as_str) {
                        Some(id) if is_subagent_tool(name) => {
                            self.open.insert(id.to_string(), false);
                            self.spawned.insert(id.to_string());
                            Some(AgentEvent::SubagentStart {
                                id: id.to_string(),
                                parent: parent.map(str::to_string),
                                description: s(&input, "description").to_string(),
                                subagent_type: s(&input, "subagent_type").to_string(),
                                prompt: s(&input, "prompt").to_string(),
                            })
                        }
                        _ => None,
                    };
                    self.last_tool_scope = parent.map(str::to_string);
                    evs.push(
                        AgentEvent::ToolUse {
                            name: name.to_string(),
                            input,
                        }
                        .scoped(parent),
                    );
                    evs.extend(start);
                }
                _ => {}
            }
        }
        evs.extend(ctx.map(AgentEvent::Context));
        evs
    }

    /// Mensagens `user` só interessam pelo `tool_result`: saída de ferramenta ou fim de subagente.
    fn ler_user(&mut self, v: &Value, parent: Option<&str>) -> Vec<AgentEvent> {
        let Some(content) = v.pointer("/message/content").and_then(Value::as_array) else {
            return vec![];
        };
        let tur = v.get("tool_use_result");
        if let Some(metas) = v.get("tool_result_meta").and_then(Value::as_array) {
            for m in metas {
                if m.pointer("/permission_decision/source")
                    .and_then(Value::as_str)
                    == Some("user_reject")
                {
                    let id = s(m, "id");
                    if !id.is_empty() {
                        self.user_rejected.insert(id.to_string());
                    }
                }
            }
        }
        let mut evs = Vec::new();
        for block in content {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let id = s(block, "tool_use_id");
            if !self.open.contains_key(id) {
                if !self.spawned.contains(id) {
                    let ok = !block
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let output =
                        truncate_chars(&content_text(block.get("content")), TOOL_OUTPUT_MAX);
                    evs.push(AgentEvent::ToolResult { ok, output }.scoped(parent));
                }
                continue;
            }
            let status = tur.map(|t| s(t, "status")).unwrap_or_default();
            let is_async = status.contains("async")
                || tur
                    .and_then(|t| t.get("isAsync"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            if is_async {
                // Lançado em segundo plano: continua aberto até o
                // `task_notification`. O evento sai só na virada, porque
                // a CLI repete o `tool_result` do mesmo subagente.
                if self.open.insert(id.to_string(), true) != Some(true) {
                    evs.push(AgentEvent::SubagentDetached { id: id.to_string() });
                }
                continue;
            }
            self.open.remove(id);
            if let Some(stats) = tur.and_then(|t| subagent_stats(id, t)) {
                evs.push(stats);
            }
            let is_error = block
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            // O hand-back vem primeiro: quando ele existe, o `content` e
            // o bloco trazem só o ponteiro ("leia noutro lugar"), e
            // gravar isso perderia o trabalho inteiro do subagente.
            let mut result = tur.map(handback_report).unwrap_or_default();
            if result.is_empty() {
                result = content_text(tur.and_then(|t| t.get("content")));
            }
            if result.is_empty() {
                result = content_text(block.get("content"));
            }
            evs.push(AgentEvent::SubagentEnd {
                id: id.to_string(),
                ok: !is_error && matches!(status, "" | "completed"),
                result,
            });
        }
        evs
    }

    /// Fim do turno: uso por modelo, custo descontado do acumulado, negações e o `Result`.
    fn ler_result(&mut self, v: &Value) -> Vec<AgentEvent> {
        let mut evs =
            self.close_finished(v.get("session_id").and_then(Value::as_str).unwrap_or(""));
        // Uso por modelo (preferido: já traz custo por modelo); senão o agregado.
        // Já inclui o consumo dos subagentes.
        let mut usages = Vec::new();
        if let Some(mu) = v
            .get("modelUsage")
            .and_then(Value::as_object)
            .filter(|m| !m.is_empty())
        {
            for (model, m) in mu {
                if let Some(w) = m
                    .get("contextWindow")
                    .and_then(Value::as_u64)
                    .filter(|w| *w > 0)
                {
                    self.windows.insert(model.clone(), w);
                }
                usages.push(TokenUsage {
                    input_tokens: u(m, "inputTokens"),
                    output_tokens: u(m, "outputTokens"),
                    cache_read: u(m, "cacheReadInputTokens"),
                    cache_write: u(m, "cacheCreationInputTokens"),
                    model: Some(model.clone()),
                    cost_usd: m.get("costUSD").and_then(Value::as_f64),
                });
            }
        } else if let Some(us) = v.get("usage") {
            usages.push(TokenUsage {
                input_tokens: u(us, "input_tokens"),
                output_tokens: u(us, "output_tokens"),
                cache_read: u(us, "cache_read_input_tokens"),
                cache_write: u(us, "cache_creation_input_tokens"),
                model: None,
                cost_usd: v.get("total_cost_usd").and_then(Value::as_f64),
            });
        }
        // Os totais são acumulados no processo: desconta o que o `result`
        // anterior desta sessão já informou.
        let totals = self
            .totals
            .entry(s(v, "session_id").to_string())
            .or_default();
        let usages: Vec<TokenUsage> = usages
            .into_iter()
            .map(|u| {
                let delta = usage_delta(&u, totals.models.get(&u.model));
                totals.models.insert(u.model.clone(), u);
                delta
            })
            .collect();
        let cost = v.get("total_cost_usd").and_then(Value::as_f64).map(|c| {
            let delta = if c + 1e-12 >= totals.cost {
                c - totals.cost
            } else {
                c
            };
            totals.cost = c;
            delta.max(0.0)
        });
        // Comando de barra que a própria CLI resolve (`/context`, `/cost`...): nenhum
        // modelo foi chamado, tudo vem zerado. Sem evento de uso, o turno não entra
        // nas métricas nem na contagem de turnos da tarefa.
        evs.extend(
            usages
                .into_iter()
                .filter(|u| !u.is_empty())
                .map(AgentEvent::Usage),
        );
        // Ferramentas negadas por falta de permissão (conferido no claude 2.1.220:
        // `permission_denials: [{ tool_name, tool_use_id, tool_input }]`).
        if let Some(denials) = v.get("permission_denials").and_then(Value::as_array) {
            for d in denials {
                if self.user_rejected.remove(s(d, "tool_use_id")) {
                    self.denial_reasons.remove(s(d, "tool_use_id"));
                    continue;
                }
                let ev = AgentEvent::Denied {
                    tool: s(d, "tool_name").to_string(),
                    command: d
                        .pointer("/tool_input/command")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    reason: self.denial_reasons.remove(s(d, "tool_use_id")),
                };
                if !ev_is_empty_denial(&ev) && !evs.contains(&ev) {
                    evs.push(ev);
                }
            }
        }
        let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        let sub_ok = v
            .get("subtype")
            .and_then(Value::as_str)
            .map_or(true, |s| s == "success");
        let ok = !is_error && sub_ok;
        let summary = v
            .get("result")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        // `result` vazio: sucesso sem texto, sem uso novo e sem negação. É o
        // que a CLI imprime quando nada novo aconteceu (num processo retomado,
        // um `result` de zero turnos antes de chamar o modelo; ou um `result`
        // repetido com o mesmo acumulado). Gravá-lo virava um "resultado ok,
        // custo 0" fantasma no meio do turno; o `result` de verdade vem depois.
        if ok && summary.trim().is_empty() && evs.is_empty() && cost.unwrap_or(0.0) <= 0.0 {
            return evs;
        }
        // A janela informada no `result` completa o último pedido da sessão.
        if let Some((_, c)) = v
            .get("session_id")
            .and_then(Value::as_str)
            .and_then(|sid| self.ctx.get_mut(sid))
        {
            let w = c.model.as_deref().and_then(|m| window_of(&self.windows, m));
            if w.is_some() && w != c.window {
                c.window = w;
                evs.push(AgentEvent::Context(c.clone()));
            }
        }
        evs.push(AgentEvent::Result { ok, summary, cost });
        evs
    }

    /// Dono de um hook de ferramenta. A CLI não diz (2.1.335) e a ordem não
    /// ajuda sozinha: no subagente o `PreToolUse` sai *antes* da linha do
    /// `tool_use` dele. Então:
    /// - um subagente em primeiro plano aberto: o agente principal está parado
    ///   esperando por ele, o hook é dele;
    /// - nenhum subagente aberto: é do turno;
    /// - vários, ou só em segundo plano: o dono do último `tool_use` visto.
    /// Hooks que não são de ferramenta (SessionStart, Stop...) são do turno.
    fn hook_owner(&self, v: &Value) -> Option<String> {
        let ev = s(v, "hook_event");
        let ev = if ev.is_empty() {
            s(v, "hook_name").split(':').next().unwrap_or("")
        } else {
            ev
        };
        if !matches!(
            ev,
            "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "PermissionRequest"
        ) {
            return None;
        }
        if self.open.is_empty() {
            return None;
        }
        let fg: Vec<&String> = self
            .open
            .iter()
            .filter(|(_, bg)| !**bg)
            .map(|(k, _)| k)
            .collect();
        match fg.as_slice() {
            [um] => Some((*um).clone()),
            _ => self.last_tool_scope.clone(),
        }
    }

    /// Mensagens `system`: sessão, negações, subagentes, compactação, hooks, avisos e segundo plano.
    fn ler_system(&mut self, v: &Value) -> Vec<AgentEvent> {
        match (
            v.get("subtype").and_then(Value::as_str),
            v.get("session_id").and_then(Value::as_str),
        ) {
            (Some("init"), Some(sid)) => vec![AgentEvent::Session(sid.to_string())],
            // Motivo da negação (conferido no 2.1.335): guarda até o `result`,
            // que é quem lista as negações do turno.
            (Some("permission_denied"), _) => {
                let id = s(v, "tool_use_id");
                if let Some(r) = denial_reason(v).filter(|_| !id.is_empty()) {
                    self.denial_reasons.insert(id.to_string(), r);
                }
                vec![]
            }
            // Fim de um subagente lançado em segundo plano.
            (Some("task_notification"), _) => {
                let id = s(v, "tool_use_id");
                self.finished.remove(id);
                self.last_text.remove(id);
                if self.open.get(id) == Some(&true) {
                    self.open.remove(id);
                    let stats = subagent_stats(id, v);
                    stats
                        .into_iter()
                        .chain([AgentEvent::SubagentEnd {
                            id: id.to_string(),
                            ok: s(v, "status") == "completed",
                            result: s(v, "summary").to_string(),
                        }])
                        .collect()
                } else {
                    vec![]
                }
            }
            // Andamento de um subagente aberto (conferido no 2.1.220).
            (Some("task_progress"), _) => {
                let id = s(v, "tool_use_id");
                if id.is_empty() || !self.open.contains_key(id) {
                    return vec![];
                }
                let u = v.get("usage");
                let n = |k: &str| u.and_then(|u| u.get(k)).and_then(Value::as_u64);
                vec![AgentEvent::SubagentProgress {
                    id: id.to_string(),
                    activity: s(v, "description").to_string(),
                    tokens: n("total_tokens"),
                    tool_uses: n("tool_uses"),
                    duration_ms: n("duration_ms"),
                }]
            }
            // Fim de uma compactação (pedida pelo Argus ou automática da CLI).
            (Some("compact_boundary"), _) => {
                let m = v.get("compact_metadata");
                let n = |k: &str| {
                    m.and_then(|m| m.get(k))
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                };
                vec![AgentEvent::Compacted {
                    pre_tokens: n("pre_tokens"),
                    post_tokens: n("post_tokens"),
                    trigger: m
                        .and_then(|m| m.get("trigger"))
                        .and_then(Value::as_str)
                        .unwrap_or("auto")
                        .to_string(),
                }]
            }
            // Hook que começou/terminou: vira item discreto no chat.
            // Hook de ferramenta de um subagente vai para o chat dele.
            (Some("hook_started"), _) => {
                let scope = self.hook_owner(v);
                let id = s(v, "hook_id");
                if !id.is_empty() {
                    self.hook_scope.insert(id.to_string(), scope.clone());
                }
                vec![hook_started(v).scoped(scope.as_deref())]
            }
            (Some("hook_response"), _) => {
                let id = s(v, "hook_id");
                let scope = match self.hook_scope.remove(id) {
                    Some(sc) => sc,
                    None => self.hook_owner(v),
                };
                vec![hook_de(v).scoped(scope.as_deref())]
            }
            (Some("notification"), _) => match v
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|t| !t.is_empty())
            {
                // O "ctrl+o" do texto é do terminal interativo, não daqui.
                Some(t) => vec![AgentEvent::Notice {
                    level: if v
                        .get("key")
                        .and_then(Value::as_str)
                        .is_some_and(|k| k.contains("error"))
                    {
                        "warn".into()
                    } else {
                        "info".into()
                    },
                    text: t.split(" · ctrl+").next().unwrap_or(t).to_string(),
                }],
                None => vec![],
            },
            // Nova tentativa na API (formato tolerante: os campos que vierem).
            (Some("api_retry"), _) => vec![aviso_de_retry(v)],
            // Lista corrente do trabalho em segundo plano (conferido na 2.1.220:
            // `tasks` com `task_id`/`task_type`/`description`, e `[]` quando
            // nada está de pé). É a única fonte que diz, a qualquer momento,
            // se matar a CLI agora joga trabalho fora.
            (Some("background_tasks_changed"), sid) => {
                let mut evs = self.close_finished(sid.unwrap_or(""));
                if let Some(tasks) = v.get("tasks").and_then(Value::as_array) {
                    evs.push(AgentEvent::BackgroundTasks { live: tasks.len() });
                }
                evs
            }
            (Some("task_started"), _) => {
                let id = s(v, "tool_use_id");
                let task = s(v, "task_id");
                if !task.is_empty() && self.open.contains_key(id) {
                    self.task_ids.insert(task.to_string(), id.to_string());
                }
                vec![]
            }
            // Fim de um subagente solto visto pelo estado da tarefa. Quase
            // sempre o `task_notification` vem logo atrás e fecha com o
            // resumo; quando o agente principal já leu o resultado sozinho
            // (TaskOutput), a CLI não notifica, e o subagente ficava
            // "em segundo plano" para sempre na tela. Quem fecha nesse caso
            // é a próxima lista de segundo plano ou o `result` da sessão.
            (Some("task_updated"), sid) => {
                let status = v
                    .pointer("/patch/status")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if matches!(
                    status,
                    "completed" | "failed" | "killed" | "stopped" | "cancelled"
                ) {
                    if let Some(id) = self.task_ids.remove(s(v, "task_id")) {
                        if self.open.get(&id) == Some(&true) {
                            self.finished
                                .insert(id, (status == "completed", sid.unwrap_or("").to_string()));
                        }
                    }
                }
                vec![]
            }
            // task_started/task_progress/task_updated, status e hooks ok: sem evento de UI.
            _ => vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Processo que só mandou o `result` vazio (descartado) fecha com sucesso;
    /// com um `result` de verdade, o tracker não acrescenta outro.
    #[test]
    fn so_result_fantasma_fecha_o_turno() {
        let fantasma = r#"{"type":"result","subtype":"success","is_error":false,"result":"","total_cost_usd":0,"session_id":"s"}"#;
        let mut t = PartialUsage::default();
        let evs = StreamParser::default().parse(fantasma);
        assert!(evs.is_empty());
        t.observe(fantasma, &evs);
        let fim = t.finish(TurnEnd::Exited { ok: true });
        assert!(matches!(
            fim.as_slice(),
            [AgentEvent::Result { ok: true, .. }]
        ));

        let mut t = PartialUsage::default();
        t.observe(fantasma, &[]);
        t.observe(
            fantasma,
            &[AgentEvent::Result {
                ok: true,
                summary: "x".into(),
                cost: None,
            }],
        );
        assert!(t.finish(TurnEnd::Exited { ok: true }).is_empty());

        let mut t = PartialUsage::default();
        t.observe(fantasma, &[]);
        assert!(t.finish(TurnEnd::Cancelled).is_empty());
    }

    const INIT: &str = r#"{"type":"system","subtype":"init","cwd":"C:\\x","session_id":"0730ecc5-b2da","model":"claude-haiku-4-5-20251001"}"#;
    const HOOK: &str = r#"{"type":"system","subtype":"hook_started","session_id":"0730ecc5-b2da"}"#;
    const MIXED: &str = r#"{"type":"assistant","message":{"model":"m","content":[{"type":"thinking","thinking":"..."},{"type":"text","text":"Vou listar"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}],"usage":{"input_tokens":9}},"session_id":"s"}"#;
    // Recortado de uma execução real (claude 2.1.x, `--output-format stream-json --verbose`).
    const RESULT: &str = r#"{"is_error":false,"num_turns":1,"stop_reason":"end_turn","session_id":"0730ecc5-b2da","total_cost_usd":0.070944,"usage":{"input_tokens":9,"cache_creation_input_tokens":35305,"cache_read_input_tokens":0,"output_tokens":65},"modelUsage":{"claude-haiku-4-5-20251001":{"inputTokens":9,"outputTokens":65,"cacheReadInputTokens":0,"cacheCreationInputTokens":35305,"costUSD":0.070944}},"subtype":"success","result":"oi \"aspas\" 100%","type":"result"}"#;

    #[test]
    fn parses_fixtures() {
        let p = ClaudeProvider::new();
        assert_eq!(
            p.parse_line(INIT),
            vec![AgentEvent::Session("0730ecc5-b2da".into())]
        );
        assert_eq!(
            p.parse_line(HOOK),
            vec![AgentEvent::Hook {
                name: "hook".into(),
                event: "hook".into(),
                outcome: "started".into(),
                code: None,
                detail: String::new()
            }]
        );
        let mut evs = p.parse_line(MIXED);
        assert_eq!(evs.len(), 4);
        assert_eq!(evs.remove(0), AgentEvent::Thinking("...".into()));
        assert!(
            matches!(&evs[2], AgentEvent::Context(c) if c.input_tokens == 9 && c.model.as_deref() == Some("m"))
        );
        assert_eq!(evs[0], AgentEvent::Text("Vou listar".into()));
        match &evs[1] {
            AgentEvent::ToolUse { name, input } => {
                assert_eq!(name, "Bash");
                assert_eq!(input["command"], "ls");
            }
            o => panic!("{o:?}"),
        }
        assert_eq!(
            p.parse_line(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"falhou"}]}}"#),
            vec![AgentEvent::ToolResult { ok: false, output: "falhou".into() }]
        );
        assert!(p.parse_line(r#"{"type":"rate_limit_event"}"#).is_empty());
        // Linhas reais (2.1.220): hook vira item do chat, notificação vira aviso.
        assert_eq!(
            p.parse_line(r#"{"type":"system","subtype":"hook_started","hook_name":"SessionStart:startup","hook_event":"SessionStart"}"#),
            vec![AgentEvent::Hook { name: "SessionStart:startup".into(), event: "SessionStart".into(), outcome: "started".into(), code: None, detail: String::new() }]
        );
        assert_eq!(
            p.parse_line(r#"{"type":"system","subtype":"hook_response","hook_name":"SessionStart:startup","output":"","stdout":"","stderr":"","exit_code":0,"outcome":"success"}"#),
            vec![AgentEvent::Hook { name: "SessionStart:startup".into(), event: "SessionStart".into(), outcome: "success".into(), code: Some(0), detail: String::new() }]
        );
        assert_eq!(
            p.parse_line(r#"{"type":"system","subtype":"notification","key":"stop-hook-error","text":"Stop hook error occurred · ctrl+o to see","priority":"immediate"}"#),
            vec![AgentEvent::Notice { level: "warn".into(), text: "Stop hook error occurred".into() }]
        );
        let bad = p.parse_line(r#"{"type":"system","subtype":"hook_response","hook_name":"Stop","stderr":"boom","exit_code":2,"outcome":"error"}"#);
        assert_eq!(
            bad,
            vec![AgentEvent::Hook {
                name: "Stop".into(),
                event: "Stop".into(),
                outcome: "error".into(),
                code: Some(2),
                detail: "boom".into()
            }]
        );
        // 2.1.335: com --include-hook-events vem o evento e o id.
        let pre = p.parse_line(r#"{"type":"system","subtype":"hook_response","hook_id":"h1","hook_name":"PreToolUse:Bash","hook_event":"PreToolUse","output":"bloqueado","stdout":"","stderr":"","exit_code":2,"outcome":"error"}"#);
        assert_eq!(
            pre,
            vec![AgentEvent::Hook {
                name: "PreToolUse:Bash".into(),
                event: "PreToolUse".into(),
                outcome: "error".into(),
                code: Some(2),
                detail: "bloqueado".into()
            }]
        );
        let retry = p.parse_line(r#"{"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"retry_delay_ms":4000,"error_status":529}"#);
        assert_eq!(
            retry,
            vec![AgentEvent::Notice {
                level: "warn".into(),
                text: "A API falhou; tentando de novo (2 de 10) em 4 s: 529".into()
            }]
        );
        assert!(p
            .parse_line(r#"{"type":"system","subtype":"status","status":"requesting"}"#)
            .is_empty());
        let th = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"vejamos"}},"parent_tool_use_id":null,"session_id":"s"}"#;
        assert_eq!(
            p.parse_line(th),
            vec![AgentEvent::ThinkingDelta("vejamos".into())]
        );
        // Linha real (claude 2.1.220).
        let rl = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","resetsAt":1795525200,"rateLimitType":"seven_day","utilization":0.62,"isUsingOverage":false},"session_id":"s"}"#;
        assert_eq!(
            p.parse_line(rl),
            vec![AgentEvent::RateLimit {
                window: "seven_day".into(),
                utilization: Some(0.62),
                resets_at: Some(1795525200),
                status: "allowed_warning".into()
            }]
        );
        assert_eq!(
            p.parse_line("texto solto"),
            vec![AgentEvent::Raw("texto solto".into())]
        );
        assert!(p.parse_line("  ").is_empty());
    }

    #[test]
    fn result_with_usage() {
        let evs = parse_stream_json(RESULT);
        assert_eq!(evs.len(), 2);
        assert_eq!(
            evs[0],
            AgentEvent::Usage(TokenUsage {
                input_tokens: 9,
                output_tokens: 65,
                cache_read: 0,
                cache_write: 35305,
                model: Some("claude-haiku-4-5-20251001".into()),
                cost_usd: Some(0.070944),
            })
        );
        assert_eq!(
            evs[1],
            AgentEvent::Result {
                ok: true,
                summary: "oi \"aspas\" 100%".into(),
                cost: Some(0.070944)
            }
        );
        // Comando resolvido pela própria CLI (`/context`, `/cost`...): nenhum modelo
        // chamado, tudo zerado -> sem evento de uso.
        let evs = parse_stream_json(
            r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":412,"duration_api_ms":0,"num_turns":0,"result":"Context Usage","total_cost_usd":0,"usage":{"input_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":0},"modelUsage":{}}"#,
        );
        assert_eq!(
            evs,
            vec![AgentEvent::Result {
                ok: true,
                summary: "Context Usage".into(),
                cost: Some(0.0)
            }]
        );
        // Sem modelUsage: usa o agregado.
        let evs = parse_stream_json(
            r#"{"type":"result","subtype":"error_max_turns","is_error":true,"usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":3,"cache_creation_input_tokens":4}}"#,
        );
        assert!(
            matches!(&evs[0], AgentEvent::Usage(u) if u.cache_read == 3 && u.cache_write == 4 && u.model.is_none())
        );
        assert!(matches!(&evs[1], AgentEvent::Result { ok: false, .. }));
    }

    /// Dois `result` no mesmo processo (a CLI acordou com o fim de um comando em
    /// segundo plano): o segundo traz o acumulado. Números de uma execução real.
    #[test]
    fn second_result_of_a_process_is_cumulative() {
        let first = r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s1","result":"pronto.","total_cost_usd":0.144613,"modelUsage":{"claude-haiku-4-5-20251001":{"inputTokens":18,"outputTokens":497,"cacheReadInputTokens":0,"cacheCreationInputTokens":71055,"costUSD":0.144613}}}"#;
        let second = r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s1","result":"Servidor iniciado.","total_cost_usd":0.1669749,"modelUsage":{"claude-haiku-4-5-20251001":{"inputTokens":44,"outputTokens":1080,"cacheReadInputTokens":115149,"cacheCreationInputTokens":75008,"costUSD":0.1669749}}}"#;
        let p = ClaudeProvider::new();
        let a = p.parse_line(first);
        assert!(
            matches!(&a[0], AgentEvent::Usage(u) if u.cache_write == 71055 && u.cost_usd == Some(0.144613))
        );
        let b = p.parse_line(second);
        match &b[0] {
            AgentEvent::Usage(u) => {
                assert_eq!(
                    (u.input_tokens, u.output_tokens, u.cache_read, u.cache_write),
                    (26, 583, 115149, 3953)
                );
                assert!(
                    (u.cost_usd.unwrap() - 0.0223619).abs() < 1e-9,
                    "{:?}",
                    u.cost_usd
                );
            }
            o => panic!("{o:?}"),
        }
        assert!(
            matches!(&b[1], AgentEvent::Result { cost: Some(c), .. } if (c - 0.0223619).abs() < 1e-9)
        );
        // A soma dos eventos é o total real do processo, não o dobro.
        let total: f64 = [&a[0], &b[0]]
            .iter()
            .map(|e| match e {
                AgentEvent::Usage(u) => u.cost_usd.unwrap(),
                _ => 0.0,
            })
            .sum();
        assert!((total - 0.1669749).abs() < 1e-9);
        // Um terceiro `result` idêntico (nada novo) não gera uso.
        assert!(
            matches!(p.parse_line(second).as_slice(), [AgentEvent::Result { cost: Some(c), .. }] if *c == 0.0)
        );
        // Processo novo da mesma sessão (`--resume`): os totais recomeçam do zero.
        p.begin_turn(Some("s1"));
        let c = p.parse_line(second);
        assert!(
            matches!(&c[0], AgentEvent::Usage(u) if u.cache_write == 75008 && u.cost_usd == Some(0.1669749))
        );
        // Outra sessão não é afetada pelos totais desta.
        let other = first.replace("\"s1\"", "\"s2\"");
        assert!(matches!(&p.parse_line(&other)[0], AgentEvent::Usage(u) if u.cache_write == 71055));
        // Sem `begin_turn`, um total menor que o anterior é tratado como processo novo.
        assert!(matches!(&p.parse_line(first)[0], AgentEvent::Usage(u) if u.cache_write == 71055));
    }

    #[test]
    fn task_command_shape() {
        let c = ClaudeProvider::with_flags(CliFlags::ALL).task_command(
            "oi \"x\" 100%\nlinha",
            Path::new("."),
            None,
            &TurnOptions::default(),
        );
        let tail = [
            "--exclude-dynamic-system-prompt-sections",
            "--permission-mode",
            "acceptEdits",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--include-hook-events",
        ];
        assert_eq!(c.args, [&["-p"][..], &tail].concat());
        assert_eq!(c.stdin.as_deref(), Some("oi \"x\" 100%\nlinha"));
        let c = ClaudeProvider::with_flags(CliFlags::ALL).task_command(
            "e agora?",
            Path::new("."),
            Some("abc"),
            &TurnOptions::default(),
        );
        assert_eq!(c.args, [&["-p", "--resume", "abc"][..], &tail].concat());
        // Modelo e aviso de ambiente acompanham também a retomada; nunca entra `--add-dir` do projeto.
        let opts = TurnOptions {
            model: Some("opus[1m]".into()),
            system_note: Some("cópia isolada do projeto x".into()),
            ..Default::default()
        };
        let c = ClaudeProvider::with_flags(CliFlags::ALL).task_command(
            "oi",
            Path::new("."),
            Some("abc"),
            &opts,
        );
        let extra = [
            "-p",
            "--resume",
            "abc",
            "--model",
            "opus[1m]",
            "--append-system-prompt",
            "cópia isolada do projeto x",
        ];
        assert_eq!(c.args, [&extra[..], &tail].concat());
        assert!(!c.args.iter().any(|a| a == "--add-dir"));
        let bad = TurnOptions {
            model: Some("--dangerously-skip-permissions".into()),
            ..Default::default()
        };
        assert_eq!(
            ClaudeProvider::with_flags(CliFlags::ALL)
                .task_command("oi", Path::new("."), None, &bad)
                .args,
            [&["-p"][..], &tail].concat()
        );
    }

    #[test]
    fn host_command_keeps_the_same_flags_and_adds_stream_input() {
        let p = ClaudeProvider::with_flags(CliFlags::ALL);
        let c = p
            .host_command(Path::new("."), None, &TurnOptions::default())
            .unwrap();
        assert!(
            c.stdin.is_none(),
            "no host o prompt vai por mensagem, não pelo stdin inteiro"
        );
        assert!(c
            .args
            .windows(2)
            .any(|w| w == ["--input-format", "stream-json"]));
        assert!(c
            .args
            .windows(2)
            .any(|w| w == ["--output-format", "stream-json"]));
        assert!(!c.args.iter().any(|a| a == "--resume"));
        // O comum continua sem entrada em stream: um processo por turno.
        assert!(!p
            .task_command("oi", Path::new("."), None, &TurnOptions::default())
            .args
            .iter()
            .any(|a| a == "--input-format"));
    }

    #[test]
    fn host_message_and_turn_end_are_recognized() {
        let p = ClaudeProvider::with_flags(CliFlags::ALL);
        let m: Value = serde_json::from_str(&p.host_message("faz isso", "msg-7")).unwrap();
        assert_eq!(m["type"], "user");
        assert_eq!(m["uuid"], "msg-7");
        assert_eq!(m["message"]["role"], "user");
        assert_eq!(m["message"]["content"], "faz isso");
        assert_eq!(m["parent_tool_use_id"], Value::Null);
        assert!(p.host_turn_ended(r#"{"type":"result","subtype":"success"}"#));
        assert!(!p.host_turn_ended(r#"{"type":"system","subtype":"init"}"#));
        assert!(!p.host_turn_ended("texto que não é json"));
        // Linhas reais da conversa 64: a CLI acordou com o fim de um comando
        // em segundo plano. Só o `init` (e o que vem do modelo) abre turno.
        assert!(p.host_turn_started(r#"{"type":"system","subtype":"init","cwd":"/x"}"#));
        assert!(p.host_turn_started(r#"{"type":"assistant","message":{"content":[]}}"#));
        assert!(p.host_turn_started(r#"{"type":"stream_event","event":{"type":"message_start"}}"#));
        assert!(!p.host_turn_started(
            r#"{"type":"system","subtype":"task_notification","task_id":"b1"}"#
        ));
        assert!(!p.host_turn_started(
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[]}"#
        ));
        assert!(!p.host_turn_started(
            r#"{"type":"command_lifecycle","command_uuid":"c","state":"completed"}"#
        ));
        assert!(!p.host_turn_started(r#"{"type":"rate_limit_event"}"#));
        assert!(!p.host_turn_started(r#"{"type":"result","subtype":"success"}"#));
        // Subagente em segundo plano falando depois do `result`: não abre turno.
        assert!(!p.host_turn_started(
            r#"{"type":"assistant","parent_tool_use_id":"toolu_01X","message":{"content":[]}}"#
        ));
        assert!(p.host_turn_started(
            r#"{"type":"assistant","parent_tool_use_id":null,"message":{"content":[]}}"#
        ));
        // CLI 2.1.220: sem `user_message_uuids`, mas o lifecycle devolve o uuid
        // enviado. É o que permite manter o host vivo depois do `result`.
        assert_eq!(
            p.host_result_message_ids(r#"{"type":"result","uuid":"x","num_turns":1}"#),
            None
        );
        assert_eq!(
            p.host_ack_id(
                r#"{"type":"command_lifecycle","command_uuid":"msg-7","state":"started"}"#
            )
            .as_deref(),
            Some("msg-7")
        );
    }

    #[test]
    fn access_modes_args() {
        use crate::permissions::AccessMode;
        let mode = |flags: CliFlags, access| {
            let c = ClaudeProvider::with_flags(flags).task_command(
                "oi",
                Path::new("."),
                None,
                &TurnOptions {
                    access,
                    ..Default::default()
                },
            );
            let i = c.args.iter().position(|a| a == "--permission-mode");
            (
                i.map(|i| c.args[i + 1].clone()),
                c.args.iter().any(|a| a == "--dangerously-skip-permissions"),
            )
        };
        assert_eq!(
            mode(CliFlags::ALL, AccessMode::Plan),
            (Some("default".into()), false)
        );
        let plan = ClaudeProvider::with_flags(CliFlags::ALL).task_command(
            "oi",
            Path::new("."),
            None,
            &TurnOptions {
                access: AccessMode::Plan,
                ..Default::default()
            },
        );
        assert!(
            plan.args.iter().any(|a| a == "Write")
                && plan.args.iter().any(|a| a == "Bash(git status:*)")
        );
        assert!(
            !plan.args.iter().any(|a| a == "WebFetch"),
            "projeto em Planejar não vai à web"
        );
        // Chat geral: Planejar com a web e a escrita só na pasta pessoal.
        let chat = ClaudeProvider::with_flags(CliFlags::ALL).task_command(
            "oi",
            &crate::chat_geral::dir(),
            None,
            &TurnOptions {
                access: AccessMode::Plan,
                ..Default::default()
            },
        );
        let fim = chat
            .args
            .iter()
            .position(|a| a == "--disallowedTools")
            .unwrap();
        for t in ["WebSearch", "WebFetch", "Edit(~/**)"] {
            assert!(chat.args[..fim].iter().any(|a| a == t), "{t}");
        }
        assert!(chat.args[fim..].iter().any(|a| a == "Edit(~/.ssh/**)"));
        assert!(!chat.args.iter().any(|a| a == "Write"));
        assert_eq!(
            mode(CliFlags::ALL, AccessMode::Bypass),
            (Some("bypassPermissions".into()), false)
        );
        assert_eq!(
            mode(CliFlags::ALL, AccessMode::Normal),
            (Some("acceptEdits".into()), false)
        );
        let old = CliFlags {
            plan: false,
            bypass: false,
            ..CliFlags::ALL
        };
        assert_eq!(mode(old, AccessMode::Bypass), (None, true));
        assert_eq!(mode(old, AccessMode::Plan), (Some("default".into()), false));
        let f = CliFlags::from_help(
            r#"--permission-mode <mode> (choices: "acceptEdits", "auto", "bypassPermissions", "manual", "dontAsk", "plan")"#,
        );
        assert!(f.plan && f.bypass);
    }

    /// Linha real (claude 2.1.220) do fim de um `/compact` com `--resume`.
    #[test]
    fn compact_boundary_becomes_event() {
        let l = r#"{"type":"system","subtype":"compact_boundary","session_id":"s","compact_metadata":{"trigger":"manual","pre_tokens":39252,"post_tokens":2663}}"#;
        assert!(matches!(&ClaudeProvider::new().parse_line(l)[..],
            [AgentEvent::Compacted { pre_tokens: 39252, post_tokens: 2663, trigger }] if trigger == "manual"));
    }

    #[test]
    fn fork_flag_only_with_resume() {
        let p = ClaudeProvider::with_flags(CliFlags::ALL);
        let opts = TurnOptions {
            fork: true,
            ..Default::default()
        };
        let a = p
            .task_command("oi", Path::new("."), Some("s1"), &opts)
            .args
            .join(" ");
        assert!(a.contains("--resume s1 --fork-session"), "{a}");
        let a = p
            .task_command("oi", Path::new("."), None, &opts)
            .args
            .join(" ");
        assert!(!a.contains("--fork-session"), "{a}");
    }

    #[test]
    fn permission_prompt_tool_flag() {
        let help = "--permission-prompt-tool <tool>\n--input-format <format>";
        let f = CliFlags::from_help(help);
        assert!(f.permission_prompt_tool);
        let c = ClaudeProvider::with_flags(f)
            .host_command(Path::new("."), None, &TurnOptions::default())
            .unwrap();
        let a = c.args.join(" ");
        assert!(a.contains("--permission-prompt-tool stdio"), "{a}");
        // spawn por turno (sem stream_input) não usa.
        let t = ClaudeProvider::with_flags(f).task_command(
            "oi",
            Path::new("."),
            None,
            &TurnOptions::default(),
        );
        assert!(!t.args.iter().any(|a| a == "--permission-prompt-tool"));
    }

    #[test]
    fn parses_can_use_tool_control_request() {
        let line = r#"{"type":"control_request","request_id":"req-1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"},"tool_use_id":"toolu_1","permission_suggestions":[{"type":"addRules"}]}}"#;
        let mut p = StreamParser::default();
        let evs = p.parse(line);
        assert_eq!(evs.len(), 1);
        match &evs[0] {
            AgentEvent::PermissionRequest {
                request,
                tool,
                input,
                tool_use_id,
                suggestions,
                ..
            } => {
                assert_eq!(request, "req-1");
                assert_eq!(tool, "Bash");
                assert_eq!(input.get("command").and_then(|v| v.as_str()), Some("ls"));
                assert_eq!(tool_use_id.as_deref(), Some("toolu_1"));
                assert_eq!(suggestions.len(), 1);
            }
            other => panic!("esperava PermissionRequest, veio {other:?}"),
        }
    }

    #[test]
    fn permission_response_shape() {
        let allow = permission_response(
            "req-1",
            true,
            serde_json::json!({"command":"ls"}),
            None,
            None,
        );
        let v: serde_json::Value = serde_json::from_str(&allow).unwrap();
        assert_eq!(v["type"], "control_response");
        assert_eq!(v["response"]["request_id"], "req-1");
        assert_eq!(v["response"]["response"]["behavior"], "allow");
        assert_eq!(v["response"]["response"]["updatedInput"]["command"], "ls");
        let deny = permission_response(
            "req-2",
            false,
            serde_json::json!({}),
            Some("nao".into()),
            None,
        );
        let v: serde_json::Value = serde_json::from_str(&deny).unwrap();
        assert_eq!(v["response"]["response"]["behavior"], "deny");
        assert_eq!(v["response"]["response"]["message"], "nao");
    }

    #[test]
    fn budget_and_fallback_flags() {
        let opts = TurnOptions {
            max_budget_usd: Some(2.5),
            fallback_model: Some("sonnet".into()),
            effort: Some("high".into()),
            ..Default::default()
        };
        let c = ClaudeProvider::with_flags(CliFlags::ALL).task_command(
            "oi",
            Path::new("."),
            None,
            &opts,
        );
        let a = c.args.join(" ");
        assert!(
            a.contains("--max-budget-usd 2.50")
                && a.contains("--fallback-model sonnet")
                && a.contains("--effort high"),
            "{a}"
        );
        // Valores inválidos ficam de fora.
        let bad = TurnOptions {
            max_budget_usd: Some(-1.0),
            fallback_model: Some("x; rm".into()),
            effort: Some("ultra".into()),
            ..Default::default()
        };
        let a = ClaudeProvider::with_flags(CliFlags::ALL)
            .task_command("oi", Path::new("."), None, &bad)
            .args
            .join(" ");
        assert!(
            !a.contains("--max-budget-usd")
                && !a.contains("--fallback-model")
                && !a.contains("--effort"),
            "{a}"
        );
    }

    #[test]
    fn old_cli_gets_no_new_flags() {
        let old = CliFlags::from_help(
            "--model <model>
--verbose",
        );
        assert_eq!(
            old,
            CliFlags {
                exclude_dynamic: false,
                partial_messages: false,
                plan: false,
                bypass: false,
                effort: false,
                limits: false,
                agents: false,
                hook_events: false,
                permission_prompt_tool: false
            }
        );
        let c = ClaudeProvider::with_flags(old).task_command(
            "oi",
            Path::new("."),
            None,
            &TurnOptions::default(),
        );
        assert!(!c.args.iter().any(|a| a == "--include-partial-messages"
            || a == "--exclude-dynamic-system-prompt-sections"));
        // CLI sem `--agents` não recebe o elenco: ela recusaria a opção e todo
        // turno falharia.
        let com_elenco = TurnOptions {
            elenco: vec![crate::agents::elenco::Papel {
                nome: "mural-core".into(),
                descricao: "d".into(),
                arquivos: vec!["src/**".into()],
                criterio: "c".into(),
            }],
            ..Default::default()
        };
        let c =
            ClaudeProvider::with_flags(old).task_command("oi", Path::new("."), None, &com_elenco);
        assert!(!c.args.iter().any(|a| a == "--agents"));
        // Com a opção disponível, o elenco vai junto.
        let c = ClaudeProvider::with_flags(CliFlags::ALL).task_command(
            "oi",
            Path::new("."),
            None,
            &com_elenco,
        );
        let i = c
            .args
            .iter()
            .position(|a| a == "--agents")
            .expect("o elenco tem de ir");
        let v: serde_json::Value = serde_json::from_str(&c.args[i + 1]).unwrap();
        assert!(v["mural-core"]["prompt"]
            .as_str()
            .unwrap()
            .contains("@mural-core"));
        // Conversa sem enxame não ganha a opção.
        let c = ClaudeProvider::with_flags(CliFlags::ALL).task_command(
            "oi",
            Path::new("."),
            None,
            &TurnOptions::default(),
        );
        assert!(
            !c.args.iter().any(|a| a == "--agents"),
            "sem elenco, sem opção"
        );
    }

    #[test]
    fn text_delta_only_from_main_agent() {
        let p = ClaudeProvider::new();
        let main = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Olá"}},"parent_tool_use_id":null,"session_id":"s"}"#;
        assert!(matches!(&p.parse_line(main)[..], [AgentEvent::TextDelta(t)] if t == "Olá"));
        let sub = main.replace(
            "\"parent_tool_use_id\":null",
            "\"parent_tool_use_id\":\"toolu_1\"",
        );
        assert!(p.parse_line(&sub).is_empty());
        let thinking = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hm"}},"parent_tool_use_id":null}"#;
        assert_eq!(
            p.parse_line(thinking),
            vec![AgentEvent::ThinkingDelta("hm".into())]
        );
        let start = r#"{"type":"stream_event","event":{"type":"message_start","message":{}},"parent_tool_use_id":null}"#;
        assert!(p.parse_line(start).is_empty());
    }

    /// Resposta real do `mcp_status` (2.1.335, encurtada): agrupa por estado.
    #[test]
    fn resumo_do_status_mcp() {
        let r = serde_json::json!({"mcpServers":[
            {"name":"claude.ai Claude Data","status":"connected","transport":"claudeai-proxy"},
            {"name":"claude.ai Tactiq","status":"needs-auth","neverConnected":true},
            {"name":"claude.ai Claude Docs","status":"connected"},
            {"name":"local","status":"failed"}]});
        assert_eq!(
            mcp_status_summary(&r),
            "Servidores MCP desta conversa: 2 conectados, 1 pedem login, 1 falharam.\nConectados: claude.ai Claude Data, claude.ai Claude Docs.\nPedem login: claude.ai Tactiq.\nFalharam: local."
        );
        let vazio = serde_json::json!({"mcpServers":[],"connectorsPending":true});
        assert!(mcp_status_summary(&vazio)
            .starts_with("Nenhum servidor MCP nesta conversa. Os conectores"));
    }

    /// Hook de ferramenta vai para quem chamou a ferramenta. Ordem real (CLI
    /// 2.1.335): no agente principal o `tool_use` vem antes do hook; no
    /// subagente em primeiro plano o `PreToolUse` vem antes da linha dele.
    /// SessionStart e afins continuam no turno.
    #[test]
    fn hook_de_ferramenta_segue_o_dono_do_tool_use() {
        let mut p = StreamParser::new();
        let main = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"echo um"}}]},"parent_tool_use_id":null,"session_id":"s1"}"#;
        let agent = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_S","name":"Agent","input":{"description":"d","subagent_type":"general-purpose","prompt":"p"}}]},"parent_tool_use_id":null,"session_id":"s1"}"#;
        let sub = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"pwd"}}]},"parent_tool_use_id":"toolu_S","session_id":"s1"}"#;
        let started = |id: &str| {
            format!(
                r#"{{"type":"system","subtype":"hook_started","hook_id":"{id}","hook_name":"PreToolUse:Bash","hook_event":"PreToolUse","session_id":"s1"}}"#
            )
        };
        let done = |id: &str| {
            format!(
                r#"{{"type":"system","subtype":"hook_response","hook_id":"{id}","hook_name":"PreToolUse:Bash","hook_event":"PreToolUse","output":"","stdout":"","stderr":"","exit_code":0,"outcome":"success","session_id":"s1"}}"#
            )
        };
        let is_scoped = |evs: &[AgentEvent], who: &str| matches!(evs, [AgentEvent::Scoped { subagent, event }] if subagent == who && matches!(**event, AgentEvent::Hook { .. }));
        let is_main = |evs: &[AgentEvent]| matches!(evs, [AgentEvent::Hook { .. }]);
        p.parse(main);
        assert!(is_main(&p.parse(&started("h1"))));
        assert!(is_main(&p.parse(&done("h1"))));
        p.parse(agent);
        // O hook do subagente chega antes do tool_use dele.
        assert!(is_scoped(&p.parse(&started("h2")), "toolu_S"));
        p.parse(sub);
        assert!(is_scoped(&p.parse(&done("h2")), "toolu_S"));
        let session = r#"{"type":"system","subtype":"hook_started","hook_id":"h3","hook_name":"SessionStart:resume","hook_event":"SessionStart","session_id":"s1"}"#;
        assert!(is_main(&p.parse(session)));
    }

    /// Recusa feita pelo usuário no cartão de permissão (linhas da CLI 2.1.335
    /// com `--permission-prompt-tool stdio`): o `result` a lista em
    /// `permission_denials`, mas ela não vira `Denied`. A negação por regra, no
    /// mesmo turno, continua virando.
    #[test]
    fn user_reject_is_not_a_denial() {
        let mut p = StreamParser::new();
        let tool = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"Negado pelo usuário no Argus.","is_error":true,"tool_use_id":"toolu_U"}]},"parent_tool_use_id":null,"session_id":"s1","tool_use_result":"Error: Negado pelo usuário no Argus.","tool_result_meta":[{"id":"toolu_U","non_execution_kind":"permission-rule","permission_decision":{"decision":"reject","source":"user_reject"}}]}"#;
        let res = r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s1","result":"NEGADO","total_cost_usd":0.1,"modelUsage":{},"permission_denials":[{"tool_name":"Write","tool_use_id":"toolu_U","tool_input":{"file_path":"/tmp/x"}},{"tool_name":"Bash","tool_use_id":"toolu_R","tool_input":{"command":"git push"}}]}"#;
        p.parse(tool);
        let denied: Vec<AgentEvent> = p
            .parse(res)
            .into_iter()
            .filter(|e| matches!(e, AgentEvent::Denied { .. }))
            .collect();
        assert_eq!(
            denied,
            vec![AgentEvent::Denied {
                tool: "Bash".into(),
                command: "git push".into(),
                reason: None
            }]
        );
    }

    /// Linhas reais (claude 2.1.335, encurtadas): o `system/permission_denied`
    /// chega antes do `result` e o motivo dele vai para o `Denied`.
    #[test]
    fn denied_carries_reason_from_permission_denied() {
        let mut p = StreamParser::new();
        let cls = r#"{"type":"system","subtype":"permission_denied","tool_name":"Bash","tool_use_id":"toolu_A","decision_reason_type":"classifier","decision_reason":"[Destructive or Unwanted Actions]","message":"Permission for this action was denied by the Claude Code auto mode classifier. Reason: [Destructive or Unwanted Actions]. If you have other tasks...","session_id":"s1"}"#;
        let rule = r#"{"type":"system","subtype":"permission_denied","tool_name":"Bash","tool_use_id":"toolu_B","decision_reason_type":"rule","decision_reason":"x","session_id":"s1"}"#;
        let other = r#"{"type":"system","subtype":"permission_denied","tool_name":"Bash","tool_use_id":"toolu_C","decision_reason_type":"other","decision_reason":"A variable in this command can't be checked before it runs","session_id":"s1"}"#;
        assert!(p.parse(cls).is_empty());
        assert!(p.parse(rule).is_empty());
        assert!(p.parse(other).is_empty());
        let res = r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s1","result":"ok","total_cost_usd":0.1,"modelUsage":{},"permission_denials":[{"tool_name":"Bash","tool_use_id":"toolu_A","tool_input":{"command":"rm -rf x"}},{"tool_name":"Bash","tool_use_id":"toolu_B","tool_input":{"command":"git push"}},{"tool_name":"Bash","tool_use_id":"toolu_C","tool_input":{"command":"echo $X"}}]}"#;
        let denied: Vec<AgentEvent> = p
            .parse(res)
            .into_iter()
            .filter(|e| matches!(e, AgentEvent::Denied { .. }))
            .collect();
        assert_eq!(
            denied,
            vec![
                AgentEvent::Denied {
                    tool: "Bash".into(),
                    command: "rm -rf x".into(),
                    reason: Some(
                        "Negado pelo classificador do modo Auto: [Destructive or Unwanted Actions]"
                            .into()
                    ),
                },
                AgentEvent::Denied {
                    tool: "Bash".into(),
                    command: "git push".into(),
                    reason: None
                },
                AgentEvent::Denied {
                    tool: "Bash".into(),
                    command: "echo $X".into(),
                    reason: Some(
                        "A variable in this command can't be checked before it runs".into()
                    ),
                },
            ]
        );
    }

    /// Linha real (claude 2.1.220, encurtada): `git push` negado com o padrão.
    #[test]
    fn denied_tools_become_events() {
        let line = r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s9","result":"feito","total_cost_usd":0.1,"modelUsage":{},"permission_denials":[{"tool_name":"PowerShell","tool_use_id":"toolu_01","tool_input":{"command":"git push .","description":"Execute git push ."}},{"tool_name":"PowerShell","tool_use_id":"toolu_02","tool_input":{"command":"git push .","description":"de novo"}},{"tool_name":"Read","tool_use_id":"toolu_03","tool_input":{"file_path":"C:\\fora.txt"}}]}"#;
        let evs = parse_stream_json(line);
        let denied: Vec<&AgentEvent> = evs
            .iter()
            .filter(|e| matches!(e, AgentEvent::Denied { .. }))
            .collect();
        assert_eq!(
            denied.len(),
            2,
            "o mesmo comando negado duas vezes aparece uma vez: {evs:?}"
        );
        assert_eq!(
            denied[0],
            &AgentEvent::Denied {
                tool: "PowerShell".into(),
                command: "git push .".into(),
                reason: None
            }
        );
        assert_eq!(
            denied[1],
            &AgentEvent::Denied {
                tool: "Read".into(),
                command: String::new(),
                reason: None
            }
        );
        assert!(matches!(
            evs.last(),
            Some(AgentEvent::Result { ok: true, .. })
        ));
    }

    #[test]
    fn models_come_from_the_initialize_response() {
        // Forma real da resposta (claude 2.1.220), encurtada.
        let v = serde_json::json!({"type":"control_response","response":{"subtype":"success","request_id":"r1","response":{
        "account": {"qualquer": "coisa"},
        "models":[
            {"value":"default","displayName":"Default (recommended)","description":"d"},
            {"value":"opus[1m]","displayName":"Opus (1M context)","description":"Opus 5 with 1M context · Best for everyday, complex tasks"},
            {"value":"haiku","displayName":"Haiku","description":""},
            {"value":"com espaço","displayName":"x","description":""}
        ]}}});
        let m = models_from_initialize(&v).unwrap();
        assert_eq!(m.len(), 4, "sem nome inválido: {m:?}");
        assert!(
            m[0].default && m[0].hint == "d — usado quando nenhum é escolhido",
            "{:?}",
            m[0]
        );
        assert_eq!(
            (
                m[1].value.as_str(),
                m[1].label.as_str(),
                m[1].badge.as_str()
            ),
            ("opus", "Opus 5", "")
        );
        assert_eq!(m[1].hint, "Janela padrão; custo menor que 1M.");
        assert_eq!(
            (
                m[2].value.as_str(),
                m[2].label.as_str(),
                m[2].badge.as_str()
            ),
            ("opus[1m]", "Opus 5", "1M")
        );
        assert!(
            m[2].hint.contains("Best for everyday, complex tasks")
                && m[2].hint.contains("custo maior")
        );
        assert_eq!(
            (m[3].value.as_str(), m[3].label.as_str(), m[3].hint.as_str()),
            ("haiku", "Haiku", "")
        );
        assert_eq!(
            models_from_initialize(&serde_json::json!({"type":"system","subtype":"init"})),
            None
        );
    }

    /// Link do instalador nativo sem a versão que ele aponta: a mensagem tem
    /// que dizer que o binário sumiu, não que o PATH está errado.
    #[cfg(unix)]
    #[test]
    fn link_quebrado_tem_mensagem_propria() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("claude");
        let alvo = dir.path().join("versoes").join("2.1.334");
        std::os::unix::fs::symlink(&alvo, &link).unwrap();
        let path = std::ffi::OsString::from(dir.path());

        let msg = claude_indisponivel(Some(&path));
        assert!(msg.contains("quebrado"), "{msg}");
        assert!(msg.contains("2.1.334"), "{msg}");
        assert!(msg.contains("Reinstale"), "{msg}");

        // Com o destino no lugar, não é mais link quebrado: cai na mensagem
        // de CLI ausente (que é o que `which_bin` diria).
        std::fs::create_dir_all(dir.path().join("versoes")).unwrap();
        std::fs::write(&alvo, b"ok").unwrap();
        assert_eq!(
            claude_indisponivel(Some(&path)),
            "A CLI claude não está instalada (não foi achada no PATH)."
        );
        assert_eq!(
            claude_indisponivel(None),
            "A CLI claude não está instalada (não foi achada no PATH)."
        );
    }

    /// Consulta real à CLI instalada (só o pedido `initialize`: nenhum modelo é
    /// chamado). `cargo test -p argus-core -- --ignored probe_models_live`.
    #[test]
    #[ignore]
    fn probe_models_live() {
        let t = std::time::Instant::now();
        let r = probe_models();
        eprintln!("{:?} em {:?}", r, t.elapsed());
        assert!(!r.unwrap().is_empty());
    }

    /// Forma atual do initialize: versões em `resolvedModel` e descrição sem
    /// separador de nome. Só os campos necessários ao seletor foram guardados.
    const REAL_INIT: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"argus-modelos","response":{"models":[{"value":"default","resolvedModel":"claude-opus-5-6","displayName":"Default (recommended)","description":"For complex work and everyday tasks"},{"value":"opus[1m]","resolvedModel":"claude-opus-5-6","displayName":"Opus","description":"For complex work and everyday tasks"},{"value":"claude-fable-5-2","resolvedModel":"claude-fable-5-2","displayName":"Fable","description":"Most capable for difficult tasks"},{"value":"sonnet","resolvedModel":"claude-sonnet-5-5","displayName":"Sonnet","description":"Efficient for routine tasks"},{"value":"haiku","resolvedModel":"claude-haiku-5-5-20251101","displayName":"Haiku","description":"Fast for simpler tasks"}]}}}"#;

    #[test]
    fn real_initialize_response_is_parsed() {
        let v: Value = serde_json::from_str(REAL_INIT).unwrap();
        let m = models_from_initialize(&v).unwrap();
        let vals: Vec<&str> = m.iter().map(|m| m.value.as_str()).collect();
        assert_eq!(
            vals,
            [
                "default",
                "opus",
                "opus[1m]",
                "claude-fable-5-2",
                "sonnet",
                "haiku"
            ]
        );
        assert!(m[0].default);
        assert_eq!(m[0].label, "Padrão (recomendado)");
        assert_eq!(m[0].hint, "Opus 5.6 — usado quando nenhum é escolhido");
        assert_eq!((m[1].label.as_str(), m[1].badge.as_str()), ("Opus 5.6", ""));
        assert_eq!(m[1].hint, "Janela padrão; custo menor que 1M.");
        assert_eq!(
            (m[2].label.as_str(), m[2].badge.as_str()),
            ("Opus 5.6", "1M")
        );
        assert_eq!(
            (m[3].label.as_str(), m[3].badge.as_str()),
            ("Fable 5.2", "")
        );
        assert_eq!(
            (m[4].label.as_str(), m[4].badge.as_str()),
            ("Sonnet 5.5", "")
        );
        assert_eq!(m[5].label, "Haiku 5.5");
        assert!(m.iter().skip(1).all(|m| !m.default));
    }

    #[test]
    fn initialize_errors_are_reported() {
        let err = serde_json::json!({"type":"control_response","response":{"subtype":"error","request_id":"x","error":"Already initialized"}});
        assert_eq!(
            init_reply(&err),
            Some(InitReply::Error("Already initialized".into()))
        );
        assert_eq!(models_from_initialize(&err), None);
        // Sucesso sem `models` (formato mudou): erro explícito, nunca lista vazia calada.
        let other = serde_json::json!({"type":"control_response","response":{"subtype":"success","request_id":"x","response":{"commands":[]}}});
        assert!(matches!(init_reply(&other), Some(InitReply::Error(_))));
        assert_eq!(
            init_reply(&serde_json::json!({"type":"system","subtype":"hook_started"})),
            None
        );
    }

    #[test]
    fn auth_status() {
        assert_eq!(
            parse_auth_status("{\"loggedIn\": true, \"authMethod\":\"x\"}\n"),
            Some(true)
        );
        assert_eq!(parse_auth_status("{\n \"loggedIn\": false\n}"), Some(false));
        assert_eq!(parse_auth_status("lixo"), None);
    }

    const FIXTURE: &str = include_str!("../../tests/fixtures/claude_subagent.jsonl");
    const SUB: &str = "toolu_01CsNFNQqgKLL88nwZezfZRE";

    /// Contexto na saída real: só as mensagens do agente principal contam (a do
    /// subagente, 27245 de cache gravado, não); a repetição da mesma mensagem
    /// não gera evento novo; o `result` traz a janela (`contextWindow`).
    #[test]
    fn context_from_real_stream() {
        let p = ClaudeProvider::new();
        let ctx: Vec<ContextUsage> = FIXTURE
            .lines()
            .flat_map(|l| p.parse_line(l))
            .filter_map(|e| match e {
                AgentEvent::Context(c) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(ctx.len(), 3, "{ctx:#?}");
        assert_eq!((ctx[0].total(), ctx[0].window), (39408, None));
        assert_eq!(
            (
                ctx[1].input_tokens,
                ctx[1].cache_write,
                ctx[1].output_tokens
            ),
            (2, 40536, 31)
        );
        assert_eq!(
            (ctx[2].total(), ctx[2].window, ctx[2].model.as_deref()),
            (40538, Some(1_000_000), Some("claude-fable-5"))
        );
        // A janela aprendida vale para os próximos pedidos do mesmo modelo.
        let next = r#"{"type":"assistant","message":{"id":"msg_X","model":"claude-fable-5","content":[],"usage":{"input_tokens":1,"cache_read_input_tokens":40538,"cache_creation_input_tokens":10,"output_tokens":3}},"parent_tool_use_id":null,"session_id":"s2"}"#;
        assert!(
            matches!(p.parse_line(next).as_slice(), [AgentEvent::Context(c)] if c.window == Some(1_000_000) && c.total() == 40549)
        );
    }

    /// Troca de modelo: o contexto passa a ser o do pedido novo, com a janela do
    /// modelo novo; a soma do turno nunca entra.
    #[test]
    fn context_follows_last_call_and_model_switch() {
        let mut p = StreamParser::new();
        let ctx = |evs: Vec<AgentEvent>| {
            evs.into_iter().find_map(|e| match e {
                AgentEvent::Context(c) => Some(c),
                _ => None,
            })
        };
        let a = ctx(p.parse(A1_TEXT)).unwrap();
        assert_eq!((a.total(), a.output_tokens), (17003, 8));
        // Mesma mensagem, mais saída: atualiza só a saída.
        let a = ctx(p.parse(A1_TOOL)).unwrap();
        assert_eq!((a.total(), a.output_tokens), (17003, 61));
        assert!(
            ctx(p.parse(A1_TOOL)).is_none(),
            "repetição idêntica não emite"
        );
        // Subagente não conta.
        assert!(ctx(p.parse(A_SUB)).is_none());
        let b = ctx(p.parse(A2)).unwrap();
        assert_eq!(b.total(), 17301);
        let sw = r#"{"type":"assistant","message":{"id":"msg_01C","model":"claude-opus-4-5[1m]","content":[],"usage":{"input_tokens":5,"cache_creation_input_tokens":0,"cache_read_input_tokens":300000,"output_tokens":2}},"parent_tool_use_id":null,"session_id":"s1"}"#;
        let c = ctx(p.parse(sw)).unwrap();
        assert_eq!(
            (c.total(), c.model.as_deref()),
            (300005, Some("claude-opus-4-5[1m]"))
        );
        let mut c2 = c.clone();
        crate::agents::context::resolve_window(&mut c2, None);
        assert_eq!(c2.window, Some(1_000_000));
    }

    /// Subagente solto em segundo plano: o `tool_result` chega antes do fim e a
    /// CLI o repete. Sai um `SubagentDetached` só (não um por repetição), o
    /// subagente não é dado por terminado, e quem fecha é o `task_notification`.
    ///
    /// Sem o `SubagentDetached` a tela não distinguia este caso de um subagente
    /// morto no meio: os dois ficavam sem fim, e o fim do turno rotulava ambos
    /// de "interrompido" — o que levava a relançar trabalho ainda em andamento.
    /// Linhas reais da 2.1.220: a lista vem cheia enquanto o shell em segundo
    /// plano roda e vazia quando ele acaba. É o sinal que diz se matar a CLI
    /// agora joga trabalho fora.
    #[test]
    fn lista_de_trabalho_em_segundo_plano() {
        let p = ClaudeProvider::new();
        let cheia = r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"bs2q823af","task_type":"local_bash","description":"cargo test workspace"}],"session_id":"s"}"#;
        let vazia =
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[],"session_id":"s"}"#;
        assert_eq!(
            p.parse_line(cheia),
            vec![AgentEvent::BackgroundTasks { live: 1 }]
        );
        assert_eq!(
            p.parse_line(vazia),
            vec![AgentEvent::BackgroundTasks { live: 0 }]
        );
        // Sem a lista não há o que afirmar: melhor nenhum evento que um zero falso.
        let sem = r#"{"type":"system","subtype":"background_tasks_changed","session_id":"s"}"#;
        assert_eq!(p.parse_line(sem), vec![]);
    }

    #[test]
    fn subagente_em_segundo_plano_nao_e_interrupcao() {
        let p = ClaudeProvider::new();
        let start = format!(
            r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"{SUB}","name":"Agent","input":{{"description":"d","subagent_type":"t","prompt":"p"}}}}]}}}}"#
        );
        let detach = format!(
            r#"{{"type":"user","tool_use_result":{{"status":"async_started"}},"message":{{"content":[{{"type":"tool_result","tool_use_id":"{SUB}"}}]}}}}"#
        );
        let mut evs: Vec<AgentEvent> = p.parse_line(&start);
        evs.extend(p.parse_line(&detach));
        // A repetição não gera um segundo evento.
        evs.extend(p.parse_line(&detach));
        assert_eq!(
            evs.iter().map(|e| e.kind()).collect::<Vec<_>>(),
            ["ToolUse", "SubagentStart", "SubagentDetached"],
            "{evs:#?}"
        );

        let subs = subagents_of(&evs);
        assert_eq!(subs.len(), 1);
        assert!(subs[0].background && !subs[0].done, "{:?}", subs[0]);

        // O fim só vem pelo aviso, e aí deixa de ser "segundo plano".
        let fim = format!(
            r#"{{"type":"system","subtype":"task_notification","tool_use_id":"{SUB}","status":"completed","summary":"pronto"}}"#
        );
        evs.extend(p.parse_line(&fim));
        let subs = subagents_of(&evs);
        assert!(subs[0].done && !subs[0].background && subs[0].ok == Some(true));
        assert_eq!(subs[0].result.as_deref(), Some("pronto"));
        assert!(p.parser.lock().unwrap().open.is_empty());
    }

    /// Saída real (claude 2.1.220) de um turno que delega a listagem de arquivos a um subagente.
    #[test]
    fn real_subagent_stream() {
        let p = ClaudeProvider::new();
        let raw: Vec<AgentEvent> = FIXTURE.lines().flat_map(|l| p.parse_line(l)).collect();
        // O andamento do subagente chega com a atividade de agora.
        assert!(raw.iter().any(|e| matches!(e, AgentEvent::SubagentProgress { id, activity, .. } if id == SUB && activity == "Finding **/*")));
        let all: Vec<AgentEvent> = raw
            .into_iter()
            // Hooks da fixture (SessionStart) têm teste próprio.
            .filter(|e| {
                !matches!(
                    e,
                    AgentEvent::Context(_)
                        | AgentEvent::RateLimit { .. }
                        | AgentEvent::SubagentProgress { .. }
                        | AgentEvent::Hook { .. }
                )
            })
            .collect();
        // A saída do Glob de dentro do subagente vem marcada com o id dele.
        assert!(all.iter().any(|e| matches!(e, AgentEvent::Scoped { subagent, event } if subagent == SUB && matches!(&**event, AgentEvent::ToolResult { ok: true, .. }))));
        let evs: Vec<AgentEvent> = all
            .into_iter()
            .filter(|e| e.kind() != "ToolResult")
            .collect();
        let kinds: Vec<&str> = evs.iter().map(|e| e.kind()).collect();
        assert_eq!(
            kinds,
            [
                "Session",
                "ToolUse",
                "SubagentStart",
                "ToolUse",
                "SubagentStats",
                "SubagentEnd",
                "Text",
                "Usage",
                "Result"
            ],
            "{evs:#?}"
        );
        // O tool_use que cria o subagente continua aparecendo no chat principal.
        assert!(matches!(&evs[1], AgentEvent::ToolUse { name, .. } if name == "Agent"));
        match &evs[2] {
            AgentEvent::SubagentStart {
                id,
                parent,
                description,
                subagent_type,
                prompt,
            } => {
                assert_eq!(id, SUB);
                assert_eq!(parent, &None);
                assert_eq!(description, "Listar arquivos da pasta");
                assert_eq!(subagent_type, "general-purpose");
                assert!(prompt.starts_with("Liste os arquivos da pasta"), "{prompt}");
            }
            o => panic!("{o:?}"),
        }
        // A ferramenta usada dentro do subagente vem marcada com o id dele.
        match &evs[3] {
            AgentEvent::Scoped { subagent, event } => {
                assert_eq!(subagent, SUB);
                assert!(
                    matches!(&**event, AgentEvent::ToolUse { name, input } if name == "Glob" && input["pattern"] == "**/*")
                );
            }
            o => panic!("{o:?}"),
        }
        // Duração e tokens que a CLI informa no fim do subagente.
        assert_eq!(
            evs[4],
            AgentEvent::SubagentStats {
                id: SUB.into(),
                model: Some("claude-fable-5".into()),
                duration_ms: Some(14989),
                tokens: Some(29039),
                tool_uses: Some(1)
            }
        );
        assert_eq!(
            evs[5],
            AgentEvent::SubagentEnd {
                id: SUB.into(),
                ok: true,
                result: "- alfa.txt\n- beta.md".into()
            }
        );
        // O texto final é do agente principal (sem invólucro).
        assert_eq!(
            evs[6],
            AgentEvent::Text("A pasta contém dois arquivos: `alfa.txt` e `beta.md`.".into())
        );
        assert!(matches!(&evs[8], AgentEvent::Result { ok: true, .. }));
        let subs = subagents_of(&evs);
        assert_eq!(subs.len(), 1);
        assert!(subs[0].done && subs[0].ok == Some(true));
        assert!(p.parser.lock().unwrap().open.is_empty());
    }

    // Linhas sintéticas no mesmo formato da fixture real (subagente que cria outro).
    const N_A: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"tA","name":"Task","input":{"description":"fora","prompt":"p1","subagent_type":"Explore"}}]},"parent_tool_use_id":null}"#;
    const N_TEXT: &str = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"vou delegar"},{"type":"tool_use","id":"tB","name":"Agent","input":{"description":"dentro","prompt":"p2","subagent_type":"general-purpose"}}]},"parent_tool_use_id":"tA"}"#;
    const N_INNER: &str = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"neto"}]},"parent_tool_use_id":"tB"}"#;
    const N_PROMPT: &str = r#"{"type":"user","message":{"content":[{"type":"text","text":"p2"}]},"parent_tool_use_id":"tB"}"#;
    const N_B_END: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tB","is_error":true,"content":"falhou"}]},"parent_tool_use_id":"tA"}"#;
    const N_A_END: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tA","content":[{"type":"text","text":"ok"},{"type":"text","text":"agentId: x"}]}]},"parent_tool_use_id":null,"tool_use_result":{"status":"completed","content":[{"type":"text","text":"ok"}]}}"#;

    /// Hand-back: o `tool_result` traz só o ponteiro e o relatório vem em
    /// `tool_use_result.handbackReport.text`.
    ///
    /// A linha do fixture reproduz o formato do transcript (entrypoint
    /// `sdk-cli`, claude 2.1.332 — o mesmo modo que o Argus usa),
    /// com dados fictícios e o relatório encurtado.
    #[test]
    fn handback_entrega_o_relatorio_e_nao_o_ponteiro() {
        let linha = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("fixtures")
                .join("claude_handback.jsonl"),
        )
        .unwrap();
        let mut p = StreamParser::new();
        // O subagente precisa estar aberto para o fim dele ser reconhecido.
        p.open
            .insert("toolu_01FenaBRkjt6LR7VHrNkRLSS".into(), false);
        let evs = p.parse(linha.trim());
        let fim = evs
            .iter()
            .find_map(|e| match e {
                AgentEvent::SubagentEnd { id, ok, result } => Some((id, ok, result)),
                _ => None,
            })
            .expect("o fim do subagente tem de sair");
        assert_eq!(fim.0, "toolu_01FenaBRkjt6LR7VHrNkRLSS");
        assert!(*fim.1, "status completed");
        assert!(
            fim.2.starts_with("Cenario de validacao"),
            "o relatório, não o ponteiro: {:?}",
            &fim.2[..60.min(fim.2.len())]
        );
        assert!(
            !fim.2.contains("it is not repeated here"),
            "o ponteiro não pode sobrar no lugar do trabalho do subagente"
        );
        // Os números do subagente continuam saindo.
        assert!(evs
            .iter()
            .any(|e| matches!(e, AgentEvent::SubagentStats { tokens: Some(t), .. } if *t > 0)));
    }

    /// Sem hand-back nada muda: o resultado continua vindo do `content`. É o
    /// caminho da CLI 2.1.220, que ainda embute o relatório.
    #[test]
    fn sem_handback_o_resultado_vem_do_content_como_antes() {
        assert_eq!(
            handback_report(&serde_json::json!({ "status": "completed" })),
            ""
        );
        assert_eq!(
            handback_report(&serde_json::json!({ "handbackReport": { "text": "oi" } })),
            "oi"
        );
        // Formas toleradas: texto solto e lista de blocos.
        assert_eq!(
            handback_report(&serde_json::json!({ "handbackReport": "solto" })),
            "solto"
        );
        assert_eq!(
            handback_report(
                &serde_json::json!({ "handbackReport": [{ "type": "text", "text": "em bloco" }] })
            ),
            "em bloco"
        );
        // Snake_case, caso a CLI mude de convenção.
        assert_eq!(
            handback_report(&serde_json::json!({ "handback_report": { "text": "x" } })),
            "x"
        );
    }

    #[test]
    fn nested_subagents() {
        let mut p = StreamParser::new();
        let evs: Vec<AgentEvent> = [N_A, N_TEXT, N_INNER, N_PROMPT, N_B_END, N_A_END]
            .iter()
            .flat_map(|l| p.parse(l))
            .collect();
        let tool = |name: &str, d: &str, pr: &str, t: &str| AgentEvent::ToolUse {
            name: name.into(),
            input: serde_json::json!({"description": d, "prompt": pr, "subagent_type": t}),
        };
        let start = |id: &str, parent: Option<&str>, d: &str, pr: &str, t: &str| {
            AgentEvent::SubagentStart {
                id: id.into(),
                parent: parent.map(str::to_string),
                description: d.into(),
                subagent_type: t.into(),
                prompt: pr.into(),
            }
        };
        assert_eq!(
            evs,
            vec![
                tool("Task", "fora", "p1", "Explore"),
                start("tA", None, "fora", "p1", "Explore"),
                AgentEvent::Text("vou delegar".into()).scoped(Some("tA")),
                tool("Agent", "dentro", "p2", "general-purpose").scoped(Some("tA")),
                start("tB", Some("tA"), "dentro", "p2", "general-purpose"),
                AgentEvent::Text("neto".into()).scoped(Some("tB")),
                AgentEvent::SubagentEnd {
                    id: "tB".into(),
                    ok: false,
                    result: "falhou".into()
                },
                AgentEvent::SubagentEnd {
                    id: "tA".into(),
                    ok: true,
                    result: "ok".into()
                },
            ]
        );
        let subs = subagents_of(&evs);
        assert_eq!(subs[1].parent.as_deref(), Some("tA"));
        assert_eq!(subs[1].ok, Some(false));
        // tool_result de subagente já encerrado (ou de ferramenta comum) não gera evento.
        assert!(p.parse(N_A_END).is_empty());
    }

    #[test]
    fn background_subagent_ends_on_notification() {
        let mut p = StreamParser::new();
        p.parse(N_A);
        let launched = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tA","content":"em segundo plano"}]},"parent_tool_use_id":null,"tool_use_result":{"status":"async_launched","isAsync":true}}"#;
        // Não é o fim do subagente: é o aviso de que ele saiu do turno e segue
        // vivo. Sem este evento a tela o daria por interrompido.
        assert_eq!(
            p.parse(launched),
            vec![AgentEvent::SubagentDetached { id: "tA".into() }]
        );
        let done = r#"{"type":"system","subtype":"task_notification","tool_use_id":"tA","status":"completed","summary":"feito"}"#;
        assert_eq!(
            p.parse(done),
            vec![AgentEvent::SubagentEnd {
                id: "tA".into(),
                ok: true,
                result: "feito".into()
            }]
        );
        assert!(p.parse(done).is_empty());
        // Com `usage` no aviso, os números vêm antes do fim.
        p.parse(N_A);
        p.parse(launched);
        let with_usage = r#"{"type":"system","subtype":"task_notification","tool_use_id":"tA","status":"completed","summary":"ok","usage":{"total_tokens":120,"tool_uses":3,"duration_ms":4000}}"#;
        assert_eq!(
            p.parse(with_usage),
            vec![
                AgentEvent::SubagentStats {
                    id: "tA".into(),
                    model: None,
                    duration_ms: Some(4000),
                    tokens: Some(120),
                    tool_uses: Some(3)
                },
                AgentEvent::SubagentEnd {
                    id: "tA".into(),
                    ok: true,
                    result: "ok".into()
                },
            ]
        );
    }

    /// Subagente solto cujo resultado o agente principal leu sozinho: a CLI
    /// não manda `task_notification`, só `task_updated` e a lista nova. O fim
    /// sai na lista, com o último texto do subagente; o de outra sessão não.
    #[test]
    fn background_subagent_ends_without_notification() {
        let mut p = StreamParser::new();
        p.parse(N_A);
        let launched = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tA","content":"em segundo plano"}]},"parent_tool_use_id":null,"tool_use_result":{"status":"async_launched","isAsync":true}}"#;
        p.parse(launched);
        p.parse(r#"{"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"tA","task_type":"local_agent","session_id":"s1"}"#);
        p.parse(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Relatório final"}]},"parent_tool_use_id":"tA","session_id":"s1"}"#);
        assert!(p.parse(r#"{"type":"system","subtype":"task_updated","task_id":"a1","patch":{"status":"completed"},"session_id":"s1"}"#).is_empty());
        assert_eq!(
            p.parse(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[],"session_id":"outra"}"#),
            vec![AgentEvent::BackgroundTasks { live: 0 }]
        );
        assert_eq!(
            p.parse(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[],"session_id":"s1"}"#),
            vec![AgentEvent::SubagentEnd { id: "tA".into(), ok: true, result: "Relatório final".into() }, AgentEvent::BackgroundTasks { live: 0 }]
        );
        // Com o aviso no meio (o caso comum), quem fecha é ele, uma vez só.
        p.parse(N_A);
        p.parse(launched);
        p.parse(r#"{"type":"system","subtype":"task_started","task_id":"a2","tool_use_id":"tA","session_id":"s1"}"#);
        p.parse(r#"{"type":"system","subtype":"task_updated","task_id":"a2","patch":{"status":"completed"},"session_id":"s1"}"#);
        let done = r#"{"type":"system","subtype":"task_notification","tool_use_id":"tA","status":"completed","summary":"feito","session_id":"s1"}"#;
        assert_eq!(
            p.parse(done),
            vec![AgentEvent::SubagentEnd {
                id: "tA".into(),
                ok: true,
                result: "feito".into()
            }]
        );
        assert_eq!(
            p.parse(r#"{"type":"system","subtype":"background_tasks_changed","tasks":[],"session_id":"s1"}"#),
            vec![AgentEvent::BackgroundTasks { live: 0 }]
        );
    }

    // Mensagem `assistant` no formato do stream-json (claude 2.1.x): a mesma
    // mensagem sai numa linha por bloco, repetindo id e `usage`.
    const A1_TEXT: &str = r#"{"type":"assistant","message":{"id":"msg_01A","model":"claude-sonnet-4-5","content":[{"type":"text","text":"Vou ler"}],"usage":{"input_tokens":3,"cache_creation_input_tokens":2000,"cache_read_input_tokens":15000,"output_tokens":8}},"parent_tool_use_id":null,"session_id":"s1"}"#;
    const A1_TOOL: &str = r#"{"type":"assistant","message":{"id":"msg_01A","model":"claude-sonnet-4-5","content":[{"type":"tool_use","id":"toolu_1","name":"Read","input":{"file_path":"a.txt"}}],"usage":{"input_tokens":3,"cache_creation_input_tokens":2000,"cache_read_input_tokens":15000,"output_tokens":61}},"parent_tool_use_id":null,"session_id":"s1"}"#;
    const U1: &str = r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"toolu_1","type":"tool_result","content":"a"}]},"parent_tool_use_id":null,"session_id":"s1"}"#;
    const A2: &str = r#"{"type":"assistant","message":{"id":"msg_01B","model":"claude-sonnet-4-5","content":[{"type":"tool_use","id":"toolu_2","name":"Bash","input":{"command":"ls"}}],"usage":{"input_tokens":1,"cache_creation_input_tokens":300,"cache_read_input_tokens":17000,"output_tokens":40}},"parent_tool_use_id":null,"session_id":"s1"}"#;
    const A_SUB: &str = r#"{"type":"assistant","message":{"id":"msg_01S","model":"claude-haiku-4-5-20251001","content":[{"type":"text","text":"sub"}],"usage":{"input_tokens":5,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":7}},"parent_tool_use_id":"toolu_9","session_id":"s1"}"#;

    fn feed(t: &mut dyn TurnTracker, p: &mut StreamParser, lines: &[&str]) {
        for l in lines {
            let evs = p.parse(l);
            t.observe(l, &evs);
        }
    }

    #[test]
    fn cancelled_turn_keeps_partial_usage() {
        let prov = ClaudeProvider::new();
        let mut t = prov.turn_tracker();
        let mut p = StreamParser::new();
        feed(t.as_mut(), &mut p, &[INIT, A1_TEXT, A1_TOOL, U1, A2, A_SUB]);
        let evs = t.finish(TurnEnd::Cancelled);
        let sonnet = TokenUsage {
            input_tokens: 4,
            output_tokens: 101, // 61 (maior valor da msg_01A) + 40
            cache_read: 32000,
            cache_write: 2300,
            model: Some("claude-sonnet-4-5".into()),
            cost_usd: None,
        };
        let haiku = TokenUsage {
            input_tokens: 5,
            output_tokens: 7,
            model: Some("claude-haiku-4-5-20251001".into()),
            ..Default::default()
        };
        assert_eq!(
            evs,
            vec![AgentEvent::Usage(sonnet), AgentEvent::Usage(haiku)]
        );
        // Nada é devolvido duas vezes.
        assert!(t.finish(TurnEnd::Cancelled).is_empty());
    }

    #[test]
    fn cancelled_mid_stream_estimates_output() {
        let prov = ClaudeProvider::new();
        let mut t = prov.turn_tracker();
        let mut p = StreamParser::new();
        let start = r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"m1","model":"claude-haiku-4-5","usage":{"input_tokens":10,"output_tokens":4,"cache_read_input_tokens":0,"cache_creation_input_tokens":100}}}}"#;
        let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz"}}}"#;
        feed(t.as_mut(), &mut p, &[start, delta, delta]);
        let evs = t.finish(TurnEnd::Cancelled);
        assert!(
            matches!(&evs[..], [AgentEvent::Usage(u)] if u.output_tokens == 57 && u.cache_write == 100),
            "{evs:?}"
        );
    }

    #[test]
    fn result_covers_partial_usage() {
        let prov = ClaudeProvider::new();
        let mut p = StreamParser::new();
        // Turno completo: o `result` já informa tudo, nada sobra no fim.
        let mut t = prov.turn_tracker();
        feed(t.as_mut(), &mut p, &[INIT, A1_TEXT, A1_TOOL, U1, RESULT]);
        assert!(t.finish(TurnEnd::Exited { ok: true }).is_empty());
        // Depois do `result` a CLI acordou (comando em segundo plano) e foi cancelada
        // antes do segundo `result`: só o uso visto depois do primeiro entra.
        let mut t = prov.turn_tracker();
        feed(t.as_mut(), &mut p, &[A1_TEXT, RESULT, A2]);
        let evs = t.finish(TurnEnd::Cancelled);
        assert_eq!(evs.len(), 1);
        assert!(
            matches!(&evs[0], AgentEvent::Usage(u) if u.output_tokens == 40 && u.cache_read == 17000)
        );
    }

    #[test]
    fn empty_result_is_not_an_event() {
        // Processo retomado: `result` de zero turnos, sem texto e sem custo, antes
        // de o modelo ser chamado.
        let empty = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":4,"num_turns":0,"result":"","stop_reason":null,"session_id":"s2","total_cost_usd":0,"usage":{"input_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":0},"modelUsage":{},"permission_denials":[]}"#;
        let mut p = StreamParser::new();
        assert!(p.parse(empty).is_empty());
        // `result` repetido com o mesmo acumulado do processo, sem texto: também some.
        let r2 = RESULT.replace(r#""result":"oi \"aspas\" 100%""#, r#""result":"""#);
        assert_ne!(r2, RESULT);
        assert!(p
            .parse(RESULT)
            .iter()
            .any(|e| matches!(e, AgentEvent::Result { .. })));
        assert!(p.parse(&r2).is_empty());
        // Resposta ao `initialize` e linhas de sistema nunca viram resultado.
        let ctl = r#"{"type":"control_response","response":{"subtype":"success","request_id":"r1","response":{"models":[]}}}"#;
        let st = r#"{"type":"system","subtype":"status","status":null,"session_id":"s2"}"#;
        assert!(p.parse(ctl).is_empty());
        assert!(p.parse(st).is_empty());
        // Falha sem texto continua sendo resultado (o turno falhou).
        let err = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":0,"result":"","session_id":"s3","total_cost_usd":0,"modelUsage":{}}"#;
        assert!(matches!(
            p.parse(err).as_slice(),
            [AgentEvent::Result { ok: false, .. }]
        ));
        // Comando resolvido pela CLI (`/cost`): sem uso, mas com texto.
        let local = r#"{"type":"result","subtype":"success","is_error":false,"num_turns":0,"result":"Total cost: $0.00","session_id":"s4","total_cost_usd":0,"modelUsage":{}}"#;
        assert!(matches!(
            p.parse(local).as_slice(),
            [AgentEvent::Result { ok: true, .. }]
        ));
    }

    #[test]
    fn sessao_comando_aceita_so_acoes_e_ids_seguros() {
        assert_eq!(sessao_args("attach", "s-123_abc").unwrap(), ["attach", "s-123_abc"]);
        assert!(sessao_args("logs", "s1").unwrap().contains(&"--no-pager".to_string()));
        for acao in ["rm", "", "attach -x"] {
            assert!(sessao_args(acao, "s1").is_err());
        }
        for id in ["", "-x", "a b", "../x", "a;rm"] {
            assert!(sessao_args("stop", id).is_err(), "{id:?}");
        }
    }
}
