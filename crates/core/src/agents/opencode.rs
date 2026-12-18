//! Provedor OpenCode (CLI oficial `opencode`).
//!
//! Formato conferido com uma execução real de `opencode run --format json`
//! (prompt pela entrada padrão): um objeto por linha com `type` em
//! `step_start` | `text` | `tool_use` | `step_finish` | `error`, `sessionID`
//! no topo e os dados em `part`. `step_finish` traz `reason` ("tool-calls" nos
//! passos intermediários, "stop" no fim), `cost` e `tokens`.
//!
//! Permissões no modo "Auto" (`permissions::apply`): as regras do Argus são
//! gravadas na sessão do serviço compartilhado por `opencode_session`, com
//! `opencode api`. Não há mais `--standalone` nem `OPENCODE_CONFIG_CONTENT`, que
//! o serviço iniciado antes não recebia. A configuração do usuário não é
//! alterada e o Argus nunca lê o token da CLI.

use super::provider::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct OpencodeProvider {
    /// Modelo inicial das conversas novas (`provedor/modelo`). O modelo de cada
    /// turno vem da tarefa (`TurnOptions::model`).
    pub model: Option<String>,
}

impl OpencodeProvider {
    pub fn new() -> Self {
        Self { model: None }
    }
    pub fn with_model(model: impl Into<String>) -> Self {
        Self { model: Some(model.into()) }
    }
}

impl AgentProvider for OpencodeProvider {
    fn id(&self) -> &str {
        "opencode"
    }
    fn display_name(&self) -> &str {
        "OpenCode"
    }
    fn detect(&self) -> Option<PathBuf> {
        which_bin("opencode")
    }

    fn warmup(&self) {
        // `opencode models` faz a CLI descobrir/iniciar o background service.
        // Falhar aqui não impede o turno: o modelo cai no padrão da CLI.
        let _ = self.list_models();
    }

    fn login_status(&self) -> LoginStatus {
        let Some(bin) = self.detect() else { return LoginStatus::NotInstalled };
        match run_capture(&bin, &["auth", "list"]) {
            Some((true, out)) => parse_auth_list(&out),
            _ => LoginStatus::Unknown,
        }
    }

    fn login_command(&self) -> CommandSpec {
        CommandSpec::new("opencode").arg("auth").arg("login")
    }

    fn task_command(&self, prompt: &str, cwd: &Path, session: Option<&str>, opts: &TurnOptions) -> CommandSpec {
        // Sem argumento de mensagem, `opencode run` lê o prompt da entrada padrão.
        // A pasta da sessão é a do processo; a CLI confia na variável `PWD` quando ela
        // existe, por isso `build_command` a acerta junto com o diretório.
        // Sem `--standalone`: o turno usa o serviço compartilhado, e o orquestrador
        // grava as regras do Argus na sessão antes do spawn (`opencode_session`).
        // `--print-logs` continua trazendo os logs da CLI no stderr para o arquivo
        // de log do turno; os logs do servidor compartilhado ficam no próprio
        // serviço e não aparecem aqui.
        let mut c = CommandSpec::new("opencode")
            .arg("run")
            .arg("--format")
            .arg("json")
            .arg("--print-logs")
            .arg("--log-level")
            .arg("debug");
        if let Some(m) = opts.model.as_deref().filter(|m| valid_model_name(m)) {
            c = c.arg("-m").arg(m);
        }
        if let Some(s) = session {
            c = c.arg("--session").arg(s);
        }
        match opts.access {
            // Agente embutido `plan`: só lê e propõe.
            crate::permissions::AccessMode::Plan => c = c.arg("--agent").arg("plan"),
            // Bypass é gravado como regra `allow all` na sessão, no orquestrador.
            crate::permissions::AccessMode::Bypass | crate::permissions::AccessMode::Normal => {}
        }
        // O `opencode run` não tem opção de prompt de sistema (conferido no `--help`
        // da 2.3.0): o aviso de ambiente vai na frente do primeiro pedido da sessão.
        let text = match opts.system_note.as_deref().filter(|n| !n.is_empty() && session.is_none()) {
            Some(n) => format!("[Aviso do ambiente] {n}\n\n{prompt}"),
            None => prompt.to_string(),
        };
        c.cwd(cwd).stdin(text)
    }

    /// O modelo das linhas de uso é preenchido pelo orquestrador (o da tarefa).
    fn parse_line(&self, line: &str) -> Vec<AgentEvent> {
        parse_json_event(line, None)
    }

    fn default_model(&self) -> Option<String> {
        self.model.clone().filter(|m| valid_model_name(m))
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, String> {
        let bin = self.detect().ok_or_else(|| "A CLI opencode não está instalada.".to_string())?;
        match run_capture_stdout(&bin, &["models"]) {
            Some((true, out)) => Ok(parse_models(&out)),
            Some((false, _)) => Err("O comando opencode models falhou.".into()),
            None => Err("Não foi possível executar o opencode.".into()),
        }
    }

    fn turn_tracker(&self) -> Box<dyn TurnTracker> {
        Box::new(MissingResult::default())
    }

    /// `opencode run` é um turno só: o `step_finish` final (ou o erro) é o fim.
    /// Sem isso, uma CLI presa depois do resultado deixava a conversa
    /// "trabalhando" até o processo sair.
    fn turn_ends_on_result(&self) -> bool {
        true
    }
}

/// O opencode 2.0.22 não imprime o `step_finish` do último passo em
/// `run --format json`: nem o uso desse passo nem o fim do turno chegam. O uso
/// de cada passo concluído já é gravado no próprio `step_finish`; aqui, se o
/// processo sai sem nenhum evento de resultado, o resultado é sintetizado (sem
/// custo: o custo do passo que faltou não é conhecido). Nenhum número é
/// inventado: o uso do último passo só entra se alguma linha o trouxer.
#[derive(Debug, Default)]
pub struct MissingResult {
    saw_result: bool,
    /// Uso do passo em andamento encontrado fora de um `step_finish` (alguma
    /// versão que imprima a mensagem com `tokens`); descartado no `step_finish`.
    pending: Option<TokenUsage>,
}

/// `tokens` no formato do opencode (`input`, `output`, `reasoning`, `cache`).
fn usage_from_tokens(t: &Value, cost: Option<f64>) -> TokenUsage {
    TokenUsage {
        input_tokens: u(t.get("input")),
        // Tokens de raciocínio são cobrados como saída.
        output_tokens: u(t.get("output")) + u(t.get("reasoning")),
        cache_read: u(t.pointer("/cache/read")),
        cache_write: u(t.pointer("/cache/write")),
        model: None,
        cost_usd: cost,
    }
}

impl TurnTracker for MissingResult {
    fn observe(&mut self, line: &str, events: &[AgentEvent]) {
        if events.iter().any(|e| matches!(e.inner(), AgentEvent::Result { .. })) {
            self.saw_result = true;
        }
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return };
        match v.get("type").and_then(Value::as_str) {
            Some("step_finish") | Some("step_start") => self.pending = None,
            _ => {
                let part = v.get("part").unwrap_or(&v);
                let tokens = part.get("tokens").or_else(|| part.pointer("/info/tokens"));
                if let Some(t) = tokens {
                    let cost = part.get("cost").or_else(|| part.pointer("/info/cost")).and_then(Value::as_f64);
                    let u = usage_from_tokens(t, cost);
                    if !u.is_empty() {
                        self.pending = Some(u);
                    }
                }
            }
        }
    }

    fn finish(&mut self, end: TurnEnd) -> Vec<AgentEvent> {
        let mut evs: Vec<AgentEvent> = self.pending.take().map(AgentEvent::Usage).into_iter().collect();
        if let TurnEnd::Exited { ok } = end {
            if !self.saw_result {
                evs.push(AgentEvent::Result { ok, summary: if ok { "stop".into() } else { String::new() }, cost: None });
            }
        }
        evs
    }
}

/// Saída de `opencode models`: um `provedor/modelo` por linha.
pub fn parse_models(out: &str) -> Vec<ModelInfo> {
    let mut seen = std::collections::HashSet::new();
    strip_ansi(out)
        .lines()
        .map(str::trim)
        .filter(|l| l.contains('/') && valid_model_name(l))
        .filter(|l| seen.insert(l.to_string()))
        .map(|l| {
            let (prov, name) = l.split_once('/').unwrap_or(("", l));
            ModelInfo { group: prov.to_string(), ..ModelInfo::new(l, pretty_model_name(name), prov) }
        })
        .collect()
}

/// Interpreta `opencode auth list`: só conta as linhas de credenciais
/// ("<provedor>  <método>  stored"); nenhum segredo é lido.
pub fn parse_auth_list(out: &str) -> LoginStatus {
    let clean = strip_ansi(out);
    let n = clean
        .lines()
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            l.split_whitespace().any(|w| w == "stored") || l.contains("oauth") || l.contains("api key")
        })
        .count();
    if n > 0 {
        LoginStatus::LoggedIn
    } else {
        LoginStatus::LoggedOut
    }
}

fn u(v: Option<&Value>) -> u64 {
    v.and_then(Value::as_u64).unwrap_or(0)
}

/// Parse do `opencode run --format json` (um evento JSON por linha).
pub fn parse_json_event(line: &str, model: Option<&str>) -> Vec<AgentEvent> {
    let line = line.trim();
    if line.is_empty() {
        return vec![];
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return vec![AgentEvent::Raw(line.to_string())];
    };
    let part = v.get("part").unwrap_or(&v);
    match v.get("type").and_then(Value::as_str) {
        Some("step_start") => v
            .get("sessionID")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| vec![AgentEvent::Session(s.to_string())])
            .unwrap_or_default(),
        Some("text") => part
            .get("text")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(|t| vec![AgentEvent::Text(t.to_string())])
            .unwrap_or_default(),
        Some("tool_use") | Some("tool") => {
            let name = part.get("tool").or_else(|| part.get("name")).and_then(Value::as_str).unwrap_or("?").to_string();
            let input = part.pointer("/state/input").or_else(|| part.get("input")).cloned().unwrap_or(Value::Null);
            let mut evs = Vec::new();
            // Ferramenta "task" = subagente (sessão filha). O `run --format json` só
            // imprime a ferramenta já concluída e não repassa os eventos internos da
            // sessão filha, então início e fim saem juntos.
            let sub = (name == "task")
                .then(|| part.get("callID").or_else(|| part.get("id")).and_then(Value::as_str))
                .flatten()
                .map(str::to_string);
            let st = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            let start = sub.as_ref().map(|id| AgentEvent::SubagentStart {
                id: id.clone(),
                parent: None,
                description: st("description"),
                subagent_type: st("subagent_type"),
                prompt: st("prompt"),
            });
            evs.push(AgentEvent::ToolUse { name, input });
            evs.extend(start);
            let state = part.get("state");
            let status = state.and_then(|s| s.get("status")).and_then(Value::as_str).unwrap_or("completed");
            let terminou = status == "completed" || status == "error";
            let saida = || {
                state
                    .and_then(|s| s.get(if status == "error" { "error" } else { "output" }))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            match sub {
                Some(id) if terminou => evs.push(AgentEvent::SubagentEnd { id, ok: status == "completed", result: saida() }),
                Some(_) => {}
                // Ferramenta comum: o `state.output` era lido só para o subagente
                // e descartado para todo o resto. Resultado: no opencode a
                // conversa inteira ficava com chamadas sem saída nenhuma — 8.558
                // chamadas para 1.286 saídas no banco, contra 95% no claude.
                None if terminou => evs.push(AgentEvent::ToolResult {
                    ok: status == "completed",
                    output: truncate_chars(&saida(), TOOL_OUTPUT_MAX),
                }),
                None => {}
            }
            evs
        }
        Some("step_finish") => {
            let mut usage = usage_from_tokens(part.get("tokens").unwrap_or(&Value::Null), part.get("cost").and_then(Value::as_f64));
            usage.model = model.map(str::to_string);
            // Contexto: entrada do pedido deste passo (o opencode não imprime os
            // passos das sessões filhas, então é sempre o agente principal).
            let ctx = crate::agents::context::ContextUsage {
                input_tokens: usage.input_tokens,
                cache_read: usage.cache_read,
                cache_write: usage.cache_write,
                output_tokens: usage.output_tokens,
                model: usage.model.clone(),
                window: part.pointer("/tokens/contextWindow").or_else(|| part.get("contextWindow")).and_then(Value::as_u64),
            };
            let mut evs = vec![AgentEvent::Usage(usage)];
            if ctx.total() > 0 {
                evs.push(AgentEvent::Context(ctx));
            }
            let reason = part.get("reason").and_then(Value::as_str).unwrap_or_default();
            if reason != "tool-calls" {
                evs.push(AgentEvent::Result {
                    ok: part.get("error").is_none(),
                    summary: reason.to_string(),
                    cost: part.get("cost").and_then(Value::as_f64),
                });
            }
            evs
        }
        // Nova tentativa automática (rede, limite do servidor): sem isso a
        // conversa parecia travada, sem saída nova durante a espera.
        Some("retry") => {
            let n = v.get("attempt").and_then(Value::as_u64).unwrap_or(0);
            let espera = match (v.get("timestamp").and_then(Value::as_u64), v.get("nextRetryAt").and_then(Value::as_u64)) {
                (Some(agora), Some(quando)) if quando > agora => Some((quando - agora) / 1000),
                _ => None,
            };
            let motivo = v.pointer("/error/message").and_then(Value::as_str).unwrap_or_default();
            let mut texto = format!("O OpenCode vai tentar de novo (tentativa {n})");
            if let Some(s) = espera.filter(|s| *s > 0) {
                texto.push_str(&format!(" em {s} s"));
            }
            if !motivo.is_empty() {
                texto.push_str(&format!(": {}", truncate_chars(motivo, 200)));
            }
            vec![AgentEvent::Notice { level: "warn".into(), text: texto }]
        }
        // A CLI está esperando trabalho em segundo plano (subagente, shell)
        // antes de continuar o turno. A contagem alimenta o painel; o aviso
        // explica por que a conversa segue "trabalhando" sem saída nova.
        Some("background_wait") => {
            let jobs = v.get("jobs").and_then(Value::as_array);
            let n = jobs.map_or(0, Vec::len);
            if n == 0 {
                return vec![AgentEvent::BackgroundTasks { live: 0 }];
            }
            let titulos: Vec<&str> =
                jobs.map(|a| a.iter().filter_map(|j| j.get("title").and_then(Value::as_str)).collect()).unwrap_or_default();
            let texto = if titulos.is_empty() {
                format!("O OpenCode está aguardando {n} trabalho(s) em segundo plano")
            } else {
                format!("O OpenCode está aguardando {n} trabalho(s) em segundo plano: {}", titulos.join(", "))
            };
            vec![AgentEvent::BackgroundTasks { live: n }, AgentEvent::Notice { level: "info".into(), text: texto }]
        }
        Some("error") => {
            let e = v.get("error");
            if let Some(msg) = free_limit_message(&v) {
                return vec![AgentEvent::Result { ok: false, summary: msg, cost: None }];
            }
            let msg = e
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| e.map(|e| e.to_string()))
                .unwrap_or_default();
            vec![AgentEvent::Result { ok: false, summary: msg, cost: None }]
        }
        Some(_) => vec![],
        None => vec![AgentEvent::Raw(line.to_string())],
    }
}

/// Limite gratuito do servidor do OpenCode (`provider.free-limit`, 429), em
/// pt-BR e com o horário que o servidor sugere para tentar de novo.
///
/// O `retryAfterMs` não é uma janela de 5 horas: nos logs de 03 e 04/12/2026
/// ele variou de 6 a 12 horas e sempre apontava para ~00:42 UTC. E não é
/// promessa: um bloqueio às 09:08 com retorno sugerido para 21:43 já tinha
/// liberado às 10:00. Por isso a mensagem diz "sugere", não "libera".
fn free_limit_message(v: &Value) -> Option<String> {
    let e = v.get("error")?;
    let tipo = e.get("type").and_then(Value::as_str).unwrap_or("");
    let corpo = e.pointer("/response/body").and_then(Value::as_str).unwrap_or("");
    if tipo != "provider.free-limit" && !corpo.contains("FreeUsageLimitError") {
        return None;
    }
    let mut msg = String::from("Limite gratuito do OpenCode atingido (429): o servidor recusou o modelo gratuito.");
    if let Some(espera) = e.get("retryAfterMs").and_then(Value::as_u64) {
        let agora_ms = v.get("timestamp").and_then(Value::as_i64).filter(|t| *t > 0).unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
        let quando = chrono::DateTime::from_timestamp_millis(agora_ms + espera as i64).map(|d| d.with_timezone(&chrono::Local));
        let horas = espera as f64 / 3_600_000.0;
        if let Some(q) = quando {
            // Uma casa decimal com vírgula, como o resto da interface.
            let horas = format!("{horas:.1}").replace('.', ",");
            msg.push_str(&format!(
                " O servidor sugere tentar de novo por volta de {} (em {horas} h), mas costuma liberar antes.",
                q.format("%d/%m às %H:%M")
            ));
        }
    }
    msg.push_str(" Dá para tentar mais tarde ou trocar de modelo na conversa.");
    Some(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O 429 do limite gratuito vira aviso em pt-BR com o horário sugerido.
    #[test]
    fn limite_gratuito_em_portugues_com_horario() {
        let linha = r#"{"type":"error","timestamp":1796385907729,"sessionID":"ses_x","error":{"type":"provider.free-limit","message":"Free usage limit reached.","status":429,"response":{"body":"{\"type\":\"error\",\"error\":{\"type\":\"FreeUsageLimitError\"}}"},"retryAfterMs":45325000}}"#;
        let evs = parse_json_event(linha, None);
        let [AgentEvent::Result { ok: false, summary, .. }] = evs.as_slice() else { panic!("{evs:?}") };
        assert!(summary.starts_with("Limite gratuito do OpenCode atingido"), "{summary}");
        assert!(summary.contains("em 12,6 h"), "{summary}");
        assert!(summary.contains("por volta de"), "{summary}");
    }

    #[test]
    fn task_command_prints_logs_to_the_turn_file() {
        let c = OpencodeProvider::new().task_command("oi", Path::new("."), None, &TurnOptions::default());
        assert!(c.args.iter().any(|a| a == "--print-logs"), "{:?}", c.args);
        assert!(c.args.windows(2).any(|w| w[0] == "--log-level" && w[1] == "debug"), "{:?}", c.args);
    }

    // Linhas reais (encurtadas) de `opencode run --format json`.
    const START: &str = r#"{"type":"step_start","timestamp":1,"sessionID":"ses_e288325f7ffe","part":{"id":"prt_1","sessionID":"ses_e288325f7ffe","messageID":"msg_1","type":"step-start"}}"#;
    const TOOL: &str = r#"{"type":"tool_use","timestamp":2,"sessionID":"ses_e288325f7ffe","part":{"type":"tool","id":"call_3","tool":"patch","state":{"status":"completed","input":{"patchText":"*** Begin Patch"},"output":"Success."}}}"#;
    const STEP_TOOLS: &str = r#"{"type":"step_finish","timestamp":3,"sessionID":"ses_e288325f7ffe","part":{"type":"step-finish","reason":"tool-calls","cost":0,"tokens":{"input":11182,"output":36,"reasoning":114,"cache":{"read":0,"write":0}}}}"#;
    const TEXT: &str = r#"{"type":"text","timestamp":4,"sessionID":"ses_e288325f7ffe","part":{"type":"text","text":"pronto","time":{"start":1,"end":2}}}"#;
    const STEP_STOP: &str = r#"{"type":"step_finish","timestamp":5,"sessionID":"ses_e288325f7ffe","part":{"type":"step-finish","reason":"stop","cost":0,"tokens":{"input":344,"output":6,"reasoning":0,"cache":{"read":11008,"write":0}}}}"#;
    const ERR: &str = r#"{"type":"error","timestamp":6,"sessionID":"ses_x","error":{"type":"provider.free-limit","message":"Free usage limit reached.","status":429}}"#;

    #[test]
    fn parses_real_stream() {
        assert_eq!(parse_json_event(START, None), vec![AgentEvent::Session("ses_e288325f7ffe".into())]);
        assert!(matches!(
            parse_json_event(TOOL, None).as_slice(),
            [AgentEvent::ToolUse { name, input }, AgentEvent::ToolResult { ok: true, output }]
                if name == "patch" && input["patchText"] == "*** Begin Patch" && output == "Success."
        ));
        let e = parse_json_event(STEP_TOOLS, Some("openai/x"));
        assert_eq!(e.len(), 2);
        assert!(matches!(&e[1], AgentEvent::Context(c) if c.total() == 11182 && c.output_tokens == 150 && c.window.is_none()));
        assert!(matches!(&e[0], AgentEvent::Usage(u) if u.input_tokens == 11182 && u.output_tokens == 150 && u.model.as_deref() == Some("openai/x")));
        assert_eq!(parse_json_event(TEXT, None), vec![AgentEvent::Text("pronto".into())]);
        let e = parse_json_event(STEP_STOP, None);
        assert_eq!(e.len(), 3);
        assert!(matches!(&e[0], AgentEvent::Usage(u) if u.cache_read == 11008 && u.cost_usd == Some(0.0)));
        // Contexto = só o último passo (344 + 11008), não a soma dos passos.
        assert!(matches!(&e[1], AgentEvent::Context(c) if c.total() == 11352 && c.cache_read == 11008));
        assert!(matches!(&e[2], AgentEvent::Result { ok: true, summary, .. } if summary == "stop"));
        assert!(matches!(
            parse_json_event(ERR, None).as_slice(),
            [AgentEvent::Result { ok: false, summary, .. }] if summary.starts_with("Limite gratuito do OpenCode atingido")
        ));
        assert_eq!(parse_json_event("log solto", None), vec![AgentEvent::Raw("log solto".into())]);
    }

    /// O que a CLI faz entre um passo e outro (nova tentativa, espera de
    /// trabalho em segundo plano) não pode ficar mudo na conversa.
    #[test]
    fn retry_and_background_wait_are_visible() {
        let retry = r#"{"type":"retry","timestamp":1000,"attempt":2,"nextRetryAt":4000,"error":{"type":"provider.transport","message":"Can't reach opencode.ai."}}"#;
        let evs = parse_json_event(retry, None);
        assert!(
            matches!(&evs[..], [AgentEvent::Notice { level, text }]
                if level == "warn" && text.contains("tentativa 2") && text.contains("em 3 s") && text.contains("Can't reach")),
            "{evs:?}"
        );
        let bg = r#"{"type":"background_wait","timestamp":5,"jobs":[{"id":"ses_1","kind":"subagent","title":"Corrigir"},{"id":"ses_2","kind":"shell","title":"Gates"}]}"#;
        let evs = parse_json_event(bg, None);
        assert!(
            matches!(&evs[..], [AgentEvent::BackgroundTasks { live: 2 }, AgentEvent::Notice { level, text }]
                if level == "info" && text.contains("2 trabalho") && text.contains("Corrigir, Gates")),
            "{evs:?}"
        );
    }

    // Linha real (opencode 2.0.22, `run --format json`, encurtada): o id da
    // chamada vem em `part.id` ("call_..."), e existe também `part.partID`.
    const READ: &str = r#"{"type":"tool_use","timestamp":1794677373580,"sessionID":"ses_e24e4b9b4ffe","part":{"partID":"prt_1db1b7974001","sessionID":"ses_e24e4b9b4ffe","messageID":"msg_1db1b738c001","type":"tool","id":"call_ff5bd8c5844a","tool":"read","state":{"status":"completed","input":{"path":"README.md","limit":20},"output":"Read file README.md, lines 1-3","title":"read","time":{"start":1,"end":2}}}}"#;

    #[test]
    fn parses_real_tool_line_of_v2() {
        // A saída da ferramenta vem junto: era ela que se perdia, e a conversa
        // do opencode ficava só com chamadas sem resultado nenhum.
        assert!(matches!(
            parse_json_event(READ, Some("openai/x")).as_slice(),
            [AgentEvent::ToolUse { name, input }, AgentEvent::ToolResult { ok: true, output }]
                if name == "read" && input["path"] == "README.md" && input["limit"] == 20
                    && output == "Read file README.md, lines 1-3"
        ));
        // A mesma forma com a ferramenta "task": o subagente recebe o id da chamada (`part.id`).
        let task = READ.replace(r#""tool":"read""#, r#""tool":"task""#);
        let e = parse_json_event(&task, None);
        assert!(matches!(&e[1], AgentEvent::SubagentStart { id, .. } if id == "call_ff5bd8c5844a"), "{e:?}");
        assert!(matches!(&e[2], AgentEvent::SubagentEnd { id, ok: true, .. } if id == "call_ff5bd8c5844a"));
    }

    // Linha SINTÉTICA (formato da ferramenta "task" segundo o código-fonte da CLI;
    // não conferida numa execução real).
    const TASK: &str = r#"{"type":"tool_use","timestamp":2,"sessionID":"ses_1","part":{"type":"tool","id":"prt_9","callID":"call_7","tool":"task","state":{"status":"completed","input":{"description":"Listar","prompt":"liste","subagent_type":"general"},"output":"a.txt","metadata":{"sessionId":"ses_filha"}}}}"#;

    #[test]
    fn task_tool_becomes_subagent() {
        let e = parse_json_event(TASK, None);
        assert_eq!(e.len(), 3);
        assert!(matches!(&e[0], AgentEvent::ToolUse { name, .. } if name == "task"));
        assert_eq!(
            e[1],
            AgentEvent::SubagentStart {
                id: "call_7".into(),
                parent: None,
                description: "Listar".into(),
                subagent_type: "general".into(),
                prompt: "liste".into(),
            }
        );
        assert_eq!(e[2], AgentEvent::SubagentEnd { id: "call_7".into(), ok: true, result: "a.txt".into() });
        // Ferramenta comum: chamada e saída, sem virar subagente.
        assert!(matches!(
            parse_json_event(TOOL, None).as_slice(),
            [AgentEvent::ToolUse { .. }, AgentEvent::ToolResult { ok: true, .. }]
        ));
    }

    #[test]
    fn command_uses_stdin() {
        // O modelo vem da tarefa; o do provedor é só o valor inicial das conversas novas.
        let p = OpencodeProvider::with_model("openai/gpt");
        assert_eq!(p.default_model().as_deref(), Some("openai/gpt"));
        let opts = TurnOptions { model: Some("google/gemini".into()), system_note: Some("cópia isolada".into()), ..Default::default() };
        let c = p.task_command("a \"b\" %PATH%\nc", Path::new("."), Some("ses_1"), &opts);
        assert_eq!(c.args, ["run", "--format", "json", "--print-logs", "--log-level", "debug", "-m", "google/gemini", "--session", "ses_1"]);
        assert_eq!(c.cwd.as_deref(), Some(Path::new(".")));
        // Sessão existente: o aviso de ambiente já foi dado no primeiro pedido.
        assert_eq!(c.stdin.as_deref(), Some("a \"b\" %PATH%\nc"));
        let c = p.task_command("oi", Path::new("."), None, &opts);
        assert_eq!(c.stdin.as_deref(), Some("[Aviso do ambiente] cópia isolada\n\noi"));
        // Sem modelo na tarefa, vale o padrão da CLI (nenhum `-m`); nome inválido é ignorado.
        let c = p.task_command("oi", Path::new("."), None, &TurnOptions::default());
        assert_eq!(c.args, ["run", "--format", "json", "--print-logs", "--log-level", "debug"]);
        let bad = TurnOptions { model: Some("--auto".into()), ..Default::default() };
        assert_eq!(p.task_command("oi", Path::new("."), None, &bad).args, ["run", "--format", "json", "--print-logs", "--log-level", "debug"]);
        use crate::permissions::AccessMode;
        let c = p.task_command("oi", Path::new("."), None, &TurnOptions { access: AccessMode::Plan, ..Default::default() });
        assert_eq!(c.args, ["run", "--format", "json", "--print-logs", "--log-level", "debug", "--agent", "plan"]);
        // Regras de Planejar e Bypass vão na sessão, nunca no ambiente do processo.
        assert!(c.env.is_empty());
        let c = p.task_command("oi", Path::new("."), None, &TurnOptions { access: AccessMode::Bypass, ..Default::default() });
        assert!(c.env.is_empty());
        assert_eq!(c.args, ["run", "--format", "json", "--print-logs", "--log-level", "debug"]);
    }

    #[test]
    fn models_list() {
        let out = "\u{1b}[90mgoogle/gemini-2.5-pro\u{1b}[0m\nopenai/gpt-6-luna\n\nopenai/gpt-6-luna\naviso solto\n";
        let m = parse_models(out);
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].value.as_str(), m[0].label.as_str(), m[0].hint.as_str()), ("google/gemini-2.5-pro", "Gemini 2.5 Pro", "google"));
    }

    #[test]
    fn auth_list() {
        let out = "\u{1b}[90m┌  Credentials\u{1b}[0m\n│\n●  Google            API key                     stored\n●  OpenAI            OAuth                       stored\n└  2 credentials\n";
        assert_eq!(parse_auth_list(out), LoginStatus::LoggedIn);
        assert_eq!(parse_auth_list("┌  Credentials\n└  0 credentials\n"), LoginStatus::LoggedOut);
    }

    fn run(lines: &[&str], end: TurnEnd) -> Vec<AgentEvent> {
        let mut t = OpencodeProvider::new().turn_tracker();
        let mut all = Vec::new();
        for l in lines {
            let evs = parse_json_event(l, None);
            t.observe(l, &evs);
            all.extend(evs);
        }
        all.extend(t.finish(end));
        all
    }

    #[test]
    fn missing_last_step_finish_synthesizes_result() {
        // opencode 2.0.22: o último passo (texto final) sai sem `step_finish`.
        let evs = run(&[START, TOOL, STEP_TOOLS, START, TEXT], TurnEnd::Exited { ok: true });
        let usages = evs.iter().filter(|e| matches!(e, AgentEvent::Usage(_))).count();
        assert_eq!(usages, 1, "só o passo que terminou tem uso conhecido");
        assert_eq!(evs.last(), Some(&AgentEvent::Result { ok: true, summary: "stop".into(), cost: None }));
        // Saída com erro: resultado de falha.
        let evs = run(&[START, TEXT], TurnEnd::Exited { ok: false });
        assert!(matches!(evs.last(), Some(AgentEvent::Result { ok: false, .. })));
    }

    #[test]
    fn result_is_not_duplicated() {
        let evs = run(&[START, TOOL, STEP_TOOLS, START, TEXT, STEP_STOP], TurnEnd::Exited { ok: true });
        assert_eq!(evs.iter().filter(|e| matches!(e, AgentEvent::Result { .. })).count(), 1);
        let evs = run(&[START, ERR], TurnEnd::Exited { ok: false });
        assert_eq!(evs.iter().filter(|e| matches!(e, AgentEvent::Result { .. })).count(), 1);
        // Cancelado: sem resultado sintético (o estado da tarefa já diz).
        let evs = run(&[START, TOOL, STEP_TOOLS, START], TurnEnd::Cancelled);
        assert!(!evs.iter().any(|e| matches!(e, AgentEvent::Result { .. })));
        assert_eq!(evs.iter().filter(|e| matches!(e, AgentEvent::Usage(_))).count(), 1);
    }

    #[test]
    fn last_step_usage_from_other_line() {
        // Se alguma linha trouxer os tokens do passo em andamento, eles entram.
        let msg = r#"{"type":"message","timestamp":5,"sessionID":"ses_e288325f7ffe","part":{"type":"assistant","tokens":{"input":344,"output":6,"reasoning":0,"cache":{"read":11008,"write":0}},"cost":0}}"#;
        let evs = run(&[START, TEXT, msg], TurnEnd::Exited { ok: true });
        assert!(evs.iter().any(|e| matches!(e, AgentEvent::Usage(u) if u.input_tokens == 344 && u.cache_read == 11008)));
        // Com o `step_finish` do passo, a linha extra não conta duas vezes.
        let evs = run(&[START, TEXT, msg, STEP_STOP], TurnEnd::Exited { ok: true });
        assert_eq!(evs.iter().filter(|e| matches!(e, AgentEvent::Usage(_))).count(), 1);
    }
}
