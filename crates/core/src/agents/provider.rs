//! Contrato comum dos provedores de agente (CLIs oficiais).
//! A IDE nunca lê nem guarda tokens: cada CLI cuida do próprio login.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Comando a ser executado (no PTY ou via tokio::process).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    /// Texto enviado pela entrada padrão (o prompt). Evita problemas de
    /// escape de aspas/%/quebras de linha nos wrappers `.cmd` do npm no Windows.
    #[serde(default)]
    pub stdin: Option<String>,
}

impl CommandSpec {
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            stdin: None,
        }
    }
    pub fn arg(mut self, a: impl Into<String>) -> Self {
        self.args.push(a.into());
        self
    }
    pub fn args(mut self, a: impl IntoIterator<Item = String>) -> Self {
        self.args.extend(a);
        self
    }
    pub fn cwd(mut self, p: impl Into<PathBuf>) -> Self {
        self.cwd = Some(p.into());
        self
    }
    pub fn stdin(mut self, s: impl Into<String>) -> Self {
        self.stdin = Some(s.into());
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoginStatus {
    NotInstalled,
    LoggedOut,
    LoggedIn,
    Unknown,
}

/// Consumo de tokens de um turno (ou de um passo) do agente.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub model: Option<String>,
    /// Custo informado pela própria CLI (quando houver). Com assinatura OAuth
    /// pode vir 0/ausente; o custo "equivalente em API" é calculado em `metrics`.
    pub cost_usd: Option<f64>,
}

impl TokenUsage {
    /// Nenhum token e nenhum custo: o turno não chamou modelo algum.
    pub fn is_empty(&self) -> bool {
        self.input_tokens == 0
            && self.output_tokens == 0
            && self.cache_read == 0
            && self.cache_write == 0
            && self.cost_usd.unwrap_or(0.0) <= 0.0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AgentEvent {
    /// Id de sessão da CLI (para continuar a conversa).
    Session(String),
    /// Mensagem enviada pelo usuário (turnos de resposta).
    User(String),
    Text(String),
    /// A conversa foi compactada (resumo no lugar do histórico): tamanho do
    /// contexto antes e depois, e se foi pedida (`manual`) ou feita pela CLI (`auto`).
    Compacted {
        pre_tokens: u64,
        post_tokens: u64,
        trigger: String,
    },
    /// O Argus vai compactar a conversa antes de mandar a mensagem. `reason` é
    /// `size` (passou do limite) ou `idle` (parada além da vida do cache).
    ///
    /// Só ao vivo, não vai ao histórico: serve para a tela dizer por que a CLI
    /// vai ficar muda por alguns minutos antes de começar a responder. O fim
    /// vem no [`AgentEvent::Compacted`].
    Compacting {
        reason: String,
    },
    /// Pedaço de texto ainda sendo gerado (claude com `--include-partial-messages`).
    /// Só vai ao vivo para a tela: não é gravado, e o `Text` completo vem depois.
    TextDelta(String),
    /// Pedaço do raciocínio ainda sendo gerado (`thinking_delta`). Como o
    /// `TextDelta`: só ao vivo, o `Thinking` completo vem depois.
    ThinkingDelta(String),
    /// Raciocínio do modelo (bloco `thinking`), mostrado recolhido no chat.
    Thinking(String),
    ToolUse {
        name: String,
        input: serde_json::Value,
    },
    /// Saída de uma ferramenta comum (não de subagente). Vem na mesma ordem dos
    /// `ToolUse` do mesmo dono; `output` é cortado em [`TOOL_OUTPUT_MAX`] caracteres.
    ToolResult {
        ok: bool,
        output: String,
    },
    /// O usuário respondeu a um cartão de pergunta (claude `AskUserQuestion` ou
    /// o bloco ```argus-ask). Entra no lugar do `User` daquele turno: o agente
    /// recebe `text` normalmente, mas na conversa isso não é fala do usuário —
    /// é o cartão logo acima ficando preenchido.
    ///
    /// `picked` traz as opções escolhidas por pergunta, na ordem das perguntas,
    /// e `extra` o texto de "Outra" (vazio onde não houve). Guardar as escolhas,
    /// e não só o texto enviado, é o que permite o cartão se mostrar respondido
    /// depois de recarregar — remontá-las a partir do texto seria adivinhação.
    AskAnswered {
        text: String,
        picked: Vec<Vec<String>>,
        extra: Vec<String>,
    },
    /// O usuário respondeu a uma pergunta ACP (`request` é o id do pedido).
    /// Não é saída de ferramenta: só fecha o cartão correspondente, no histórico
    /// e ao vivo, para ele não voltar a ficar clicável depois de recarregar.
    AcpAnswered {
        request: String,
    },

    /// A CLI pediu permissão para usar uma ferramenta (claude
    /// `control_request` `can_use_tool`). O Argus mostra o cartão e responde
    /// pelo orquestrador; `request` é o id do pedido de controle.
    PermissionRequest {
        request: String,
        tool: String,
        #[serde(default)]
        input: serde_json::Value,
        #[serde(default)]
        suggestions: Vec<serde_json::Value>,
        #[serde(default)]
        tool_use_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        decision_reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        blocked_path: Option<String>,
    },
    /// O usuário respondeu a um pedido de permissão do Claude; fecha o cartão.
    PermissionAnswered {
        request: String,
        allowed: bool,
    },
    Result {
        ok: bool,
        summary: String,
        cost: Option<f64>,
    },
    Usage(TokenUsage),
    Raw(String),
    /// Um subagente nasceu (ferramenta Task/Agent). `id` é o id do tool_use que
    /// o criou; `parent` é o id do subagente que o criou (None = agente principal).
    SubagentStart {
        id: String,
        parent: Option<String>,
        description: String,
        subagent_type: String,
        prompt: String,
    },
    /// O subagente `id` terminou; `result` é o texto devolvido a quem o chamou.
    SubagentEnd {
        id: String,
        ok: bool,
        result: String,
    },
    /// O subagente `id` foi solto em segundo plano: a ferramenta devolveu antes
    /// de ele acabar e o fim virá num `task_notification`, que pode cair num
    /// turno seguinte (ou nunca, se a conversa for encerrada).
    ///
    /// Sem este evento a tela não tinha como distinguir "ainda trabalhando" de
    /// "morreu no meio": todo subagente sem fim com a tarefa parada virava
    /// "interrompido", e isso levava a relançar trabalho que estava andando.
    SubagentDetached {
        id: String,
    },
    /// Números que a CLI informa no fim do subagente `id` (vem logo antes do
    /// `SubagentEnd`): duração total, tokens (claude: `totalTokens`, o tamanho
    /// do contexto da última chamada do subagente) e quantas ferramentas usou.
    SubagentStats {
        id: String,
        #[serde(default)]
        model: Option<String>,
        duration_ms: Option<u64>,
        tokens: Option<u64>,
        tool_uses: Option<u64>,
    },
    /// Evento interno do subagente `subagent` (texto, ferramenta...). Os eventos
    /// do agente principal continuam vindo sem este invólucro.
    Scoped {
        subagent: String,
        event: Box<AgentEvent>,
    },
    /// O usuário trocou o agente (provedor) da conversa: `from` e `to` são ids de
    /// provedor. Vira a linha divisória "Agente trocado: X → Y" no chat.
    ProviderSwitch {
        from: String,
        to: String,
    },
    /// A CLI negou uma ferramenta por falta de permissão. `tool` é o nome da
    /// ferramenta ("Bash", "PowerShell"...) e `command` o comando pedido (vazio
    /// quando a ferramenta não é de shell). `reason` é o motivo que a CLI deu
    /// quando não foi a lista de comandos liberados (claude: classificador do
    /// modo Auto ou verificação do próprio comando); ausente nos eventos antigos.
    Denied {
        tool: String,
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// Ocupação da janela de contexto: tokens do último pedido do agente
    /// principal ao modelo. Não vai para o histórico: o último valor fica na tarefa.
    Context(crate::agents::context::ContextUsage),
    /// Limite de uso do plano informado pela CLI (claude: `rate_limit_event`):
    /// janela (`five_hour`, `seven_day`...), fração usada (0 a 1), quando
    /// reinicia (segundos desde 1970) e o estado (`allowed`, `allowed_warning`,
    /// `rejected`). Não vai para o histórico: o último valor de cada janela fica
    /// nas configurações.
    /// Aviso da CLI que vale mostrar: nova tentativa na API, hook que falhou,
    /// notificação. `level`: "info", "warn" ou "err".
    Notice {
        level: String,
        text: String,
    },
    /// Um hook disparou (claude `hook_response`, com `--include-hook-events`
    /// todos os eventos vêm, não só o `SessionStart`). `name` é o que a CLI
    /// mostra ("PreToolUse:Bash"), `event` o evento ("PreToolUse"), `outcome`
    /// "success", "error" ou "cancelled", e `detail` o começo da saída.
    Hook {
        name: String,
        event: String,
        outcome: String,
        code: Option<i64>,
        detail: String,
    },
    /// Conferência da caracterização depois do turno (`crate::caracterizacao`):
    /// o Argus rodou os testes do projeto e comparou esperado com atual.
    Caracterizacao(crate::caracterizacao::Resultado),
    /// Lista corrente de trabalho em segundo plano informada pela CLI (claude
    /// `background_tasks_changed`): só o tamanho interessa. Não vai ao histórico
    /// nem à interface: serve ao orquestrador para não matar a CLI com trabalho
    /// em voo (compactação automática, troca de opções, descarte do host).
    BackgroundTasks {
        live: usize,
    },
    /// Andamento de um subagente (claude `task_progress`): o que ele está
    /// fazendo agora e os números até aqui. Só ao vivo, não vai ao histórico.
    SubagentProgress {
        id: String,
        activity: String,
        tokens: Option<u64>,
        tool_uses: Option<u64>,
        duration_ms: Option<u64>,
    },
    RateLimit {
        window: String,
        utilization: Option<f64>,
        resets_at: Option<u64>,
        status: String,
    },
}

/// Máximo de caracteres guardados da saída de uma ferramenta (`ToolResult`).
pub const TOOL_OUTPUT_MAX: usize = 4000;

/// Os primeiros `max` caracteres de `t`, com "…" quando cortado. Mora aqui, e
/// não num provedor, porque o corte da saída de ferramenta vale para todos.
pub fn truncate_chars(t: &str, max: usize) -> String {
    match t.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &t[..i]),
        None => t.to_string(),
    }
}

/// Opções de um turno, escolhidas por tarefa.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnOptions {
    /// Modelo pedido à CLI (claude: `--model`; opencode: `-m`). None = padrão da CLI.
    pub model: Option<String>,
    /// Aviso curto sobre o ambiente (cópia isolada do projeto). O claude o recebe
    /// por `--append-system-prompt`; quem não tem isso prefixa o primeiro pedido.
    pub system_note: Option<String>,
    /// Modo de acesso da conversa (Planejar / normal / Bypass).
    pub access: crate::permissions::AccessMode,
    /// Nível de esforço (claude: `--effort`). None = padrão da CLI.
    pub effort: Option<String>,
    /// Teto de custo do turno em US$ (claude: `--max-budget-usd`).
    pub max_budget_usd: Option<f64>,
    /// Modelo reserva quando o principal está sobrecarregado (claude: `--fallback-model`).
    pub fallback_model: Option<String>,
    /// Retoma a sessão numa cópia nova (claude: `--fork-session`): a original fica como estava.
    pub fork: bool,
    /// Elenco do Enxame (claude: `--agents`). Vazio = sem enxame, e a opção não
    /// é passada: a CLI fica com os subagentes dela, como sempre.
    pub elenco: Vec<crate::agents::elenco::Papel>,
}

/// Um modelo que a CLI aceita.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// Valor passado à CLI.
    pub value: String,
    /// Nome para exibir.
    pub label: String,
    /// Segunda linha: descrição informada pela CLI ou o provedor (pode ser vazia).
    pub hint: String,
    /// Grupo na lista (provedor do prefixo "provedor/"; vazio = sem grupo).
    #[serde(default)]
    pub group: String,
    /// Selo curto ao lado do nome (ex.: "1M" para janela de 1M tokens).
    #[serde(default)]
    pub badge: String,
    /// O item representa o padrão da CLI (não é passado em `--model`): só o
    /// rótulo e a dica (qual modelo ele resolve) são usados.
    #[serde(default)]
    pub default: bool,
}

impl ModelInfo {
    pub fn new(
        value: impl Into<String>,
        label: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        ModelInfo {
            value: value.into(),
            label: label.into(),
            hint: hint.into(),
            group: String::new(),
            badge: String::new(),
            default: false,
        }
    }
}

/// Nome legível a partir do id de um modelo, sem inventar nada além de caixa e
/// separadores: "openai/gpt-6-luna" -> "GPT-6 Luna", "claude-sonnet-4-5" ->
/// "Claude Sonnet 4.5", "llama-3.1-70b-instruct" -> "Llama 3.1 70B Instruct".
pub fn pretty_model_name(id: &str) -> String {
    const UPPER: &[&str] = &[
        "gpt", "glm", "oss", "ai", "vl", "llm", "qwq", "moe", "api", "tts",
    ];
    let name = id.rsplit('/').next().unwrap_or(id);
    let mut out = String::new();
    let mut prev: Option<&str> = None;
    for raw in name.split(['-', '_', ' ']).filter(|t| !t.is_empty()) {
        let lower = raw.to_ascii_lowercase();
        let digit_start = raw.starts_with(|c: char| c.is_ascii_digit());
        let word = if UPPER.contains(&lower.as_str())
            || (digit_start && raw.len() <= 5 && raw.ends_with(['b', 'k', 'm']))
        {
            raw.to_ascii_uppercase()
        } else {
            let mut c = raw.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        };
        let all_digits = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
        let sep = match prev {
            None => "",
            Some(p) if all_digits(raw) && all_digits(p) && raw.len() <= 2 && p.len() <= 2 => ".",
            Some(p) if digit_start && UPPER.contains(&p.to_ascii_lowercase().as_str()) => "-",
            _ => " ",
        };
        out.push_str(sep);
        out.push_str(&word);
        prev = Some(raw);
    }
    if out.is_empty() {
        id.to_string()
    } else {
        out
    }
}

#[cfg(test)]
mod pretty_tests {
    use super::pretty_model_name as p;
    #[test]
    fn pretty_names() {
        assert_eq!(p("openai/gpt-6-luna"), "GPT-6 Luna");
        assert_eq!(p("anthropic/claude-sonnet-4-5"), "Claude Sonnet 4.5");
        assert_eq!(p("gemini-2.5-pro"), "Gemini 2.5 Pro");
        assert_eq!(p("meta/llama-3.1-70b-instruct"), "Llama 3.1 70B Instruct");
        assert_eq!(p("x/gpt-oss-120b"), "GPT OSS-120B");
        assert_eq!(p("claude-haiku-4-5-20251001"), "Claude Haiku 4.5 20251001");
    }
}

/// Um nome de modelo pode virar argumento de linha de comando? Recusa vazio,
/// espaços, caracteres de controle e o que começa com `-` (seria lido como opção).
pub fn valid_model_name(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= 200
        && !m.starts_with('-')
        && m.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/:[]#@+".contains(c))
}

/// Resumo de um subagente, montado a partir dos eventos de uma tarefa.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubagentInfo {
    pub id: String,
    pub parent: Option<String>,
    pub description: String,
    pub subagent_type: String,
    pub prompt: String,
    /// Já recebeu `SubagentEnd`.
    pub done: bool,
    /// Foi solto em segundo plano (`SubagentDetached`) e ainda não terminou: o
    /// turno da CLI pode acabar com ele vivo, e isso não é interrupção.
    #[serde(default)]
    pub background: bool,
    /// Resultado do `SubagentEnd` (None enquanto roda).
    pub ok: Option<bool>,
    pub result: Option<String>,
    /// Modelo informado pela CLI no resultado do subagente.
    #[serde(default)]
    pub model: Option<String>,
    /// Duração informada pela CLI, em milissegundos.
    #[serde(default)]
    pub duration_ms: Option<u64>,
}

/// Lista os subagentes de uma sequência de eventos, na ordem em que nasceram.
pub fn subagents_of(events: &[AgentEvent]) -> Vec<SubagentInfo> {
    let mut out: Vec<SubagentInfo> = Vec::new();
    for ev in events {
        match ev {
            AgentEvent::SubagentStart {
                id,
                parent,
                description,
                subagent_type,
                prompt,
            } => {
                if !out.iter().any(|s| &s.id == id) {
                    out.push(SubagentInfo {
                        id: id.clone(),
                        parent: parent.clone(),
                        description: description.clone(),
                        subagent_type: subagent_type.clone(),
                        prompt: prompt.clone(),
                        done: false,
                        background: false,
                        ok: None,
                        result: None,
                        model: None,
                        duration_ms: None,
                    });
                }
            }
            AgentEvent::SubagentDetached { id } => {
                if let Some(s) = out.iter_mut().find(|s| &s.id == id) {
                    s.background = true;
                }
            }
            AgentEvent::SubagentEnd { id, ok, result } => {
                if let Some(s) = out.iter_mut().find(|s| &s.id == id) {
                    s.done = true;
                    s.background = false;
                    s.ok = Some(*ok);
                    s.result = Some(result.clone());
                }
            }
            AgentEvent::SubagentStats {
                id,
                model,
                duration_ms,
                ..
            } => {
                if let Some(s) = out.iter_mut().find(|s| &s.id == id) {
                    if model.is_some() {
                        s.model = model.clone();
                    }
                    if duration_ms.is_some() {
                        s.duration_ms = *duration_ms;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

impl AgentEvent {
    /// Envolve o evento em `Scoped` quando `subagent` é Some. `SubagentStart` e
    /// `SubagentEnd` nunca são envolvidos (já carregam `id`/`parent`).
    pub fn scoped(self, subagent: Option<&str>) -> AgentEvent {
        match (subagent, &self) {
            (None, _)
            | (
                _,
                AgentEvent::SubagentStart { .. }
                | AgentEvent::SubagentEnd { .. }
                | AgentEvent::SubagentDetached { .. }
                | AgentEvent::Scoped { .. },
            ) => self,
            (Some(s), _) => AgentEvent::Scoped {
                subagent: s.to_string(),
                event: Box::new(self),
            },
        }
    }

    /// Id do subagente a que o evento se refere: o de `Scoped`, ou o próprio
    /// `id` em `SubagentStart`/`SubagentEnd`. None = evento do agente principal.
    pub fn subagent_id(&self) -> Option<&str> {
        match self {
            AgentEvent::Scoped { subagent, .. } => Some(subagent),
            AgentEvent::SubagentStart { id, .. }
            | AgentEvent::SubagentEnd { id, .. }
            | AgentEvent::SubagentDetached { id }
            | AgentEvent::SubagentStats { id, .. } => Some(id),
            _ => None,
        }
    }

    /// O evento sem o invólucro `Scoped`.
    pub fn inner(&self) -> &AgentEvent {
        match self {
            AgentEvent::Scoped { event, .. } => event.inner(),
            o => o,
        }
    }

    /// Nome curto do tipo (usado na persistência). `Scoped` usa o do evento interno.
    pub fn kind(&self) -> &'static str {
        match self {
            AgentEvent::SubagentStart { .. } => "SubagentStart",
            AgentEvent::SubagentEnd { .. } => "SubagentEnd",
            AgentEvent::SubagentDetached { .. } => "SubagentDetached",
            AgentEvent::SubagentStats { .. } => "SubagentStats",
            AgentEvent::Scoped { event, .. } => event.kind(),
            AgentEvent::Session(_) => "Session",
            AgentEvent::User(_) => "User",
            AgentEvent::Text(_) => "Text",
            AgentEvent::TextDelta(_) => "TextDelta",
            AgentEvent::Compacted { .. } => "Compacted",
            AgentEvent::Compacting { .. } => "Compacting",
            AgentEvent::RateLimit { .. } => "RateLimit",
            AgentEvent::ThinkingDelta(_) => "ThinkingDelta",
            AgentEvent::Notice { .. } => "Notice",
            AgentEvent::Hook { .. } => "Hook",
            AgentEvent::Caracterizacao(_) => "Caracterizacao",
            AgentEvent::SubagentProgress { .. } => "SubagentProgress",
            AgentEvent::ToolUse { .. } => "ToolUse",
            AgentEvent::Thinking(_) => "Thinking",
            AgentEvent::ToolResult { .. } => "ToolResult",
            AgentEvent::AcpAnswered { .. } => "AcpAnswered",
            AgentEvent::PermissionRequest { .. } => "PermissionRequest",
            AgentEvent::PermissionAnswered { .. } => "PermissionAnswered",
            AgentEvent::AskAnswered { .. } => "AskAnswered",
            AgentEvent::Result { .. } => "Result",
            AgentEvent::Usage(_) => "Usage",
            AgentEvent::Raw(_) => "Raw",
            AgentEvent::ProviderSwitch { .. } => "ProviderSwitch",
            AgentEvent::Denied { .. } => "Denied",
            AgentEvent::Context(_) => "Context",
            AgentEvent::BackgroundTasks { .. } => "BackgroundTasks",
        }
    }
}

/// Ids das mensagens de usuário respondidas por um `result` em stream-json.
/// `None` quando a CLI não informa o campo — é o caso do claude 2.1.220,
/// mesmo enviando `uuid` na mensagem. Sem isso não há como saber se um
/// `result` tardio veio do turno atual ou de trabalho em segundo plano.
pub fn result_message_ids(line: &str) -> Option<Vec<String>> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let ids = v.get("user_message_uuids")?.as_array()?;
    let ids: Vec<String> = ids
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect();
    (!ids.is_empty()).then_some(ids)
}

/// Id do comando confirmado por uma linha `command_lifecycle` do claude.
///
/// O claude 2.1.220 não devolve `user_message_uuids` no `result`, mas devolve
/// o `uuid` enviado em `command_lifecycle.command_uuid` (conferido com a CLI
/// instalada). Com isso o host pode saber que o `result` seguinte pertence ao
/// comando atual e continuar vivo entre turnos. `None` = a linha não é uma
/// confirmação de comando.
pub fn command_lifecycle_id(line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if v.get("type").and_then(|t| t.as_str()) != Some("command_lifecycle") {
        return None;
    }
    v.get("command_uuid")?.as_str().map(str::to_string)
}

/// Estado de uma linha `command_lifecycle` (`queued`, `started`, `cancelled`).
/// Usado para saber se a CLI confirmou a interrupção do comando deste turno.
pub fn command_lifecycle_state(line: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if v.get("type").and_then(|t| t.as_str()) != Some("command_lifecycle") {
        return None;
    }
    v.get("state")?.as_str().map(str::to_string)
}

pub trait AgentProvider: Send + Sync {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    /// Caminho do executável, se instalado.
    fn detect(&self) -> Option<PathBuf>;
    fn login_status(&self) -> LoginStatus;
    /// Comando interativo de login (rodar no PTY).
    fn login_command(&self) -> CommandSpec;
    /// Comando de um turno. O prompt vai em `CommandSpec::stdin`.
    /// Com `session` = Some, continua a conversa existente.
    fn task_command(
        &self,
        prompt: &str,
        cwd: &Path,
        session: Option<&str>,
        opts: &TurnOptions,
    ) -> CommandSpec;
    /// Provedor que conversa por ACP: um processo vivo, mensagens JSON-RPC e
    /// pedidos de permissão/pergunta que esperam resposta do usuário. O
    /// orquestrador usa um caminho próprio para ele, sem spawn por turno.
    fn acp(&self) -> bool {
        false
    }
    /// Comando de um host que fica vivo entre turnos. `None` (padrão) = um
    /// processo por turno, como sempre. Quando há host, o prompt NÃO vai em
    /// `stdin`: cada turno é uma mensagem enviada por [`Self::host_message`].
    fn host_command(
        &self,
        _cwd: &Path,
        _session: Option<&str>,
        _opts: &TurnOptions,
    ) -> Option<CommandSpec> {
        None
    }
    /// Linha enviada ao host para começar um turno. `id` correlaciona a mensagem
    /// (a CLI do claude aceita `uuid` e o devolve no `result` quando o campo vem).
    fn host_message(&self, prompt: &str, id: &str) -> String {
        serde_json::json!({
            "type": "user",
            "uuid": id,
            "message": { "role": "user", "content": prompt },
            "parent_tool_use_id": null
        })
        .to_string()
    }
    /// O host aceita uma mensagem nova no meio de um turno (steering): a CLI a
    /// encaixa antes da próxima chamada ao modelo e fecha tudo num `result` só.
    fn host_steer(&self) -> bool {
        false
    }
    /// Verdadeiro quando uma linha do host fecha o turno atual.
    fn host_turn_ended(&self, _line: &str) -> bool {
        false
    }
    /// Verdadeiro quando uma linha, chegando com a conversa parada, mostra que
    /// a CLI começou um turno sozinha (claude: acordou com o fim de um comando
    /// em segundo plano). Linhas de estado soltas (`task_notification`,
    /// `command_lifecycle`) não contam: elas não terminam com um `result`.
    fn host_turn_started(&self, _line: &str) -> bool {
        false
    }
    /// Ids respondidos pelo `result`. `None` = a CLI não correlaciona por aqui;
    /// nesse caso vale [`Self::host_ack_id`] para decidir se o host continua.
    fn host_result_message_ids(&self, line: &str) -> Option<Vec<String>> {
        result_message_ids(line)
    }
    /// Confirmação de que a CLI recebeu o comando deste turno (claude:
    /// `command_lifecycle.command_uuid`). `None` = a CLI não informa.
    fn host_ack_id(&self, line: &str) -> Option<String> {
        command_lifecycle_id(line)
    }
    /// Confirmação de que o comando deste turno foi interrompido e o host pode
    /// continuar vivo. `None` = a CLI não informa lifecycle ou o estado não é
    /// `cancelled`; nesse caso o cancelamento permanece destrutivo.
    fn host_cancel_ack_id(&self, line: &str) -> Option<String> {
        (command_lifecycle_state(line).as_deref() == Some("cancelled"))
            .then(|| command_lifecycle_id(line))
            .flatten()
    }
    /// Pedido de interrupção via protocolo do host (ex.: control_request interrupt).
    /// `None` = provider não suporta; o orquestrador cai no sinal de SO.
    fn host_interrupt_message(&self, _request_id: &str) -> Option<String> {
        None
    }
    /// Troca modelo em sessão viva (control_request). None = não suporta.
    fn host_set_model_message(&self, _request_id: &str, _model: &str) -> Option<String> {
        None
    }
    /// Troca modo de permissão em sessão viva (control_request). None = não suporta.
    fn host_set_permission_mode_message(&self, _request_id: &str, _mode: &str) -> Option<String> {
        None
    }
    /// Pede status MCP em sessão viva (control_request). None = não suporta.
    fn host_mcp_status_message(&self, _request_id: &str) -> Option<String> {
        None
    }
    /// Aquece o que a CLI carrega ao iniciar (flags do `--help`, lista de
    /// modelos). Roda em background na abertura do app. Falha nunca atrapalha
    /// o turno: é só precaução de latência, não parte da conversa.
    fn warmup(&self) {}

    /// Modelo inicial das conversas novas deste provedor (None = padrão da CLI).
    fn default_model(&self) -> Option<String> {
        None
    }
    /// Modelo mais barato que o provedor aceita, para as chamadas curtas que o
    /// Argus faz por fora da conversa (hoje: o título da sessão, ver
    /// [`crate::agents::titler`]).
    ///
    /// `None` (padrão) significa "não tenho um barato garantido", e aí a
    /// chamada não acontece: melhor sessão sem título do que gastar o modelo
    /// caro da conversa para escrever uma frase.
    fn cheap_model(&self) -> Option<String> {
        None
    }
    /// Modelos que a CLI aceita, perguntando a ela (bloqueante; pode levar
    /// segundos). Não inclui o "padrão da CLI".
    fn list_models(&self) -> Result<Vec<ModelInfo>, String> {
        Ok(Vec::new())
    }
    /// Uma linha de saída pode gerar vários eventos.
    fn parse_line(&self, line: &str) -> Vec<AgentEvent>;
    /// Avisa que um processo novo da CLI vai começar para a sessão `session`
    /// (None = sessão nova). Provedores cujo parser guarda estado por processo
    /// (totais acumulados) zeram esse estado aqui.
    fn begin_turn(&self, _session: Option<&str>) {}
    /// Acompanhante do turno: vê cada linha da CLI e, quando o processo acaba
    /// (normalmente ou cancelado), devolve os eventos que faltaram (uso parcial,
    /// resultado que a CLI não imprimiu). Um por processo.
    fn turn_tracker(&self) -> Box<dyn TurnTracker> {
        Box::new(NoTracker)
    }
    /// O `Result` final do agente encerra o turno, mesmo que o processo da CLI
    /// ainda não tenha saído. Vale para provedor de turno único, cuja saída é o
    /// único sinal de fim: se um filho herda a saída e segura o processo, o
    /// turno ficaria "trabalhando" para sempre. `false` (padrão) = o fim é a
    /// saída do processo, como sempre.
    fn turn_ends_on_result(&self) -> bool {
        false
    }
}

/// Como o processo do turno terminou, para o [`TurnTracker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    /// Saiu sozinho; `ok` = código de saída zero.
    Exited { ok: bool },
    /// Morto pelo cancelamento do turno.
    Cancelled,
}

/// Estado de um único processo de turno (ver [`AgentProvider::turn_tracker`]).
pub trait TurnTracker: Send {
    /// Linha crua da CLI e os eventos que o parser tirou dela.
    fn observe(&mut self, line: &str, events: &[AgentEvent]);
    /// Ajusta os eventos de uma linha antes de gravar (chamado depois de
    /// `observe`): juntar pedaços de texto (gemini), trocar totais acumulados por
    /// diferenças (codex). Padrão: não mexe.
    fn transform(&mut self, events: Vec<AgentEvent>) -> Vec<AgentEvent> {
        events
    }
    /// Eventos a gravar no fim do processo.
    fn finish(&mut self, end: TurnEnd) -> Vec<AgentEvent>;
}

/// Acompanhante que não acrescenta nada.
pub struct NoTracker;

impl TurnTracker for NoTracker {
    fn observe(&mut self, _line: &str, _events: &[AgentEvent]) {}
    fn finish(&mut self, _end: TurnEnd) -> Vec<AgentEvent> {
        Vec::new()
    }
}

/// Localiza um executável no PATH, como o shell faria: percorre o PATH em
/// ordem e, em cada diretório, tenta as extensões na ordem de PATHEXT. O
/// primeiro achado vence, então um `.cmd` numa pasta anterior do PATH ganha de
/// um `.exe` numa pasta posterior.
pub fn which_bin(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let pathext = std::env::var("PATHEXT").ok();
    which_in(name, &path, pathext.as_deref())
}

/// Extensões que o Windows consegue executar (o resto da PATHEXT, como `.ps1`
/// ou `.vbs`, não roda por `CreateProcess` nem por `cmd /c` de forma útil).
const RUNNABLE_EXTS: [&str; 4] = ["com", "exe", "bat", "cmd"];

/// Núcleo de `which_bin`, com PATH e PATHEXT por parâmetro (para testes).
/// `pathext` = None usa o padrão do Windows. Fora do Windows, a PATHEXT é
/// ignorada e vale o primeiro arquivo com o nome exato.
pub(crate) fn which_in(
    name: &str,
    path: &std::ffi::OsStr,
    pathext: Option<&str>,
) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let exts: Vec<String> = pathext
        .unwrap_or(".COM;.EXE;.BAT;.CMD")
        .split(';')
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| RUNNABLE_EXTS.contains(&e.as_str()))
        .collect();
    // Nome que já traz uma extensão executável (`git.exe`) é procurado como veio.
    let has_ext = Path::new(name).extension().is_some_and(|e| {
        RUNNABLE_EXTS.contains(&e.to_string_lossy().to_ascii_lowercase().as_str())
    });
    for dir in std::env::split_paths(path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if cfg!(windows) {
            if has_ext {
                let c = dir.join(name);
                if c.is_file() {
                    return Some(c);
                }
                continue;
            }
            for e in &exts {
                let c = dir.join(format!("{name}.{e}"));
                if c.is_file() {
                    return Some(c);
                }
            }
        } else {
            let c = dir.join(name);
            if c.is_file() {
                return Some(c);
            }
        }
    }
    None
}

/// Executa um comando curto e devolve (sucesso, stdout+stderr). Sem janela de console no Windows.
pub(crate) fn run_capture(program: &Path, args: &[&str]) -> Option<(bool, String)> {
    let mut cmd = std::process::Command::new(program);
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push('\n');
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    Some((out.status.success(), s))
}

/// Como `run_capture`, devolvendo só a saída padrão (stderr descartado).
pub(crate) fn run_capture_stdout(program: &Path, args: &[&str]) -> Option<(bool, String)> {
    let mut cmd = std::process::Command::new(program);
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    Some((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    ))
}

/// Remove sequências ANSI (cores/cursor) de uma saída de terminal.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                for c2 in it.by_ref() {
                    if ('@'..='~').contains(&c2) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_lifecycle_state_reads_the_cancelled_ack() {
        let cancelled =
            r#"{"type":"command_lifecycle","command_uuid":"msg-7","state":"cancelled"}"#;
        assert_eq!(
            command_lifecycle_state(cancelled).as_deref(),
            Some("cancelled")
        );
        assert_eq!(command_lifecycle_id(cancelled).as_deref(), Some("msg-7"));
        let started = r#"{"type":"command_lifecycle","command_uuid":"msg-7","state":"started"}"#;
        assert_eq!(command_lifecycle_state(started).as_deref(), Some("started"));
        assert_eq!(command_lifecycle_state("texto"), None);
        assert_eq!(
            command_lifecycle_state(r#"{"type":"result","state":"cancelled"}"#),
            None
        );
    }

    #[test]
    fn result_message_ids_reads_claude_correlation() {
        let com_ids = r#"{"type":"result","user_message_uuids":["a","b"]}"#;
        assert_eq!(
            result_message_ids(com_ids),
            Some(vec!["a".into(), "b".into()])
        );
        // claude 2.1.220: tem uuid próprio e num_turns, mas não correlaciona.
        let sem_ids = r#"{"type":"result","uuid":"x","num_turns":1}"#;
        assert_eq!(result_message_ids(sem_ids), None);
        // Array vazio não correlaciona nada: não pode virar "result alheio".
        assert_eq!(
            result_message_ids(r#"{"type":"result","user_message_uuids":[]}"#),
            None
        );
        assert_eq!(result_message_ids("texto"), None);
    }

    #[test]
    fn command_lifecycle_id_reads_the_acknowledged_command() {
        let ack =
            r#"{"type":"command_lifecycle","command_uuid":"ARGUS-PROBE-1","state":"started"}"#;
        assert_eq!(command_lifecycle_id(ack).as_deref(), Some("ARGUS-PROBE-1"));
        assert_eq!(
            command_lifecycle_id(r#"{"type":"result","command_uuid":"x"}"#),
            None
        );
        assert_eq!(
            command_lifecycle_id(r#"{"type":"command_lifecycle","state":"queued"}"#),
            None
        );
        assert_eq!(command_lifecycle_id("texto"), None);
    }

    /// Cria `dir/arquivo` vazio.
    fn touch(dir: &Path, file: &str) -> PathBuf {
        let p = dir.join(file);
        std::fs::write(&p, b"").unwrap();
        p
    }

    fn join(dirs: &[&Path]) -> std::ffi::OsString {
        std::env::join_paths(dirs).unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn which_respects_path_order_over_exe() {
        let npm = tempfile::tempdir().unwrap();
        let bun = tempfile::tempdir().unwrap();
        touch(npm.path(), "opencode"); // script de shell sem extensão: ignorado
        let cmd = touch(npm.path(), "opencode.cmd");
        let exe = touch(bun.path(), "opencode.exe");
        let ext = Some(".COM;.EXE;.BAT;.CMD");
        assert_eq!(
            which_in("opencode", &join(&[npm.path(), bun.path()]), ext),
            Some(cmd.clone())
        );
        assert_eq!(
            which_in("opencode", &join(&[bun.path(), npm.path()]), ext),
            Some(exe)
        );
        assert_eq!(
            which_in("nada", &join(&[npm.path(), bun.path()]), ext),
            None
        );
        // Só o script sem extensão: não é executável no Windows.
        let so = tempfile::tempdir().unwrap();
        touch(so.path(), "opencode");
        assert_eq!(which_in("opencode", &join(&[so.path()]), ext), None);
        let _ = cmd;
    }

    #[cfg(windows)]
    #[test]
    fn which_follows_pathext_order_within_dir() {
        let d = tempfile::tempdir().unwrap();
        let exe = touch(d.path(), "tool.exe");
        let cmd = touch(d.path(), "tool.cmd");
        touch(d.path(), "tool.ps1");
        let p = join(&[d.path()]);
        assert_eq!(
            which_in("tool", &p, Some(".COM;.EXE;.BAT;.CMD")),
            Some(exe.clone())
        );
        assert_eq!(which_in("tool", &p, Some(".cmd;.exe")), Some(cmd.clone()));
        // `.ps1` na PATHEXT não conta: não roda direto.
        assert_eq!(which_in("tool", &p, Some(".PS1;.CMD")), Some(cmd));
        // Sem PATHEXT: padrão do Windows (.EXE antes de .CMD).
        assert_eq!(which_in("tool", &p, None), Some(exe.clone()));
        // Nome com extensão é procurado como veio.
        assert_eq!(which_in("tool.exe", &p, Some(".CMD")), Some(exe));
    }

    #[cfg(not(windows))]
    #[test]
    fn which_takes_first_in_path_unix() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let fb = touch(b.path(), "tool");
        assert_eq!(
            which_in("tool", &join(&[a.path(), b.path()]), None),
            Some(fb)
        );
        let fa = touch(a.path(), "tool");
        assert_eq!(
            which_in("tool", &join(&[a.path(), b.path()]), Some(".EXE")),
            Some(fa)
        );
    }

    #[test]
    fn subagent_events_json_is_stable() {
        let start = AgentEvent::SubagentStart {
            id: "toolu_1".into(),
            parent: None,
            description: "Listar".into(),
            subagent_type: "general-purpose".into(),
            prompt: "liste".into(),
        };
        assert_eq!(
            serde_json::to_string(&start).unwrap(),
            r#"{"SubagentStart":{"id":"toolu_1","parent":null,"description":"Listar","subagent_type":"general-purpose","prompt":"liste"}}"#
        );
        let end = AgentEvent::SubagentEnd {
            id: "toolu_1".into(),
            ok: true,
            result: "a".into(),
        };
        assert_eq!(
            serde_json::to_string(&end).unwrap(),
            r#"{"SubagentEnd":{"id":"toolu_1","ok":true,"result":"a"}}"#
        );
        let sc = AgentEvent::Text("oi".into()).scoped(Some("toolu_1"));
        let js = r#"{"Scoped":{"subagent":"toolu_1","event":{"Text":"oi"}}}"#;
        assert_eq!(serde_json::to_string(&sc).unwrap(), js);
        assert_eq!(serde_json::from_str::<AgentEvent>(js).unwrap(), sc);
        assert_eq!(sc.kind(), "Text");
        assert_eq!(sc.subagent_id(), Some("toolu_1"));
        assert_eq!(sc.inner(), &AgentEvent::Text("oi".into()));
        // Variantes antigas não mudam; Start/End não são envolvidos.
        assert_eq!(
            serde_json::to_string(&AgentEvent::Text("oi".into())).unwrap(),
            r#"{"Text":"oi"}"#
        );
        assert_eq!(
            AgentEvent::Text("x".into()).scoped(None),
            AgentEvent::Text("x".into())
        );
        assert_eq!(end.clone().scoped(Some("p")), end);
        let info = subagents_of(&[start, sc, end]);
        assert_eq!(info.len(), 1);
        assert!(info[0].done && info[0].ok == Some(true) && info[0].result.as_deref() == Some("a"));
    }

    #[test]
    fn model_names_are_checked() {
        for ok in [
            "opus",
            "opus[1m]",
            "claude-fable-5-2[1m]",
            "openai/gpt-6-luna",
            "provedor/modelo#variante",
        ] {
            assert!(valid_model_name(ok), "{ok}");
        }
        for bad in ["", "--dangerously", "a b", "a\nb", "x;y", "a\"b"] {
            assert!(!valid_model_name(bad), "{bad}");
        }
        let sw = AgentEvent::ProviderSwitch {
            from: "claude".into(),
            to: "opencode".into(),
        };
        assert_eq!(
            serde_json::to_string(&sw).unwrap(),
            r#"{"ProviderSwitch":{"from":"claude","to":"opencode"}}"#
        );
        assert_eq!(sw.kind(), "ProviderSwitch");
    }

    #[test]
    fn strips_ansi() {
        assert_eq!(strip_ansi("\u{1b}[1;32mok\u{1b}[0m x"), "ok x");
    }
}
