//! Orquestrador de tarefas de agentes: sem limite de concorrência (toda
//! conversa começa o turno na hora),
//! modo de trabalho por tarefa (git worktree isolado ou direto na pasta do
//! projeto), sessões conversacionais (vários turnos), modelo e provedor
//! trocáveis por tarefa, eventos via broadcast e persistência opcional em SQLite.

use super::provider::{
    subagents_of, valid_model_name, AgentEvent, AgentProvider, CommandSpec, SubagentInfo, TurnEnd,
    TurnOptions,
};
use crate::db::Db;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::{broadcast, mpsc, Notify};

pub type TaskId = u64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TaskState {
    /// Só de transição: a tarefa foi criada e o turno ainda não começou. Desde
    /// que o limite de concorrência saiu, ninguém fica aqui esperando — mas o
    /// histórico gravado no SQLite ainda tem tarefas com este valor.
    Queued,
    Running,
    Completed,
    Failed(String),
    Cancelled,
    Applied,
    Discarded,
}

impl TaskState {
    pub fn is_active(&self) -> bool {
        matches!(self, TaskState::Queued | TaskState::Running)
    }
    fn to_db(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
    fn from_db(s: &str) -> TaskState {
        serde_json::from_str(s).unwrap_or_else(|_| match s {
            "Queued" => TaskState::Queued,
            "Running" => TaskState::Running,
            "Completed" => TaskState::Completed,
            "Cancelled" => TaskState::Cancelled,
            "Applied" => TaskState::Applied,
            "Discarded" => TaskState::Discarded,
            o => TaskState::Failed(o.to_string()),
        })
    }
}

/// Onde o agente de uma tarefa trabalha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WorkMode {
    /// Numa cópia do projeto (git worktree próprio): as alterações são revisadas
    /// e aplicadas depois. Só enxerga o que está versionado.
    #[default]
    Isolated,
    /// Na própria pasta do projeto: enxerga tudo e as alterações valem na hora.
    Direct,
}

impl WorkMode {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkMode::Isolated => "Isolated",
            WorkMode::Direct => "Direct",
        }
    }
    pub fn parse(s: &str) -> Option<WorkMode> {
        match s {
            "Isolated" => Some(WorkMode::Isolated),
            "Direct" => Some(WorkMode::Direct),
            _ => None,
        }
    }
}

/// O que fica guardado de um provedor que já atendeu a tarefa, para voltar a ele.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderState {
    /// Sessão da CLI desse provedor (retomada com `--resume`/`--session`).
    pub session: Option<String>,
    pub model: Option<String>,
}

/// Escolhas de uma tarefa nova.
#[derive(Debug, Clone, Default)]
pub struct SubmitOptions {
    /// Modelo (None = padrão da CLI).
    pub model: Option<String>,
    /// Modo de trabalho (None = o padrão configurado para o projeto).
    pub mode: Option<WorkMode>,
    /// Acesso desde o primeiro turno (Planejar / normal / Bypass).
    pub access: crate::permissions::AccessMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub project: PathBuf,
    pub provider: String,
    pub prompt: String,
    pub state: TaskState,
    /// Diretório onde o agente roda (o worktree, ou o próprio projeto no modo direto).
    pub workdir: Option<PathBuf>,
    /// Sessão da CLI (claude: `session_id`; opencode: `sessionID`), para `reply`.
    pub session_id: Option<String>,
    /// Número de turnos da conversa (1 = só o prompt inicial). Um comando de barra
    /// que a própria CLI resolve, sem chamar modelo, não conta.
    pub turns: u32,
    /// Modelo dos próximos turnos (None = padrão da CLI).
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub mode: WorkMode,
    /// Houve troca de provedor: o próximo turno leva o resumo da conversa.
    #[serde(default)]
    pub handoff: bool,
    /// Ocupação da janela de contexto no último pedido do agente principal.
    #[serde(default)]
    pub context: Option<crate::agents::context::ContextUsage>,
    /// Modo de acesso da conversa (Planejar / normal / Bypass), persistido.
    #[serde(default)]
    pub access: crate::permissions::AccessMode,
    /// Sessão arquivada: some da lista de sessões até o usuário pedir para ver as arquivadas.
    #[serde(default)]
    pub archived: bool,
    /// Id da tarefa da qual esta é um ramo (`Orchestrator::fork`); None nas conversas originais.
    #[serde(default)]
    pub fork_of: Option<u64>,
    /// Sessão e modelo dos provedores que já atenderam a tarefa (por id).
    #[serde(skip)]
    pub others: HashMap<String, ProviderState>,
    /// Título da sessão. `None` = sem título próprio: a interface mostra a
    /// primeira linha do primeiro pedido, como sempre fez.
    #[serde(default)]
    pub title: Option<String>,
    /// O título veio do titler. Só esse é reavaliado quando o assunto muda;
    /// o posto à mão nunca é trocado sozinho.
    #[serde(default)]
    pub title_auto: bool,
    /// Último título do titler, guardado quando o usuário põe um nome à mão:
    /// "Voltar ao nome automático" devolve este.
    #[serde(default)]
    pub titulo_automatico: Option<String>,
    /// Elenco do Enxame desta conversa. Vazio = conversa comum, e nada muda:
    /// o `--agents` não é passado e a CLI fica com os subagentes dela.
    #[serde(default)]
    pub elenco: Vec<crate::agents::elenco::Papel>,
}

/// Aviso de ambiente para o agente que roda numa cópia isolada. Uma linha só, sem
/// aspas nem caracteres especiais de shell: vai como argumento de linha de comando.
/// Como o agente faz uma pergunta com opções: no `-p` não há ferramenta de
/// pergunta, então o bloco `argus-ask` vira o cartão clicável no chat.
/// O claude nega `cd <pasta>` seguido de `git` no mesmo comando (proteção da
/// própria CLI, não da política do Argus): orienta o `git -C`.
/// Planejar: a escrita está negada e no `-p` não existe a ferramenta de sair do
/// modo plano; o agente termina com o plano em texto (a interface oferece executar).
pub const PLAN_NOTE: &str = "Modo Planejar: não altere nenhum arquivo e não tente escrever, editar nem chamar ferramenta de sair do modo plano. Leia o necessário e termine a resposta com o plano em passos curtos; o usuário decide executar.";
/// A segunda frase economiza contexto: Bash e Read eram as ferramentas que mais
/// inchavam a conversa. Texto fixo, como o resto do aviso (cache).
pub const SHELL_NOTE: &str = "Para rodar git em outra pasta use git -C pasta comando, sem encadear cd com git: a CLI nega essa combinação. \
Limite a saída dos comandos (head, tail, --quiet, git status -s, git log --oneline -n 20) e leia arquivos grandes por trechos (offset e limit) em vez de inteiros: tudo o que volta fica no contexto e encarece cada passo seguinte. \
Comandos e subagentes em segundo plano (run_in_background) seguem vivos entre turnos da mesma conversa, porque a CLI fica aberta; morrem se a conversa for cancelada, encerrada ou se o app fechar. Servidor que precisa continuar no ar mesmo assim deve ser iniciado como processo independente (no Windows, PowerShell Start-Process com -WindowStyle Hidden), e diga ao usuário o PID e como parar.";
/// Regras tiradas dos bloqueios reais do modo auto (relatório de 27/11/2026:
/// 12 bloqueios em 53 sessões, 9 deles corretos). Não é o classificador — é o
/// que o agente precisava saber para não bater nele. Cada frase corresponde a
/// um caso que aconteceu:
/// - apagar com variável/curinga (2 casos) e temporário em raiz de disco (1);
/// - `sleep` para esperar comando ou subagente (2);
/// - executar antes do "sim" do usuário (5, todos bloqueios corretos);
/// - abrir sessão/fork que o usuário tinha pedido (1 falso positivo, que some
///   quando o agente diz no turno que o pedido veio do usuário);
/// - `cd <pasta>; ...` negado inteiro (3 casos na trilha até 05/12/2026): o `cd`
///   está liberado, mas o classificador julga a linha toda, e o que vinha
///   depois era `pkill -f` ou heredoc gravando fora da pasta. Para o usuário,
///   o cartão começava por `cd` e parecia que o `cd` é que fora recusado.
///
/// Texto fixo, como o resto do aviso (cache).
pub const AUTO_NOTE: &str = "Arquivo temporário vai na pasta de rascunho da sessão, que é limpa sozinha; nunca crie temporário ou backup na raiz de um disco. \
Para apagar, use o caminho absoluto literal: comando de remoção com variável de ambiente ou curinga no alvo é bloqueado, porque não dá para conferir o que ele apagaria. \
Para esperar um comando ou subagente use execução em segundo plano e a notificação de término, nunca sleep. \
Antes de agir, junte numa pergunta só tudo o que depende de autorização do usuário; e no turno em que executar, cite o sim que recebeu. \
Quando o próprio usuário pediu a ação no turno (abrir uma sessão nova, um fork), diga isso na mensagem antes de executar. \
O shell já abre na pasta do projeto: não comece o comando com cd para ela, e para outra pasta use o caminho absoluto no próprio comando. \
Não junte na mesma linha leitura e ação que encerra processo ou grava fora da pasta (kill, pkill, heredoc para outro diretório): a linha é julgada inteira e cai junto; rode a ação sozinha.";
/// Pedido de visual: a skill `estilos-ui` (`crate::estilos_ui`) tem o roteiro e
/// o catálogo; o aviso garante que todo provedor saiba dela e da Prévia, mesmo
/// os que não carregam skill do Claude Code. Texto fixo (cache).
pub const DESIGN_NOTE: &str = "Em briefing com interface, tela nova, redesign ou tema: siga a skill estilos-ui (SKILL.md e catalogo.md em .claude/skills/estilos-ui na pasta do usuário), que pergunta o estilo de UI antes de desenhar. \
Mockups vão em .argus/mockups/<tela>.html, arquivo único sem recurso externo, e a aba Prévia do Argus mostra ao usuário; implemente só depois que ele escolher.";
pub const ASK_NOTE: &str = "Quando precisar que o usuário escolha entre opções antes de continuar, termine a resposta com um bloco de código de linguagem argus-ask contendo um objeto JSON com a chave questions: uma lista de perguntas, cada uma com header (rótulo curto), question (a pergunta completa), multiSelect (true ou false) e options (de 2 a 4, cada uma com label e description). Pare logo depois do bloco: a interface mostra as opções e a escolha volta como a próxima mensagem. Pergunta aberta vai em texto normal.";

/// Comandos com `sudo`/administrador: o agente não roda (`sudo` está na lista de
/// nocivos e não há quem digite a senha num turno sem terminal). Ele escreve o
/// comando num bloco ```argus-sudo, que a interface transforma num cartão para o
/// usuário abrir no terminal integrado (`SudoCard.tsx`).
pub const SUDO_NOTE: &str = "Comando que precisa de sudo, su ou administrador (instalar pacote do sistema, mexer em serviço, partição ou arquivo de /etc) você não roda nem tenta contornar: \
escreva-o completo, com o sudo na frente, num bloco de código de linguagem argus-sudo, um comando por linha, e diga em uma frase o que ele faz. \
A interface mostra um cartão para o usuário rodar no terminal; depois que ele avisar, confira o resultado com comandos de leitura.";

/// Aviso de sistema completo: isolamento (se for o caso), preferências e memória
/// (`crate::memory::note`) e o aviso de perguntas com opções. Só depende do modo e
/// de caminhos, então não muda entre turnos.
/// Resposta final curta e didática, ligada por conversa ("Resumir a resposta").
///
/// É instrução, e não reescrita do texto pronto: pedir ao agente que já escreva
/// assim não custa chamada nenhuma, não atrasa o turno, vale para todos os
/// provedores e — o que mais importa — não mexe em número, caminho de arquivo
/// nem comando, que é justamente o que uma reescrita posterior erraria.
///
/// Texto fixo, como o resto do aviso (cache).
pub const BRIEF_NOTE: &str = "Responda no fim do turno em no máximo seis linhas, escrevendo para quem não acompanhou o passo a passo: \
o que mudou, por que, e o que a pessoa precisa fazer ou decidir agora. \
Comece pelo resultado, não pela narrativa do que você tentou. \
Não repita o que já aparece nos passos do turno, não liste arquivo por arquivo e não descreva o que não mudou. \
Número, caminho de arquivo, comando e mensagem de erro vão literais, sem encurtar — é o resto que encurta. \
Se não couber em seis linhas, corte conteúdo em vez de espremer as frases.";

pub fn compose_note(mode: WorkMode, project: &Path, memory: Option<&str>, brief: bool) -> String {
    let mut parts = vec![];
    if mode == WorkMode::Isolated {
        parts.push(isolation_note(project));
    }
    if let Some(m) = memory.filter(|m| !m.is_empty()) {
        parts.push(m.to_string());
    }
    parts.push(ASK_NOTE.to_string());
    parts.push(SUDO_NOTE.to_string());
    parts.push(SHELL_NOTE.to_string());
    parts.push(AUTO_NOTE.to_string());
    parts.push(DESIGN_NOTE.to_string());
    if brief {
        parts.push(BRIEF_NOTE.to_string());
    }
    parts.join(" ")
}

pub fn isolation_note(project: &Path) -> String {
    let name = project
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!(
        "Você está trabalhando numa cópia isolada (git worktree) do projeto {name}, cuja pasta original é {}. \
         Esta cópia só tem os arquivos versionados no git: pastas e arquivos não versionados ou ignorados da pasta original \
         (por exemplo .env, dados locais e pastas fora do git) e alterações ainda não commitadas não existem aqui. \
         Se o pedido depender de algo assim, diga isso em uma frase logo no começo da resposta, sem gastar passos procurando, \
         e não leia nem edite a pasta original.",
        project.display()
    )
}

#[derive(Debug, Clone)]
pub enum OrchestratorEvent {
    StateChanged {
        task: TaskId,
        state: TaskState,
    },
    Agent {
        task: TaskId,
        event: AgentEvent,
    },
    Stderr {
        task: TaskId,
        line: String,
    },
    /// Progresso do modo auto-work (ver `crate::autowork`).
    AutoWork(crate::autowork::AutoWorkEvent),
    /// A tarefa foi excluída (ver `Orchestrator::delete`): some das listas.
    Removed {
        task: TaskId,
    },
    /// Alguém mexeu num arquivo (ver [`crate::mural`]). `conflicts` são as
    /// anotações de outras tarefas no mesmo arquivo — vazio no caso comum.
    Mural {
        claim: crate::mural::Claim,
        conflicts: Vec<crate::mural::Claim>,
    },
}

/// Maior título de sessão aceito. Mesmo teto que a interface já usava ao cortar
/// a primeira linha do pedido, para a aba não mudar de largura ao renomear.
pub const TITLE_MAX: usize = 80;

/// Chave e padrão do limite de compactação automática (ver `autocompact_limit`).
const AUTOCOMPACT_KEY: &str = "autocompact_tokens";
/// 100 mil tokens: resume antes que chamadas de ferramenta releiam um histórico
/// grande e caro.
pub const AUTOCOMPACT_DEFAULT: u64 = 100_000;
/// Vida do cache de prompt usada pelo claude (cache de 1 hora): depois de uma
/// pausa maior que isso o próximo pedido regrava o contexto inteiro como escrita
/// de cache (2x o preço da entrada), então compactar antes sai mais barato.
pub const CACHE_TTL_SECS: i64 = 60 * 60;
/// Contexto mínimo para compactar depois de uma pausa maior que `CACHE_TTL_SECS`:
/// abaixo disso regravar o contexto custa menos que o resumo.
pub const IDLE_COMPACT_MIN: u64 = 60_000;
/// Intervalo mínimo entre conferências automáticas da caracterização na mesma
/// pasta de trabalho (segundos): o comando de teste roda depois de cada turno
/// que mexe em arquivo e o resultado se repete. O botão "Conferir de novo" e a
/// conferência que ficou pendente de um turno interrompido não esperam.
const CARAC_MIN_INTERVALO_S: u64 = 30 * 60;

/// Por que compactar antes do turno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactReason {
    /// O contexto passou do limite configurado.
    Size,
    /// A conversa ficou parada mais que a vida do cache e o contexto é grande:
    /// o próximo turno regravaria tudo de qualquer jeito.
    Idle,
}

impl CompactReason {
    /// Nome curto que vai para a tela no [`AgentEvent::Compacting`].
    pub fn id(self) -> &'static str {
        match self {
            CompactReason::Size => "size",
            CompactReason::Idle => "idle",
        }
    }
}

/// Chave de preferência onde fica o último limite de uso de uma janela.
///
/// Escrita e leitura moram juntas de propósito: já aconteceu duas vezes de o
/// formato gravado e o esperado pela interface se separarem em silêncio (o
/// invólucro `{"RateLimit": …}` e, depois, a chave fixa `ratelimit.claude.*`).
pub fn rate_limit_key(provider: &str, window: &str) -> String {
    format!("ratelimit.{provider}.{window}")
}

/// Limites que ainda valem, a partir das preferências lidas com o prefixo
/// `ratelimit.`. `now` em segundos desde 1970.
///
/// Descarta o que não dá para mostrar com honestidade: valor ilegível, sem
/// janela, ou de um ciclo cujo horário de reinício já passou (o número é de um
/// período vencido). Desembrulha o formato antigo, que guardava o evento
/// inteiro. Devolve o conteúdo, que é o que a interface consome.
pub fn live_rate_limits<I>(rows: I, now: u64) -> Vec<serde_json::Value>
where
    I: IntoIterator<Item = (String, String)>,
{
    live_rate_limit_rows(rows, now)
        .into_iter()
        .map(|(_, v)| v)
        .collect()
}

/// Qual `utilization` guardar quando um `rate_limit_event` chega.
///
/// A CLI do claude só manda o número depois de passar de 90%: nos turnos
/// normais o evento vem sem ele. Guardar esse `null` por cima apagava o último
/// valor bom, e a bolinha, que descarta janela sem percentual, voltava a ficar
/// vazia no turno seguinte ao aviso de 99%.
///
/// O valor antigo só sobrevive **dentro do mesmo ciclo** (mesmo `resets_at`).
/// Ciclo novo começa do zero: repetir ali o percentual do anterior seria
/// afirmar um consumo que ninguém mediu.
fn manter_utilization(
    novo: Option<f64>,
    resets_at: Option<u64>,
    anterior: Option<&str>,
) -> Option<f64> {
    if novo.is_some() {
        return novo;
    }
    let v: serde_json::Value = serde_json::from_str(anterior?).ok()?;
    let v = v.get("RateLimit").cloned().unwrap_or(v);
    if v.get("resets_at").and_then(serde_json::Value::as_u64) != resets_at {
        return None;
    }
    v.get("utilization").and_then(serde_json::Value::as_f64)
}

/// Como [`live_rate_limits`], mas devolvendo também o provedor que gravou cada
/// janela (a primeira parte da chave depois de `ratelimit.`).
pub fn live_rate_limit_rows<I>(rows: I, now: u64) -> Vec<(String, serde_json::Value)>
where
    I: IntoIterator<Item = (String, String)>,
{
    let mut out = Vec::new();
    for (k, s) in rows {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) else {
            continue;
        };
        let v = v.get("RateLimit").cloned().unwrap_or(v);
        if v.get("window").and_then(|w| w.as_str()).is_none() {
            continue;
        }
        if v.get("resets_at")
            .and_then(|r| r.as_u64())
            .is_some_and(|r| r <= now)
        {
            continue;
        }
        // Chave sem provedor (`ratelimit.x`) não é de ninguém: a interface
        // mostraria uma janela sem dono.
        let Some(provider) = k
            .strip_prefix("ratelimit.")
            .and_then(|rest| rest.split_once('.'))
            .map(|(p, _)| p.to_string())
            .filter(|p| !p.is_empty())
        else {
            continue;
        };
        out.push((provider, v));
    }
    out
}

/// Provedores cuja própria CLI já informou uma janela de uso **exibível**.
///
/// Para esses não cabe estimativa local: a conta já disse a fração usada e a hora do reinício, e duas
/// barras para a mesma cota — uma certa e uma chutada — só confundem.
///
/// Exibível quer dizer com `utilization` numérico. A CLI do claude manda
/// janela viva com `utilization: null` (visto na janela em 27/11/2026, no
/// `five_hour`), e a interface não mostra linha sem percentual. Exigir só
/// "janela viva" fazia o provedor sumir do anel: a estimativa saía e a linha da
/// conta não entrava. Enquanto a conta não disser a fração, a estimativa fica.
pub fn providers_with_live_limits<I>(rows: I, now: u64) -> std::collections::BTreeSet<String>
where
    I: IntoIterator<Item = (String, String)>,
{
    live_rate_limit_rows(rows, now)
        .into_iter()
        .filter(|(p, v)| !p.is_empty() && v.get("utilization").and_then(|u| u.as_f64()).is_some())
        .map(|(p, _)| p)
        .collect()
}

/// Decide a compactação antes do turno. `context` = tokens do último pedido;
/// `limit` = limite configurado (0 desliga os dois gatilhos); `idle_secs` =
/// segundos desde a última atividade da conversa.
pub fn compact_reason(
    context: Option<u64>,
    limit: u64,
    idle_secs: Option<i64>,
) -> Option<CompactReason> {
    let used = context?;
    if limit == 0 {
        return None;
    }
    if used >= limit {
        return Some(CompactReason::Size);
    }
    if used >= IDLE_COMPACT_MIN.min(limit) && idle_secs.is_some_and(|s| s > CACHE_TTL_SECS) {
        return Some(CompactReason::Idle);
    }
    None
}

/// O que fazer com a compactação antes do turno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compactar {
    /// Compactar agora, pelo motivo dado.
    Agora(CompactReason),
    /// Adiar para o próximo turno: há trabalho vivo que a compactação mataria,
    /// porque ela descarta o host e mata a árvore. `tarefas` conta o segundo
    /// plano e `em_voo` as chamadas do turno principal sem resultado; pelo
    /// menos um dos dois é maior que zero.
    Adiar {
        motivo: CompactReason,
        tarefas: usize,
        em_voo: usize,
    },
    Nao,
}

/// Junta os fatores da decisão. Vive fora do fluxo do turno porque lá era um
/// `if let` de vários campos dentro de um `tokio::spawn`, impossível de testar
/// sem subir CLI — e justamente o caso que importa (adiar com trabalho vivo)
/// ficava sem teste. Nenhum log real tem compactação e tarefa de fundo juntas
/// (27 logs com uma, 5 com a outra, interseção vazia em 2026-12-01); o que os
/// logs mostram é o outro caso, `em_voo`: a compactação de 10:51 de 01/12/2026
/// pegou uma chamada do turno principal sem resultado.
pub fn decide_compactar(
    motivo: Option<CompactReason>,
    provedor: &str,
    subagentes_soltos: usize,
    em_voo: usize,
) -> Compactar {
    match motivo {
        // Só o claude tem `/compact` no `-p`.
        Some(m) if provedor == "claude" => match (subagentes_soltos, em_voo) {
            (0, 0) => Compactar::Agora(m),
            (t, v) => Compactar::Adiar {
                motivo: m,
                tarefas: t,
                em_voo: v,
            },
        },
        _ => Compactar::Nao,
    }
}

fn decide_compactar_com_trabalho(
    motivo: Option<CompactReason>,
    provedor: &str,
    trabalho: &BackgroundWork,
    em_voo: usize,
) -> Compactar {
    decide_compactar(motivo, provedor, trabalho.detached.len(), em_voo)
}

/// Trabalho em segundo plano de uma conversa. `listed` é o último tamanho da
/// lista que a CLI informou; `detached` são os subagentes soltos que ainda não
/// voltaram. As duas fontes se somam porque contam coisas diferentes: shell em
/// segundo plano na primeira, subagentes na segunda.
#[derive(Debug, Default, Clone)]
struct BackgroundWork {
    listed: usize,
    /// Ids dos subagentes soltos, não uma contagem: o `SubagentEnd` de um
    /// subagente comum (que nunca foi solto) não pode descontar um solto.
    detached: std::collections::HashSet<String>,
}

impl BackgroundWork {
    fn total(&self) -> usize {
        self.listed + self.detached.len()
    }
}

/// Por quantos dias um trabalho em segundo plano já terminado fica consultável,
/// quando o usuário não escolheu outro prazo.
pub const HISTORICO_BG_DIAS: i64 = 7;
/// Configuração do prazo, em dias. `0` guarda tudo.
pub const HISTORICO_BG_KEY: &str = "bg.historico_dias";
/// Teto do prazo: um ano. Acima disso o número vira "guardar tudo" de fato, e é
/// melhor dizer isso do que fingir uma limpeza que nunca corta nada.
pub const HISTORICO_BG_MAX: i64 = 365;

/// Prazo escolhido (dias), já validado. `None` = guardar tudo.
pub fn historico_bg_dias(db: &Db) -> Option<i64> {
    let bruto = db
        .get_setting(HISTORICO_BG_KEY)
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(HISTORICO_BG_DIAS);
    match bruto {
        d if d <= 0 => None,
        d => Some(d.min(HISTORICO_BG_MAX)),
    }
}

/// O fim do turno, no vocabulário da máquina de estados do turno.
///
/// `Applied` e `Discarded` são destino do worktree, não fim de turno: para o
/// painel o turno tinha terminado antes, e eles não voltam a mexer nele.
fn turno_de(st: &TaskState) -> super::segundo_plano::TurnState {
    use super::segundo_plano::TurnState as T;
    match st {
        TaskState::Queued => T::Queued,
        TaskState::Running => T::Running,
        TaskState::Completed => T::Completed,
        TaskState::Failed(_) => T::Failed,
        TaskState::Cancelled => T::Cancelled,
        TaskState::Applied | TaskState::Discarded => T::Completed,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum OrchestratorError {
    #[error("provedor desconhecido: {0}")]
    UnknownProvider(String),
    #[error("tarefa não encontrada: {0}")]
    UnknownTask(TaskId),
    #[error("tarefa sem worktree")]
    NoWorktree,
    #[error("tarefa sem sessão para continuar")]
    NoSession,
    #[error("tarefa ainda em execução")]
    Busy,
    #[error("tarefa encerrada (aplicada ou descartada)")]
    Closed,
    #[error("modelo inválido: {0}")]
    InvalidModel(String),
    #[error("git falhou: {0}")]
    Git(String),
    /// Caminho vindo da tela recusado antes de chegar ao git.
    #[error("caminho inválido: {0}")]
    CaminhoInvalido(String),
    #[error("banco de dados: {0}")]
    Db(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

struct Inner {
    providers: HashMap<String, Arc<dyn AgentProvider>>,
    tasks: Mutex<HashMap<TaskId, Task>>,
    cancels: Mutex<HashMap<TaskId, Arc<Notify>>>,
    /// Um processo da CLI vivo por conversa, quando o provedor aceita
    /// (`host_command`). Fora isso o turno continua com spawn por turno.
    hosts: Mutex<HashMap<TaskId, Arc<Mutex<AgentHost>>>>,
    /// Todo pid de host já aberto por conversa. O mapa `hosts` perde a entrada
    /// em vários caminhos (troca de opções, erro de escrita, descarte), e um
    /// deles deixava a CLI viva depois do fim do turno. Aqui nada se perde:
    /// `discard_host` varre esta lista e mata o que ainda estiver de pé.
    host_pids: Mutex<HashMap<TaskId, Vec<u32>>>,
    /// Processo ACP vivo por conversa (provedor `opencode-acp`).
    acp_hosts: Mutex<HashMap<TaskId, Arc<tokio::sync::Mutex<super::acp::AcpHost>>>>,
    /// Pid do host ACP, para encerrar sem precisar de `blocking_lock`.
    acp_pids: Mutex<HashMap<TaskId, u32>>,
    /// Perguntas ACP em aberto, para responder sem criar turno novo.
    acp_asks: Mutex<HashMap<TaskId, Vec<super::acp::Ask>>>,
    /// Conversas ACP cujo host deve ficar vivo depois de um cancelamento confirmado.
    acp_keep: Mutex<std::collections::HashSet<TaskId>>,
    /// Trabalho em segundo plano vivo por conversa. Duas fontes, porque nenhuma
    /// sozinha cobre tudo: a lista corrente da CLI (`background_tasks_changed`,
    /// que vê shell em segundo plano) e os subagentes soltos (`SubagentDetached`,
    /// que a lista não traz). Matar a CLI com isto acima de zero é jogar fora
    /// trabalho que o usuário não sabe que estava andando.
    bg_live: Mutex<HashMap<TaskId, BackgroundWork>>,
    /// Os três ciclos de vida separados (turno, trabalho em segundo plano e
    /// processo da conversa). O `state` da tarefa continua sendo o que a lista
    /// de sessões mostra; o painel é quem sabe que o turno acabou **e** o
    /// subagente continua vivo, coisa que um campo só nunca conseguiu dizer.
    painel: super::segundo_plano::Painel,
    /// Chamadas de ferramenta do turno principal ainda sem resultado, por
    /// conversa. O `bg_live` não as enxerga: um `Bash` longo em primeiro plano
    /// nunca entra na lista de segundo plano nem é subagente solto, e mesmo
    /// assim morre quando a árvore da CLI é morta. Um turno pode acabar com
    /// isto acima de zero (interrupção, ferramenta que não devolveu), e aí a
    /// compactação do turno seguinte mataria o comando no meio.
    tool_voo: Mutex<HashMap<TaskId, usize>>,
    /// Compactação em andamento, com o motivo. O `Compacting` só vai ao vivo:
    /// quem abre a conversa no meio dela pergunta aqui, senão via o silêncio
    /// como "N min sem resposta".
    compacting: Mutex<HashMap<TaskId, String>>,
    /// Conversas com um "!comando" rodando. O estado da tarefa não muda (não é
    /// turno do agente), mas um pedido ou outro "!" no meio pareariam a saída
    /// com o bloco errado; então os dois esperam este acabar.
    shell_voo: Mutex<std::collections::HashSet<TaskId>>,
    /// Como o turno em andamento está terminando, para o `tarefa.terminou` da
    /// trilha: `Completed` só diz que o processo acabou, não se o agente
    /// concluiu, parou com erro (`error_max_turns`, `is_error`) ou foi barrado.
    fim_turno: Mutex<HashMap<TaskId, FimTurno>>,
    /// Conferência de caracterização rodando, por conversa (para interromper:
    /// soltar a tarefa encerra o comando e o que ele abriu).
    /// A geração identifica a conferência: a que foi interrompida (ou trocada
    /// por outra) não grava recado nem cartão quando termina.
    carac_voo: Mutex<HashMap<TaskId, (u64, tokio::task::AbortHandle)>>,
    /// Próxima geração de conferência (ver `carac_voo`).
    carac_geracao: AtomicU64,
    /// Resultado da última conferência que precisa ir com o próximo pedido.
    carac_recado: Mutex<HashMap<TaskId, String>>,
    /// Pedido de ativar já mostrado, por conversa, com a digital do registro:
    /// não repete a cada turno, mas repete se o comando mudou.
    carac_pedida: Mutex<HashMap<TaskId, String>>,
    /// Conferência interrompida por pedido novo: roda no fim do turno seguinte
    /// mesmo que ele não mexa em arquivo.
    carac_pendente: Mutex<std::collections::HashSet<TaskId>>,
    /// Última conferência da caracterização que valeu, por pasta de trabalho
    /// (segundos Unix): segura as automáticas dentro de `CARAC_MIN_INTERVALO_S`.
    carac_ultima: Mutex<HashMap<PathBuf, u64>>,
    tx: broadcast::Sender<OrchestratorEvent>,
    next_id: AtomicU64,
    db: Option<Arc<Db>>,
}

/// Configuração que fixa um host. Se qualquer campo mudar entre turnos, o
/// processo é descartado e o próximo abre outro com as novas opções: cwd,
/// sessão, modelo, esforço, limites e permissões são de inicialização da CLI.
#[derive(Debug, Clone, PartialEq)]
struct HostKey {
    provider: String,
    workdir: PathBuf,
    session: Option<String>,
    opts: TurnOptions,
    /// Listas de comandos liberados e negados e o modo de permissão, como
    /// saíram na linha de comando. A CLI só as lê ao abrir: sem isto, um
    /// comando liberado com a conversa aberta nunca chegava a ela.
    perms: Vec<String>,
}

/// Aviso do chat quando o ponto de retorno ficou sem parte dos arquivos novos.
/// Diz onde eles estão: quase sempre é uma pasta de build fora do `.gitignore`,
/// e pô-la lá resolve a demora e o aviso de uma vez.
fn aviso_retrato_parcial(p: &crate::checkpoints::Pulados) -> String {
    let mb = format!("{:.1}", p.bytes as f64 / (1024.0 * 1024.0)).replace('.', ",");
    let onde: Vec<&str> = p.prefixos.iter().take(3).map(String::as_str).collect();
    let mais = if p.prefixos.len() > 3 {
        format!(" e mais {}", p.prefixos.len() - 3)
    } else {
        String::new()
    };
    let plural = if p.arquivos == 1 {
        "arquivo novo ficou"
    } else {
        "arquivos novos ficaram"
    };
    format!(
        "Ponto de retorno parcial: {} {plural} de fora ({mb} MB), em {}{mais}. Desfazer este pedido não mexe neles. Se for build ou cache, ponha no .gitignore.",
        int_pt(p.arquivos as u64),
        onde.join(", "),
    )
}

/// Inteiro com ponto de milhar, como o `formatIntPt` da interface.
fn int_pt(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// Argumentos de permissão de uma linha de comando: `--allowedTools`,
/// `--disallowedTools`, `--permission-mode` e `--settings` (onde as listas vão
/// quando a linha ficaria longa demais; o nome do arquivo muda com o conteúdo),
/// cada um com os valores que o seguem até a próxima opção. O resto (`--resume`, `--add-dir`) fica de fora:
/// muda entre turnos sem que o processo precise ser trocado.
/// Modo que o host vivo recebe por `set_permission_mode` quando o acesso da
/// conversa muda no meio do caminho. Segue o que o spawn passaria
/// (`claude.rs` + `permissions::apply`), não os nomes da CLI ao pé da letra:
/// - Planejar: `default` (escrita passa pelo cartão de permissão). O `plan` da
///   CLI troca o modelo escolhido por conta própria, por isso o spawn também não o usa;
/// - Normal: `acceptEdits`, ou `auto` se o host já abriu em `auto` (modo Auto
///   do projeto com modelo que tem classificador);
/// - Bypass: `bypassPermissions`.
fn live_permission_mode(
    access: crate::permissions::AccessMode,
    spawned: &[String],
) -> &'static str {
    use crate::permissions::AccessMode;
    match access {
        AccessMode::Plan => "default",
        AccessMode::Bypass => "bypassPermissions",
        AccessMode::Normal => {
            let auto = spawned
                .windows(2)
                .any(|w| w[0] == "--permission-mode" && w[1] == "auto");
            if auto {
                "auto"
            } else {
                "acceptEdits"
            }
        }
    }
}

fn permission_args(args: &[String]) -> Vec<String> {
    const FLAGS: [&str; 4] = [
        "--allowedTools",
        "--disallowedTools",
        "--permission-mode",
        "--settings",
    ];
    let mut out = Vec::new();
    let mut inside = false;
    for a in args {
        if a.starts_with("--") {
            inside = FLAGS.contains(&a.as_str());
        }
        if inside {
            out.push(a.clone());
        }
    }
    out
}

impl HostKey {
    /// O host que abriu a conversa (`session: None`) é válido para os turnos
    /// seguintes dela, quando a tarefa já sabe o `session_id` que ele criou.
    /// Um host que retomou uma sessão só serve para aquela sessão.
    fn matches(&self, pedido: &HostKey) -> bool {
        self.provider == pedido.provider
            && self.workdir == pedido.workdir
            && self.opts == pedido.opts
            && self.perms == pedido.perms
            && match (&self.session, &pedido.session) {
                (None, _) => true,
                (Some(actual), Some(wanted)) => actual == wanted,
                (Some(_), None) => false,
            }
    }
}

/// Uma linha da saída do host. `Eof` avisa que a CLI saiu: sem ele, um turno
/// esperando `result` ficaria preso para sempre se o processo morresse.
enum HostLine {
    Line(String),
    Eof,
}

#[derive(Debug, Clone)]
struct PendingPermission {
    input: serde_json::Value,
    tool: String,
}

/// Processo da CLI mantido vivo entre turnos de uma conversa.
struct AgentHost {
    child: Child,
    /// `tokio::Mutex` para a escrita poder esperar sem prender o `MutexGuard`
    /// numa future enviada entre threads.
    stdin: Arc<tokio::sync::Mutex<ChildStdin>>,
    /// O leitor de stdout roda sempre (pipe cheio trava a CLI). Um turno pega o
    /// receiver e devolve ao terminar: a conversa só roda um turno por vez.
    lines: Mutex<Option<mpsc::UnboundedReceiver<HostLine>>>,
    key: HostKey,
    /// A CLI já mandou `command_lifecycle` neste processo? Quando sim, um
    /// `result` sem confirmação do comando atual é trabalho de segundo plano e
    /// não pode fechar o turno. CLI antiga sem esse campo mantém o fallback.
    ack_capable: bool,
    /// Cancelamento confirmado pela CLI (lifecycle `cancelled` do comando ou
    /// `result` correlacionado): o turno parou, mas a conversa continua no host.
    /// `finish` consulta e limpa este sinal antes de descartar o processo.
    keep_on_cancel: bool,
    /// Arquivo onde as leituras de stdout/stderr escrevem. O host sobrevive aos
    /// turnos, mas as linhas pertencem ao turno que as lê: este ponteiro é trocado
    /// no começo de cada turno, senão tudo caía no log do primeiro.
    log: Arc<Mutex<crate::agentlog::TurnLog>>,
    /// Vigia da conversa parada: entre um turno e outro é ele que segura o
    /// leitor de stdout. Sem isso, o que a CLI faz sozinha (acordar com o fim
    /// de um comando em segundo plano, trabalhar e responder) ficava no canal
    /// até o próximo pedido do usuário, e a tela não mostrava nada.
    idle: Option<IdleWatch>,
    /// Pedidos de permissão (`can_use_tool`) aguardando resposta do usuário.
    permission_asks: HashMap<String, PendingPermission>,
    /// Pedidos de controle que o Argus mandou (`set_model`, `mcp_status`...)
    /// esperando o `control_response` com o mesmo `request_id`. O leitor do
    /// stdout entrega a resposta aqui e não a repassa ao turno.
    control_waiters: ControlWaiters,
}

/// Quem espera cada `control_response`, por `request_id`.
type ControlWaiters = Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<serde_json::Value>>>>;

/// `request_id` e corpo de um `control_response` (o objeto `response`), ou None.
fn control_response_of(line: &str) -> Option<(String, serde_json::Value)> {
    if !line.contains("\"control_response\"") {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v.get("type").and_then(|t| t.as_str()) != Some("control_response") {
        return None;
    }
    let r = v.get("response")?;
    let id = r.get("request_id").and_then(|t| t.as_str())?.to_string();
    Some((id, r.clone()))
}

/// Resposta de controle em texto: Ok com o corpo, Err com a mensagem da CLI.
fn control_outcome(r: &serde_json::Value) -> Result<serde_json::Value, String> {
    if r.get("subtype").and_then(|t| t.as_str()) == Some("error") {
        let msg = r
            .get("error")
            .and_then(|t| t.as_str())
            .unwrap_or("erro sem mensagem");
        return Err(msg.to_string());
    }
    Ok(r.get("response")
        .cloned()
        .unwrap_or(serde_json::Value::Null))
}

/// Leitor que o vigia ocioso devolve ao turno seguinte, com as linhas que
/// chegaram enquanto o turno do usuário ainda se preparava.
type HostReader = (mpsc::UnboundedReceiver<HostLine>, Vec<HostLine>);

/// Como pedir o leitor de volta ao vigia: `stop` avisa, `back` traz o leitor.
struct IdleWatch {
    stop: tokio::sync::oneshot::Sender<()>,
    back: tokio::sync::oneshot::Receiver<HostReader>,
}

/// Turno que a CLI abriu sozinha, com a conversa parada.
struct BgTurn {
    turn: i64,
    log: crate::agentlog::TurnLog,
    tracker: Box<dyn super::provider::TurnTracker>,
    guard: super::loop_guard::RepeatGuard,
    used: std::sync::atomic::AtomicBool,
    model: Option<String>,
    cancel: Arc<Notify>,
    /// Prazo depois do interrupt: sem `result` até lá, o host é descartado.
    cancel_deadline: Option<tokio::time::Instant>,
}

impl AgentHost {
    fn set_log(&self, log: crate::agentlog::TurnLog) {
        *self.log.lock().unwrap_or_else(|e| e.into_inner()) = log;
    }
}

/// Chave da preferência de um nível de git ("local" ou "remote") no banco.
fn perm_key(project: Option<&Path>) -> String {
    mode_key(project).replacen("work_mode", "perm_mode", 1)
}

fn git_key(project: Option<&Path>, level: &str) -> String {
    mode_key(project).replacen("work_mode", &format!("git_{level}"), 1)
}

/// Chave das preferências de modo de trabalho no banco (geral, ou de um projeto).
/// Minúsculas só no Windows, onde `C:\Dev` e `c:\dev` são a mesma pasta; no
/// Linux e no macOS `/Proj` e `/proj` são pastas diferentes.
fn mode_key(project: Option<&Path>) -> String {
    match project {
        Some(p) => {
            let c = p
                .to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_string();
            format!(
                "work_mode:{}",
                if cfg!(windows) { c.to_lowercase() } else { c }
            )
        }
        None => "work_mode".to_string(),
    }
}

/// A pasta com o nome todo em minúsculas é outra pasta de verdade (Linux:
/// `/x/Proj` e `/x/proj` lado a lado). No macOS, sem diferença de caixa no
/// disco, as duas levam à mesma pasta e a resposta é não.
fn outra_pasta_em_minusculas(project: &Path) -> bool {
    let minus = PathBuf::from(project.to_string_lossy().to_lowercase());
    if minus == project || !minus.exists() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(project), std::fs::metadata(&minus)) {
            (Ok(a), Ok(b)) => (a.dev(), a.ino()) != (b.dev(), b.ino()),
            _ => true,
        }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Até 10/12/2026 a chave por projeto era gravada toda em minúsculas também
/// fora do Windows. Migra uma vez a chave antiga para a nova, quando a antiga
/// não pode ser de outra pasta (`/x/proj` existindo ao lado de `/x/Proj`: aí a
/// antiga é dela e fica onde está). Depois da migração, leitura e gravação só
/// usam a chave nova.
fn migrar_pref(db: &Db, chave: &str, project: Option<&Path>) {
    let antiga = chave.to_lowercase();
    if antiga == chave || db.get_setting(chave).ok().flatten().is_some() {
        return;
    }
    let Some(p) = project else { return };
    if outra_pasta_em_minusculas(p) {
        return;
    }
    if let Ok(Some(v)) = db.get_setting(&antiga) {
        if db.set_setting(chave, Some(&v)).is_ok() {
            let _ = db.set_setting(&antiga, None);
        }
    }
}

/// Lê uma preferência por projeto (migrando a chave antiga, se for o caso).
fn ler_pref(db: &Db, chave: &str, project: Option<&Path>) -> Option<String> {
    migrar_pref(db, chave, project);
    db.get_setting(chave).ok().flatten()
}

/// Grava uma preferência por projeto. A migração vem antes: senão, "apagar"
/// (`None`) deixaria a chave antiga valendo por baixo na próxima leitura.
fn gravar_pref(
    db: &Db,
    chave: &str,
    project: Option<&Path>,
    valor: Option<&str>,
) -> rusqlite::Result<()> {
    migrar_pref(db, chave, project);
    db.set_setting(chave, valor)
}

#[derive(Clone)]
pub struct Orchestrator {
    inner: Arc<Inner>,
}

impl Orchestrator {
    pub fn new(providers: Vec<Arc<dyn AgentProvider>>) -> Self {
        Self::with_db(providers, None)
    }

    /// Como `new`, gravando tarefas/eventos/consumo em `db` e recarregando o
    /// histórico salvo. Tarefas que estavam rodando ao fechar viram `Failed`.
    pub fn with_db(providers: Vec<Arc<dyn AgentProvider>>, db: Option<Db>) -> Self {
        // Folga para o texto parcial (TextDelta) de várias conversas ao mesmo tempo.
        let (tx, _) = broadcast::channel(8192);
        let db = db.map(Arc::new);
        let mut tasks = HashMap::new();
        let mut next = 1u64;
        // Conversas que o banco dizia ativas. O processo delas morreu com o app
        // anterior: o painel não as herda como vivas (regra 10 da 4.7).
        let mut interrompidas: Vec<TaskId> = Vec::new();
        if let Some(db) = &db {
            match db.list_tasks() {
                Ok(recs) => {
                    for r in recs {
                        let id = r.id.max(0) as u64;
                        let mut state = TaskState::from_db(&r.state);
                        if state.is_active() {
                            state = TaskState::Failed("interrompida (app fechado)".into());
                            let _ = db.update_task_state(r.id, &state.to_db());
                            interrompidas.push(id);
                        }
                        next = next.max(id + 1);
                        tasks.insert(
                            id,
                            Task {
                                id,
                                project: r.project.into(),
                                provider: r.provider,
                                prompt: r.prompt,
                                state,
                                workdir: r.workdir.map(PathBuf::from),
                                session_id: r.session_id,
                                turns: 1,
                                model: r.model,
                                // Tarefas antigas (sem a coluna) rodaram todas em worktree.
                                mode: r
                                    .mode
                                    .as_deref()
                                    .and_then(WorkMode::parse)
                                    .unwrap_or_default(),
                                handoff: r.handoff,
                                context: r
                                    .context
                                    .as_deref()
                                    .and_then(|s| serde_json::from_str(s).ok()),
                                access: r
                                    .access
                                    .as_deref()
                                    .and_then(crate::permissions::AccessMode::parse)
                                    .unwrap_or_default(),
                                archived: r.archived,
                                fork_of: r.fork_of.map(|v| v as u64),
                                title: r.title.clone(),
                                title_auto: r.title_auto,
                                titulo_automatico: r.titulo_automatico.clone(),
                                // O elenco vive enquanto o app está aberto: um
                                // brief retomado depois de reiniciar seguraria
                                // terreno de subagente que não existe mais.
                                elenco: Vec::new(),
                                others: r
                                    .provider_state
                                    .as_deref()
                                    .and_then(|s| serde_json::from_str(s).ok())
                                    .unwrap_or_default(),
                            },
                        );
                    }
                }
                Err(e) => tracing::warn!("falha ao carregar histórico: {e}"),
            }
            // Ids de tarefas excluídas (e o consumo delas) nunca são reaproveitados.
            if let Ok(m) = db.max_task_id() {
                next = next.max(m.max(0) as u64 + 1);
            }
        }
        let o = Self {
            inner: Arc::new(Inner {
                providers: providers
                    .into_iter()
                    .map(|p| (p.id().to_string(), p))
                    .collect(),
                tasks: Mutex::new(tasks),
                cancels: Mutex::new(HashMap::new()),
                hosts: Mutex::new(HashMap::new()),
                host_pids: Mutex::new(HashMap::new()),
                acp_hosts: Mutex::new(HashMap::new()),
                acp_pids: Mutex::new(HashMap::new()),
                acp_asks: Mutex::new(HashMap::new()),
                acp_keep: Mutex::new(std::collections::HashSet::new()),
                bg_live: Mutex::new(HashMap::new()),
                painel: super::segundo_plano::Painel::com_banco(db.clone()),
                tool_voo: Mutex::new(HashMap::new()),
                compacting: Mutex::new(HashMap::new()),
                shell_voo: Mutex::new(std::collections::HashSet::new()),
                fim_turno: Mutex::new(HashMap::new()),
                carac_voo: Mutex::new(HashMap::new()),
                carac_geracao: AtomicU64::new(0),
                carac_recado: Mutex::new(HashMap::new()),
                carac_pedida: Mutex::new(HashMap::new()),
                carac_pendente: Mutex::new(std::collections::HashSet::new()),
                carac_ultima: Mutex::new(HashMap::new()),
                tx,
                next_id: AtomicU64::new(next),
                db,
            }),
        };
        // Reconciliação do reinício: o trabalho guardado volta, mas nenhum
        // processo do app anterior sobreviveu, então nada volta vivo. Dizer
        // isso é diferente de dizer que deu certo — fica desconhecido, com causa.
        let agora = crate::mural::agora();
        if let Some(db) = o.inner.db.as_ref() {
            // Histórico curto, como o `/tasks` do Claude Code. O que ainda está
            // ativo fica, por mais velho que seja; prazo zerado guarda tudo.
            if let Some(dias) = historico_bg_dias(db) {
                if let Err(e) = db.prune_background_tasks(agora as i64 - dias * 86_400) {
                    tracing::warn!("limpeza do histórico de segundo plano falhou: {e}");
                }
            }
            match db.list_background_tasks() {
                Ok(guardadas) => {
                    o.inner.painel.carregar(guardadas, agora);
                }
                Err(e) => tracing::warn!("falha ao carregar trabalho em segundo plano: {e}"),
            }
        }
        for id in interrompidas {
            o.inner.painel.host_caiu(id, "app fechado", agora);
        }
        o
    }

    pub fn db(&self) -> Option<&Db> {
        self.inner.db.as_deref()
    }

    /// Provedores registrados: (id, nome de exibição), por id.
    pub fn providers(&self) -> Vec<(String, String)> {
        let mut v: Vec<_> = self
            .inner
            .providers
            .values()
            .map(|p| (p.id().to_string(), p.display_name().to_string()))
            .collect();
        v.sort();
        v
    }

    pub fn subscribe(&self) -> broadcast::Receiver<OrchestratorEvent> {
        self.inner.tx.subscribe()
    }

    /// Publica um evento no broadcast (usado pelo auto-work).
    pub fn emit(&self, ev: OrchestratorEvent) {
        let _ = self.inner.tx.send(ev);
    }

    pub fn tasks(&self) -> Vec<Task> {
        let mut v: Vec<_> = self.inner.tasks.lock().unwrap().values().cloned().collect();
        v.sort_by_key(|t| t.id);
        v
    }

    pub fn task(&self, id: TaskId) -> Option<Task> {
        self.inner.tasks.lock().unwrap().get(&id).cloned()
    }

    /// Eventos gravados de uma tarefa (vazio sem banco). Inclui `User` dos turnos
    /// de resposta; linhas de stderr voltam como `Raw`. Os eventos internos de
    /// subagentes vêm como `Scoped` (ver `subagents` e `subagent_history`).
    pub fn history(&self, id: TaskId) -> Vec<AgentEvent> {
        let Some(db) = &self.inner.db else {
            return vec![];
        };
        db.list_events(id as i64)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|e| serde_json::from_str(&e.payload).ok())
            .collect()
    }

    /// Subagentes da tarefa (lista plana: use `parent` para montar a árvore),
    /// na ordem em que nasceram. Lido do banco; vazio sem banco.
    pub fn subagents(&self, id: TaskId) -> Vec<SubagentInfo> {
        subagents_of(&self.history(id))
    }

    /// Conversa de um subagente (somente leitura): o `SubagentStart` dele, os
    /// eventos internos já sem o invólucro `Scoped`, e o `SubagentEnd`.
    pub fn subagent_history(&self, id: TaskId, subagent: &str) -> Vec<AgentEvent> {
        let Some(db) = &self.inner.db else {
            return vec![];
        };
        db.list_subagent_events(id as i64, subagent)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|e| serde_json::from_str::<AgentEvent>(&e.payload).ok())
            .map(|e| match e {
                AgentEvent::Scoped { event, .. } => *event,
                o => o,
            })
            .collect()
    }

    /// Preferência de modo de trabalho gravada: a geral (`project` = None) ou a de
    /// um projeto. None = nunca escolhida.
    pub fn work_mode_setting(&self, project: Option<&Path>) -> Option<WorkMode> {
        let db = self.inner.db.as_ref()?;
        ler_pref(db, &mode_key(project), project)
            .as_deref()
            .and_then(WorkMode::parse)
    }

    /// Grava a preferência de modo de trabalho (None apaga: volta a valer a geral
    /// ou, na geral, o padrão "Isolado"). Sem banco, não faz nada.
    pub fn set_work_mode_setting(
        &self,
        project: Option<&Path>,
        mode: Option<WorkMode>,
    ) -> Result<(), OrchestratorError> {
        if let Some(db) = &self.inner.db {
            gravar_pref(db, &mode_key(project), project, mode.map(WorkMode::as_str))?;
        }
        Ok(())
    }

    /// Preferência gravada de um nível ("local", "remote" ou "build"): a geral
    /// (`project` = None) ou a de um projeto. None = segue o padrão.
    pub fn git_setting(&self, project: Option<&Path>, level: &str) -> Option<bool> {
        let db = self.inner.db.as_ref()?;
        match ler_pref(db, &git_key(project, level), project).as_deref() {
            Some("on") => Some(true),
            Some("off") => Some(false),
            _ => None,
        }
    }

    /// Grava a preferência de um nível de git (None apaga). Sem banco, não faz nada.
    pub fn set_git_setting(
        &self,
        project: Option<&Path>,
        level: &str,
        on: Option<bool>,
    ) -> Result<(), OrchestratorError> {
        if let Some(db) = &self.inner.db {
            gravar_pref(
                db,
                &git_key(project, level),
                project,
                on.map(|b| if b { "on" } else { "off" }),
            )?;
        }
        Ok(())
    }

    /// Níveis que valem para um turno em `project` no modo `mode`: a preferência
    /// do projeto, depois a geral, depois o padrão do modo ("Git local" ligado só
    /// na cópia isolada; "Git remoto" desligado; "Compilar e testar" ligado).
    pub fn git_levels(&self, project: &Path, mode: WorkMode) -> crate::permissions::GitLevels {
        let def = crate::permissions::GitLevels::defaults(mode);
        let pick = |level: &str, d: bool| {
            self.git_setting(Some(project), level)
                .or_else(|| self.git_setting(None, level))
                .unwrap_or(d)
        };
        crate::permissions::GitLevels {
            local: pick("local", def.local),
            remote: pick("remote", def.remote),
            build: pick("build", def.build),
        }
    }

    /// Preferência gravada de modo de permissão: a geral (`project` = None) ou a de
    /// um projeto. None = segue a geral / o padrão ("Auto").
    pub fn permission_mode_setting(
        &self,
        project: Option<&Path>,
    ) -> Option<crate::permissions::PermissionMode> {
        let db = self.inner.db.as_ref()?;
        ler_pref(db, &perm_key(project), project)
            .as_deref()
            .and_then(crate::permissions::PermissionMode::parse)
    }

    /// Grava a preferência de modo de permissão (None apaga). Sem banco, não faz nada.
    pub fn set_permission_mode_setting(
        &self,
        project: Option<&Path>,
        mode: Option<crate::permissions::PermissionMode>,
    ) -> Result<(), OrchestratorError> {
        if let Some(db) = &self.inner.db {
            gravar_pref(db, &perm_key(project), project, mode.map(|m| m.as_str()))?;
        }
        Ok(())
    }

    /// Modo de permissão de um turno em `project`: o do projeto, o geral, "Auto".
    pub fn permission_mode(&self, project: &Path) -> crate::permissions::PermissionMode {
        self.permission_mode_setting(Some(project))
            .or_else(|| self.permission_mode_setting(None))
            .unwrap_or_default()
    }

    /// Modo de trabalho de uma conversa nova em `project` quando ninguém escolhe:
    /// a preferência do projeto, depois a geral, depois "Isolado". Um projeto que
    /// não é repositório git só aceita "Direto na pasta".
    pub fn default_mode(&self, project: &Path) -> WorkMode {
        if !crate::isolation::is_git_repo(project) {
            return WorkMode::Direct;
        }
        self.work_mode_setting(Some(project))
            .or_else(|| self.work_mode_setting(None))
            .unwrap_or_default()
    }

    /// Enfileira uma tarefa com o modelo inicial do provedor e o modo de trabalho
    /// padrão do projeto. Precisa estar dentro de um runtime tokio.
    pub fn submit(
        &self,
        project: impl Into<PathBuf>,
        provider: &str,
        prompt: &str,
    ) -> Result<TaskId, OrchestratorError> {
        let model = self.provider(provider)?.default_model();
        self.submit_with(
            project,
            provider,
            prompt,
            SubmitOptions {
                model,
                mode: None,
                ..Default::default()
            },
        )
    }

    /// Como `submit`, com o modelo e o modo de trabalho escolhidos.
    pub fn submit_with(
        &self,
        project: impl Into<PathBuf>,
        provider: &str,
        prompt: &str,
        opts: SubmitOptions,
    ) -> Result<TaskId, OrchestratorError> {
        let prov = self.provider(provider)?;
        let project: PathBuf = project.into();
        let model = opts
            .model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .or_else(|| (provider == "claude").then(|| "opus".to_string()));
        if let Some(m) = model.as_deref().filter(|m| !valid_model_name(m)) {
            return Err(OrchestratorError::InvalidModel(m.to_string()));
        }
        // Sem repositório git não existe cópia isolada.
        let mode = match opts.mode {
            Some(WorkMode::Isolated) if crate::isolation::is_git_repo(&project) => {
                WorkMode::Isolated
            }
            Some(_) => WorkMode::Direct,
            None => self.default_mode(&project),
        };
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let task = Task {
            id,
            project,
            provider: provider.into(),
            prompt: prompt.into(),
            state: TaskState::Queued,
            workdir: None,
            session_id: None,
            turns: 1,
            model,
            mode,
            handoff: false,
            context: None,
            access: opts.access,
            archived: false,
            fork_of: None,
            others: HashMap::new(),
            title: None,
            title_auto: false,
            titulo_automatico: None,
            elenco: Vec::new(),
        };
        if let Some(db) = &self.inner.db {
            db.insert_task(
                Some(id as i64),
                &task.project.to_string_lossy(),
                provider,
                prompt,
                &TaskState::Queued.to_db(),
            )?;
            db.set_task_mode(id as i64, mode.as_str())?;
            if task.access != Default::default() {
                db.set_task_access(id as i64, task.access.as_str())?;
            }
            if task.model.is_some() {
                db.set_task_model(id as i64, task.model.as_deref())?;
            }
            if provider == "claude" {
                db.set_setting(
                    &super::todos::limits_key(id),
                    Some(r#"{"max_budget_usd":5.0,"fallback_model":"sonnet"}"#),
                )?;
            }
            let _ = db.insert_event(id as i64, "User", &json(&AgentEvent::User(prompt.into())));
        }
        self.inner.tasks.lock().unwrap().insert(id, task.clone());
        let cancel = self.new_cancel(id);
        crate::audit::log(
            crate::audit::Event::new(
                crate::audit::ActorType::User,
                crate::audit::Origin::Desktop,
                "tarefa.criou",
            )
            .task(id as i64)
            .project(task.project.to_string_lossy().into_owned())
            .resource("tarefa", id.to_string())
            .decision(crate::audit::Decision::NotApplicable)
            .result(crate::audit::Outcome::Success)
            .detail("provedor", task.provider.clone())
            .detail("modo", task.mode.as_str())
            .detail("acesso", task.access.as_str()),
        );
        self.emit_state(id, TaskState::Queued);

        let this = self.clone();
        tokio::spawn(async move {
            let st = match this.first_turn(&task, prov.clone(), &cancel).await {
                Ok(s) => s,
                Err(e) => TaskState::Failed(e.to_string()),
            };
            let completou = st == TaskState::Completed;
            this.finish(id, &cancel, st);
            // Depois de `finish`: o título é enfeite, e o usuário não deve
            // esperar a conversa ser dada como terminada por causa dele. Turno
            // que falhou ou foi cancelado não rende título.
            if completou {
                this.autotitle(id, prov).await;
            }
        });
        Ok(id)
    }

    /// Envia uma nova mensagem na mesma sessão da tarefa (novo turno no mesmo
    /// diretório de trabalho). Os eventos são anexados à mesma tarefa.
    pub fn reply(&self, id: TaskId, message: &str) -> Result<(), OrchestratorError> {
        self.reply_as(id, message, None)
    }

    /// Como [`Orchestrator::reply`], mas o turno nasce de um cartão de pergunta:
    /// o agente recebe `message` igual, e o histórico guarda um
    /// [`AgentEvent::AskAnswered`] no lugar do `User`. Assim a escolha não vira
    /// um balão de fala na conversa — ela volta para o cartão que a pediu.
    pub fn reply_answering(
        &self,
        id: TaskId,
        message: &str,
        picked: Vec<Vec<String>>,
        extra: Vec<String>,
    ) -> Result<(), OrchestratorError> {
        self.reply_as(id, message, Some((picked, extra)))
    }

    /// Entrega `message` ao turno em andamento, sem esperar ele acabar. A CLI
    /// lê a mensagem antes da próxima chamada ao modelo, e o turno atual fecha
    /// normalmente (o `result` lista as duas mensagens).
    ///
    /// `Ok(false)` quando não dá: tarefa parada, provedor sem host com entrada
    /// em stream, ou o host fora de um turno. Quem chama põe na fila.
    pub async fn steer(&self, id: TaskId, message: &str) -> Result<bool, OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        if t.state != TaskState::Running {
            return Ok(false);
        }
        let prov = self.provider(&t.provider)?;
        if !prov.host_steer() {
            return Ok(false);
        }
        let Some(host) = self.inner.hosts.lock().unwrap().get(&id).cloned() else {
            return Ok(false);
        };
        let stdin = {
            let h = host.lock().unwrap_or_else(|e| e.into_inner());
            // O turno em andamento segura o leitor; entre turnos ele fica com o
            // vigia ocioso. Escrever entre turnos abriria um turno que ninguém lê.
            let in_turn =
                h.lines.lock().unwrap_or_else(|e| e.into_inner()).is_none() && h.idle.is_none();
            if !in_turn {
                return Ok(false);
            }
            h.stdin.clone()
        };
        let line = prov.host_message(message, &host_message_id(id, 0));
        {
            let mut sin = stdin.lock().await;
            sin.write_all(format!("{line}\n").as_bytes()).await?;
            let _ = sin.flush().await;
        }
        tracing::info!(task = id, "mensagem entregue ao turno em andamento");
        self.record(id, &t, 0, AgentEvent::User(message.into()));
        Ok(true)
    }

    fn reply_as(
        &self,
        id: TaskId,
        message: &str,
        answer: Option<(Vec<Vec<String>>, Vec<String>)>,
    ) -> Result<(), OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        match t.state {
            ref s if s.is_active() => return Err(OrchestratorError::Busy),
            TaskState::Applied | TaskState::Discarded => return Err(OrchestratorError::Closed),
            _ => {}
        }
        if self.inner.shell_voo.lock().unwrap().contains(&id) {
            return Err(OrchestratorError::Busy);
        }
        // Conferência do turno anterior ainda rodando: o resultado chegaria no
        // meio deste turno e o recado iria no seguinte, sobre código que já
        // mudou. Interrompe e confere de novo no fim deste turno.
        if self.parar_caracterizacao(id) {
            self.inner.carac_pendente.lock().unwrap().insert(id);
            self.gravar_avulso(
                id,
                AgentEvent::Notice {
                    level: "info".into(),
                    text: "Conferência da caracterização interrompida pelo pedido novo; ela roda de novo no fim deste turno.".into(),
                },
            );
        }
        // Depois de uma troca de provedor a sessão pode não existir ainda: o turno
        // abre uma nova e leva o resumo da conversa.
        let session = t.session_id.clone();
        if session.is_none() && !t.handoff {
            return Err(OrchestratorError::NoSession);
        }
        let workdir = match &t.workdir {
            Some(w) => w.clone(),
            None if t.mode == WorkMode::Direct => t.project.clone(),
            None => return Err(OrchestratorError::NoWorktree),
        };
        let prov = self.provider(&t.provider)?;
        // O histórico até aqui (sem a mensagem nova) é a matéria do resumo.
        let before = if t.handoff {
            self.history(id)
        } else {
            Vec::new()
        };
        // Pausa desde a última atividade, medida antes de gravar a mensagem nova.
        let idle = self.idle_secs(id);
        self.record(
            id,
            &t,
            0,
            match answer {
                Some((picked, extra)) => AgentEvent::AskAnswered {
                    text: message.into(),
                    picked,
                    extra,
                },
                None => AgentEvent::User(message.into()),
            },
        );
        let cancel = self.new_cancel(id);
        crate::audit::log(
            crate::audit::Event::new(
                crate::audit::ActorType::User,
                crate::audit::Origin::Desktop,
                "tarefa.retomou",
            )
            .task(id as i64)
            .project(t.project.to_string_lossy().into_owned())
            .resource("tarefa", id.to_string())
            .decision(crate::audit::Decision::NotApplicable)
            .result(crate::audit::Outcome::Success)
            .detail("provedor", t.provider.clone()),
        );
        self.set_state(id, TaskState::Queued);

        let this = self.clone();
        let message = message.to_string();
        tokio::spawn(async move {
            this.set_state(id, TaskState::Running);
            let mut prompt = this.with_todos(id, &message);
            if t.handoff {
                let ctx = this.handoff_context(&t, &before, &workdir).await;
                if !ctx.is_empty() {
                    // O usuário não vê este bloco: no histórico fica só a mensagem dele.
                    prompt = format!("{ctx}\n\n{prompt}");
                }
            }
            let opts = this.turn_options(&t);
            // Conversa grande demais (ou parada além da vida do cache): compacta antes,
            // para o turno (e cada ferramenta dele) não reler/regravar o histórico
            // inteiro. Só o claude tem `/compact` no `-p`.
            if let (Some(sid), false) = (session.as_deref(), t.handoff) {
                // Trabalho vivo de pé: a compactação descarta o host e mataria a
                // árvore. Fica para o próximo turno — o caso comum (deixar um
                // job longo rodando e voltar no dia seguinte) caía justamente
                // aqui, no gatilho de conversa parada. Vale para o segundo plano
                // e para a chamada de ferramenta do turno principal que ficou
                // sem resultado, que a lista de segundo plano nunca vê.
                let trabalho = this
                    .inner
                    .bg_live
                    .lock()
                    .unwrap()
                    .get(&id)
                    .cloned()
                    .unwrap_or_default();
                let decisao = decide_compactar_com_trabalho(
                    this.needs_compact(id, idle),
                    prov.id(),
                    &trabalho,
                    this.tool_in_flight(id),
                );
                if let Compactar::Adiar {
                    motivo,
                    tarefas,
                    em_voo,
                } = decisao
                {
                    tracing::info!(
                        task = id,
                        tarefas,
                        em_voo,
                        motivo = motivo.id(),
                        "compact adiado: trabalho vivo"
                    );
                }
                if let Compactar::Agora(why) = decisao {
                    // `/compact` é um turno à parte e troca a sessão da CLI: um
                    // host vivo não pode receber isso. Descarta; o turno seguinte
                    // abre outro com `--resume` da nova sessão.
                    this.discard_host(id);
                    // A compactação é um turno inteiro e pode demorar minutos sem
                    // imprimir nada. Sem este aviso a tela fica igual a uma CLI
                    // travada: "Trabalhando" parado, e nada dizendo por quê.
                    this.inner
                        .compacting
                        .lock()
                        .unwrap()
                        .insert(id, why.id().to_string());
                    let _ = this.inner.tx.send(OrchestratorEvent::Agent {
                        task: id,
                        event: AgentEvent::Compacting {
                            reason: why.id().to_string(),
                        },
                    });
                    let compactou = this
                        .run_turn(
                            &t,
                            prov.clone(),
                            "/compact",
                            Some(sid),
                            &workdir,
                            &opts,
                            &cancel,
                        )
                        .await;
                    this.inner.compacting.lock().unwrap().remove(&id);
                    if let Ok((TaskState::Cancelled, _)) = compactou {
                        this.finish(id, &cancel, TaskState::Cancelled);
                        return;
                    }
                }
            }
            let st = match this
                .run_turn(
                    &t,
                    prov,
                    &prompt,
                    session.as_deref(),
                    &workdir,
                    &opts,
                    &cancel,
                )
                .await
            {
                Ok((s, used_model)) => {
                    if t.handoff {
                        // O resumo foi entregue: o turno terminou, ou a sessão nova já existe.
                        let opened = session.is_none()
                            && this.task(id).is_some_and(|x| x.session_id.is_some());
                        if s == TaskState::Completed || opened {
                            this.set_handoff(id, false);
                        }
                    }
                    // Conta o turno só se um modelo trabalhou (ou se foi interrompido no meio).
                    if used_model || s == TaskState::Cancelled {
                        if let Some(x) = this.inner.tasks.lock().unwrap().get_mut(&id) {
                            x.turns += 1;
                        }
                    }
                    s
                }
                Err(e) => TaskState::Failed(e.to_string()),
            };
            let completou = st == TaskState::Completed;
            this.finish(id, &cancel, st);
            // Como no primeiro turno: depois de `finish`, e só em turno que
            // completou. A conta de turnos decide se vale a chamada.
            if completou
                && this
                    .task(id)
                    .is_some_and(|x| x.title_auto && deve_reavaliar_titulo(x.turns))
            {
                if let Ok(prov) = this.provider(&t.provider) {
                    this.reavaliar_titulo(id, prov).await;
                }
            }
        });
        Ok(())
    }

    /// Troca o modelo da tarefa; vale a partir do próximo turno (o que está em
    /// andamento segue com o modelo com que começou). `None` = padrão da CLI.
    pub fn set_model(&self, id: TaskId, model: Option<&str>) -> Result<(), OrchestratorError> {
        let model = model.map(str::trim).filter(|m| !m.is_empty());
        if let Some(m) = model.filter(|m| !valid_model_name(m)) {
            return Err(OrchestratorError::InvalidModel(m.to_string()));
        }
        // Best-effort: se há host Claude vivo, tenta trocar o modelo na sessão (control_request set_model)
        // sem reiniciar. Se falhar, o modelo salvo vale no próximo turno.
        if let Some(m) = model {
            let host = self.inner.hosts.lock().unwrap().get(&id).cloned();
            if let Some(host) = host {
                let (prov_id, stdin, waiters) = {
                    let h = host.lock().unwrap_or_else(|e| e.into_inner());
                    (
                        h.key.provider.clone(),
                        h.stdin.clone(),
                        h.control_waiters.clone(),
                    )
                };
                if prov_id == "claude" {
                    if let (Ok(prov), Ok(handle)) = (
                        self.provider("claude"),
                        tokio::runtime::Handle::try_current(),
                    ) {
                        let req_id = format!("argus-set-model-{}", crate::mural::agora());
                        if let Some(line) = prov.host_set_model_message(&req_id, m) {
                            // A chave do host passa a dizer o modelo novo para o host não ser
                            // descartado por "modelo mudou". Se a CLI recusar ou calar, a chave
                            // volta ao anterior e o próximo turno abre a CLI com o modelo certo.
                            let before = {
                                let mut h = host.lock().unwrap_or_else(|e| e.into_inner());
                                std::mem::replace(&mut h.key.opts.model, Some(m.to_string()))
                            };
                            let this = self.clone();
                            let wanted = m.to_string();
                            handle.spawn(async move {
                                let r = Self::host_control(stdin, waiters, req_id, line, std::time::Duration::from_secs(10)).await;
                                if let Err(err) = r {
                                    {
                                        let mut h = host.lock().unwrap_or_else(|e| e.into_inner());
                                        if h.key.opts.model.as_deref() == Some(wanted.as_str()) {
                                            h.key.opts.model = before;
                                        }
                                    }
                                    if let Some(t) = this.task(id) {
                                        let text = format!("A conversa aberta não trocou para o modelo {wanted} ({err}). A troca vale a partir do próximo pedido.");
                                        this.record(id, &t, 0, AgentEvent::Notice { level: "warn".into(), text });
                                    }
                                }
                            });
                        }
                    }
                }
            }
        }
        {
            let mut tasks = self.inner.tasks.lock().unwrap();
            let t = tasks
                .get_mut(&id)
                .ok_or(OrchestratorError::UnknownTask(id))?;
            t.model = model.map(str::to_string);
        }
        if let Some(db) = &self.inner.db {
            db.set_task_model(id as i64, model)?;
        }
        Ok(())
    }

    /// Troca o modo de acesso da conversa; vale a partir do próximo turno.
    /// Renomeia a sessão. Texto vazio (ou só espaços) apaga o título e a
    /// interface volta a mostrar a primeira linha do primeiro pedido.
    ///
    /// O título é cortado em [`TITLE_MAX`] caracteres — contados como
    /// caracteres, não bytes, senão um acento no limite partiria o UTF-8.
    pub fn set_title(&self, id: TaskId, title: Option<&str>) -> Result<(), OrchestratorError> {
        self.grava_titulo(id, title, false)
    }

    /// "Voltar ao nome automático": devolve o último título do titler, guardado
    /// quando o usuário pôs um nome à mão. `false` quando a conversa nunca teve
    /// um (o título fica vazio e quem chamou pode pedir um ao titler).
    pub fn voltar_titulo_automatico(&self, id: TaskId) -> Result<bool, OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        if t.title_auto && t.title.is_some() {
            return Ok(true);
        }
        match t.titulo_automatico {
            Some(nome) => {
                self.grava_titulo(id, Some(&nome), true)?;
                Ok(true)
            }
            None => {
                self.grava_titulo(id, None, false)?;
                Ok(false)
            }
        }
    }

    /// Grava o título e de onde ele veio. `auto` = gerado pelo titler.
    fn grava_titulo(
        &self,
        id: TaskId,
        title: Option<&str>,
        auto: bool,
    ) -> Result<(), OrchestratorError> {
        let auto = auto && title.is_some_and(|t| !t.trim().is_empty());
        let title = title.map(str::trim).filter(|t| !t.is_empty()).map(|t| {
            let chars: Vec<char> = t.chars().collect();
            if chars.len() > TITLE_MAX {
                chars[..TITLE_MAX].iter().collect()
            } else {
                t.to_string()
            }
        });
        let automatico = {
            let mut tasks = self.inner.tasks.lock().unwrap();
            let t = tasks
                .get_mut(&id)
                .ok_or(OrchestratorError::UnknownTask(id))?;
            // O último nome do titler fica guardado: o novo, se é dele; senão o
            // que estava valendo (se era dele) ou o que já estava guardado.
            if auto {
                t.titulo_automatico = title.clone();
            } else if t.title_auto && t.title.is_some() {
                t.titulo_automatico = t.title.clone();
            }
            t.title = title.clone();
            t.title_auto = auto;
            t.titulo_automatico.clone()
        };
        if let Some(db) = &self.inner.db {
            db.set_task_title(id as i64, title.as_deref(), auto, automatico.as_deref())?;
        }
        Ok(())
    }

    pub fn set_access(
        &self,
        id: TaskId,
        access: crate::permissions::AccessMode,
    ) -> Result<(), OrchestratorError> {
        // Best-effort: sincroniza modo de permissão no host Claude vivo (control_request set_permission_mode).
        // A chave do host não muda aqui: o próximo turno abre a CLI de novo com o
        // acesso novo. A troca ao vivo só vale para o que ainda roda neste turno.
        let host = self.inner.hosts.lock().unwrap().get(&id).cloned();
        if let Some(host) = host {
            let (prov_id, stdin, waiters, mode) = {
                let h = host.lock().unwrap_or_else(|e| e.into_inner());
                (
                    h.key.provider.clone(),
                    h.stdin.clone(),
                    h.control_waiters.clone(),
                    live_permission_mode(access, &h.key.perms),
                )
            };
            if prov_id == "claude" {
                if let (Ok(prov), Ok(handle)) = (
                    self.provider("claude"),
                    tokio::runtime::Handle::try_current(),
                ) {
                    let req_id = format!("argus-set-perm-{}", crate::mural::agora());
                    if let Some(line) = prov.host_set_permission_mode_message(&req_id, mode) {
                        let this = self.clone();
                        handle.spawn(async move {
                            let r = Self::host_control(stdin, waiters, req_id, line, std::time::Duration::from_secs(10)).await;
                            if let (Err(err), Some(t)) = (r, this.task(id)) {
                                let text = format!("A conversa aberta não trocou o modo de permissão para {mode} ({err}). Vale a partir do próximo pedido.");
                                this.record(id, &t, 0, AgentEvent::Notice { level: "warn".into(), text });
                            }
                        });
                    }
                }
            }
        }
        {
            let mut tasks = self.inner.tasks.lock().unwrap();
            let t = tasks
                .get_mut(&id)
                .ok_or(OrchestratorError::UnknownTask(id))?;
            t.access = access;
        }
        if let Some(db) = &self.inner.db {
            db.set_task_access(id as i64, access.as_str())?;
        }
        Ok(())
    }

    /// Troca o agente (provedor) que atende a tarefa, com o turno parado. A tarefa,
    /// a pasta de trabalho e o histórico continuam os mesmos. A sessão e o modelo do
    /// provedor que sai ficam guardados; se o que entra já atendeu a tarefa, a sessão
    /// dele é retomada. O próximo turno leva um resumo da conversa (`handoff`).
    pub fn set_provider(&self, id: TaskId, provider: &str) -> Result<(), OrchestratorError> {
        let prov = self.provider(provider)?;
        let (from, task) = {
            let mut tasks = self.inner.tasks.lock().unwrap();
            let t = tasks
                .get_mut(&id)
                .ok_or(OrchestratorError::UnknownTask(id))?;
            match t.state {
                ref s if s.is_active() => return Err(OrchestratorError::Busy),
                TaskState::Applied | TaskState::Discarded => return Err(OrchestratorError::Closed),
                _ => {}
            }
            if t.provider == provider {
                return Ok(());
            }
            let from = std::mem::replace(&mut t.provider, provider.to_string());
            let leaving = ProviderState {
                session: t.session_id.take(),
                model: t.model.take(),
            };
            t.others.insert(from.clone(), leaving);
            match t.others.remove(provider) {
                Some(saved) => {
                    t.session_id = saved.session;
                    t.model = saved.model;
                }
                None => t.model = prov.default_model(),
            }
            t.handoff = true;
            (from, t.clone())
        };
        // O host foi aberto com as opções do provedor que sai.
        self.discard_host(id);
        if let Some(db) = &self.inner.db {
            db.set_task_provider(
                id as i64,
                provider,
                task.session_id.as_deref(),
                task.model.as_deref(),
                &serde_json::to_string(&task.others).unwrap_or_default(),
                true,
            )?;
        }
        self.record(
            id,
            &task,
            0,
            AgentEvent::ProviderSwitch {
                from: from.clone(),
                to: provider.to_string(),
            },
        );
        crate::audit::log(
            crate::audit::Event::new(
                crate::audit::ActorType::User,
                crate::audit::Origin::Desktop,
                "tarefa.trocou_provedor",
            )
            .task(id as i64)
            .project(task.project.to_string_lossy().into_owned())
            .resource("tarefa", id.to_string())
            .decision(crate::audit::Decision::NotApplicable)
            .result(crate::audit::Outcome::Success)
            .detail("de", from)
            .detail("para", provider.to_string()),
        );
        Ok(())
    }

    fn set_handoff(&self, id: TaskId, on: bool) {
        if let Some(t) = self.inner.tasks.lock().unwrap().get_mut(&id) {
            t.handoff = on;
        }
        if let Some(db) = &self.inner.db {
            let _ = db.set_task_handoff(id as i64, on);
        }
    }

    /// Limite de contexto (tokens) acima do qual a conversa é compactada antes do
    /// próximo turno. Configuração `autocompact_tokens`; 0 desliga.
    pub fn autocompact_limit(&self) -> u64 {
        self.inner
            .db
            .as_ref()
            .and_then(|db| db.get_setting(AUTOCOMPACT_KEY).ok().flatten())
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(AUTOCOMPACT_DEFAULT)
    }

    /// Grava o limite de compactação (None volta ao padrão).
    pub fn set_autocompact_limit(&self, tokens: Option<u64>) -> Result<(), OrchestratorError> {
        if let Some(db) = &self.inner.db {
            db.set_setting(AUTOCOMPACT_KEY, tokens.map(|t| t.to_string()).as_deref())?;
        }
        Ok(())
    }

    /// Segundos desde a última atividade gravada da conversa (None sem banco/eventos).
    pub fn idle_secs(&self, id: TaskId) -> Option<i64> {
        let last = self
            .inner
            .db
            .as_ref()?
            .last_event_at(id as i64)
            .ok()
            .flatten()?;
        Some((crate::db::now() - last).max(0))
    }

    /// Compactar antes do turno? `idle` deve ser medido antes de gravar a
    /// mensagem nova (senão a pausa sempre parece zero).
    fn needs_compact(&self, id: TaskId, idle: Option<i64>) -> Option<CompactReason> {
        let used = self
            .inner
            .tasks
            .lock()
            .unwrap()
            .get(&id)
            .and_then(|t| t.context.as_ref().map(|c| c.total()));
        compact_reason(used, self.autocompact_limit(), idle)
    }

    /// Modelo e aviso de ambiente do próximo turno de `t`.
    fn turn_options(&self, t: &Task) -> TurnOptions {
        TurnOptions {
            model: t.model.clone(),
            // Texto fixo (não muda entre turnos, para não regravar o cache).
            system_note: Some({
                let note = compose_note(
                    t.mode,
                    &t.project,
                    crate::memory::for_project(&t.project)
                        .map(|m| m.0)
                        .as_deref(),
                    self.brief(t.id),
                );
                // O chat geral também roda em Planejar, mas não é plano de
                // nada: o aviso dele diz o que o provedor pode fazer e pede resposta.
                if crate::chat_geral::is(&t.project) {
                    format!("{} {note}", crate::chat_geral::note_for(&t.provider))
                } else if t.access == crate::permissions::AccessMode::Plan {
                    format!("{PLAN_NOTE} {note}")
                } else {
                    note
                }
            }),
            access: crate::chat_geral::effective_access(&t.project, t.access),
            effort: self.effort(t.id),
            max_budget_usd: self.limits(t.id).max_budget_usd,
            fallback_model: self.limits(t.id).fallback_model,
            fork: self.inner.db.as_ref().is_some_and(|db| {
                db.get_setting(&super::todos::fork_key(t.id))
                    .ok()
                    .flatten()
                    .is_some()
            }),
            elenco: t.elenco.clone(),
        }
    }

    /// Ramifica a conversa: tarefa nova com o mesmo histórico. A original segue
    /// intacta. Só em "Direto na pasta" (uma cópia isolada dividida faria
    /// aplicar/descartar de uma afetar a outra).
    ///
    /// Claude: `--fork-session` na CLI, no primeiro turno, preservando a sessão
    /// original. Outros provedores: o ACP anuncia `fork`, mas `session/fork`
    /// não responde no Windows (issue #64686), e `opencode run` não tem fork.
    /// O Argus cria o ramo ele mesmo: histórico copiado, sessão nova e um resumo
    /// do que veio antes na frente do primeiro pedido (`handoff`). É uma cópia
    /// honesta, não um fork da sessão da CLI.
    pub fn fork(&self, id: TaskId) -> Result<TaskId, OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        if t.state.is_active() {
            return Err(OrchestratorError::Busy);
        }
        if t.mode != WorkMode::Direct {
            return Err(OrchestratorError::InvalidModel(
                "ramificar ainda só funciona em conversas Direto na pasta".into(),
            ));
        }
        let session = t.session_id.clone().ok_or(OrchestratorError::NoSession)?;
        let cli_fork = t.provider == "claude";
        let new_id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let prompt = format!("{} (ramo de #{id})", t.prompt);
        let fork = Task {
            id: new_id,
            prompt: prompt.clone(),
            state: TaskState::Completed,
            // Só o Claude retoma a sessão original com `--fork-session`. Nos
            // outros, o primeiro turno abre sessão nova e recebe o resumo.
            session_id: if cli_fork { t.session_id.clone() } else { None },
            handoff: !cli_fork,
            // Ramo novo: marca de origem e nunca nasce arquivado (mesmo que o pai esteja).
            archived: false,
            fork_of: Some(id),
            ..t.clone()
        };
        if let Some(db) = &self.inner.db {
            db.insert_task(
                Some(new_id as i64),
                &fork.project.to_string_lossy(),
                &fork.provider,
                &prompt,
                &TaskState::Completed.to_db(),
            )?;
            db.set_task_mode(new_id as i64, fork.mode.as_str())?;
            db.set_task_access(new_id as i64, fork.access.as_str())?;
            db.set_task_model(new_id as i64, fork.model.as_deref())?;
            if cli_fork {
                db.set_task_session(new_id as i64, &session)?;
            } else {
                db.set_task_handoff(new_id as i64, true)?;
            }
            db.set_task_fork_of(new_id as i64, Some(id as i64))?;
            if let Some(w) = &fork.workdir {
                db.set_task_workdir(new_id as i64, &w.to_string_lossy())?;
            }
            for ev in self.history(id) {
                let _ = db.insert_event_sub(new_id as i64, ev.kind(), &json(&ev), ev.subagent_id());
            }
            for key in [
                super::todos::effort_key,
                super::todos::limits_key,
                super::todos::todos_key,
            ] {
                if let Ok(Some(v)) = db.get_setting(&key(id)) {
                    let _ = db.set_setting(&key(new_id), Some(&v));
                }
            }
            if cli_fork {
                db.set_setting(&super::todos::fork_key(new_id), Some("1"))?;
            }
        }
        self.inner.tasks.lock().unwrap().insert(new_id, fork);
        self.emit_state(new_id, TaskState::Completed);
        Ok(new_id)
    }

    /// Arquiva/desarquiva várias sessões de uma vez: a lista de sessões filtra
    /// pelo flag, então o efeito é sumir/mostrar em lote. Devolve quantas mudaram.
    pub fn set_archived(&self, ids: &[TaskId], archived: bool) -> Result<usize, OrchestratorError> {
        let db_ids: Vec<i64> = ids.iter().map(|&i| i as i64).collect();
        let mut changed = 0usize;
        if let Some(db) = &self.inner.db {
            changed = db.set_tasks_archived(&db_ids, archived)?;
        }
        let mut tasks = self.inner.tasks.lock().unwrap();
        for &id in ids {
            if let Some(t) = tasks.get_mut(&id) {
                t.archived = archived;
            }
        }
        Ok(changed)
    }

    /// Teto de custo e modelo reserva da conversa.
    pub fn limits(&self, id: TaskId) -> super::todos::Limits {
        let Some(db) = self.inner.db.as_ref() else {
            return Default::default();
        };
        db.get_setting(&super::todos::limits_key(id))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Grava os limites (valem a partir do próximo turno).
    pub fn set_limits(&self, id: TaskId, l: super::todos::Limits) -> Result<(), OrchestratorError> {
        self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        if let Some(b) = l
            .max_budget_usd
            .filter(|b| !(b.is_finite() && *b > 0.0 && *b <= 1000.0))
        {
            return Err(OrchestratorError::InvalidModel(format!(
                "teto de custo {b}"
            )));
        }
        let fallback = l
            .fallback_model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        if let Some(m) = fallback.as_deref().filter(|m| !valid_model_name(m)) {
            return Err(OrchestratorError::InvalidModel(m.to_string()));
        }
        let l = super::todos::Limits {
            max_budget_usd: l.max_budget_usd,
            fallback_model: fallback,
        };
        if let Some(db) = &self.inner.db {
            let v = if l == Default::default() {
                None
            } else {
                Some(serde_json::to_string(&l).unwrap_or_default())
            };
            db.set_setting(&super::todos::limits_key(id), v.as_deref())?;
        }
        Ok(())
    }

    /// Nível de esforço da conversa (None = padrão da CLI).
    pub fn effort(&self, id: TaskId) -> Option<String> {
        let db = self.inner.db.as_ref()?;
        db.get_setting(&super::todos::effort_key(id))
            .ok()
            .flatten()
            .filter(|e| super::todos::valid_effort(e))
    }

    /// "Resumir a resposta" está ligado nesta conversa?
    pub fn brief(&self, id: TaskId) -> bool {
        self.inner.db.as_ref().is_some_and(|db| {
            db.get_setting(&super::todos::brief_key(id))
                .ok()
                .flatten()
                .is_some()
        })
    }

    /// Liga ou desliga o resumo da resposta final. Vale a partir do próximo
    /// turno: o aviso de sistema é texto fixo, montado quando o turno começa.
    pub fn set_brief(&self, id: TaskId, on: bool) -> Result<(), OrchestratorError> {
        self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        if let Some(db) = &self.inner.db {
            db.set_setting(&super::todos::brief_key(id), on.then_some("1"))?;
        }
        Ok(())
    }

    /// Troca o esforço; vale a partir do próximo turno. `None` = padrão da CLI.
    pub fn set_effort(&self, id: TaskId, effort: Option<&str>) -> Result<(), OrchestratorError> {
        self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        let effort = effort.map(str::trim).filter(|e| !e.is_empty());
        if let Some(e) = effort.filter(|e| !super::todos::valid_effort(e)) {
            return Err(OrchestratorError::InvalidModel(format!("esforço {e}")));
        }
        if let Some(db) = &self.inner.db {
            db.set_setting(&super::todos::effort_key(id), effort)?;
        }
        Ok(())
    }

    /// Lista de tarefas do usuário na conversa.
    pub fn todos(&self, id: TaskId) -> Vec<super::todos::Todo> {
        let Some(db) = self.inner.db.as_ref() else {
            return Vec::new();
        };
        db.get_setting(&super::todos::todos_key(id))
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Grava a lista (já limpa) e devolve como ficou.
    pub fn set_todos(
        &self,
        id: TaskId,
        list: Vec<super::todos::Todo>,
    ) -> Result<Vec<super::todos::Todo>, OrchestratorError> {
        self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        let list = super::todos::normalize(list);
        if let Some(db) = &self.inner.db {
            let v = if list.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&list).unwrap_or_default())
            };
            db.set_setting(&super::todos::todos_key(id), v.as_deref())?;
        }
        Ok(list)
    }

    /// Pedido com a lista de tarefas na frente (o histórico guarda só o pedido).
    fn with_todos(&self, id: TaskId, prompt: &str) -> String {
        let block = super::todos::prompt_block(&self.todos(id));
        if block.is_empty() {
            prompt.to_string()
        } else {
            format!(
                "{block}

{prompt}"
            )
        }
    }

    /// Resumo da conversa para o provedor que assume a tarefa (ver `handoff`).
    async fn handoff_context(&self, t: &Task, before: &[AgentEvent], workdir: &Path) -> String {
        // Quem atendia: o `from` da última troca.
        let from = before.iter().rev().find_map(|e| match e {
            AgentEvent::ProviderSwitch { from, .. } => Some(from.clone()),
            _ => None,
        });
        let from_name = from
            .and_then(|f| {
                self.inner
                    .providers
                    .get(&f)
                    .map(|p| p.display_name().to_string())
                    .or(Some(f))
            })
            .unwrap_or_else(|| "outro agente".to_string());
        // Arquivos alterados na pasta de trabalho (no worktree, é o que a tarefa mudou).
        let files = match git(
            workdir,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        )
        .await
        {
            Ok(raw) => {
                let (untracked, _, modified) = crate::isolation::parse_status(raw.as_bytes());
                let mut v: Vec<String> = modified
                    .into_iter()
                    .chain(untracked)
                    .filter(|p| !crate::isolation::is_noise(p))
                    .collect();
                v.sort();
                v
            }
            Err(_) => Vec::new(),
        };
        // Ramo criado pelo Argus: o provedor é o mesmo da origem, então o texto
        // de "outro agente" da troca de provedor seria mentira.
        if t.fork_of.is_some() {
            return super::handoff::build_fork_context(before, &files, super::handoff::MAX_CHARS);
        }
        super::handoff::build_context(
            before,
            &t.provider,
            &from_name,
            t.session_id.is_some(),
            &files,
            super::handoff::MAX_CHARS,
        )
    }

    /// Cancela (mata o processo, ou retira da fila).
    pub fn cancel(&self, id: TaskId) -> Result<(), OrchestratorError> {
        let n = self
            .inner
            .cancels
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or(OrchestratorError::UnknownTask(id))?;
        // Cancelar também para a conferência da caracterização em voo.
        self.parar_caracterizacao(id);
        // Para a conferência da caracterização em voo (não entra no pai `!`).
        // O interrupt cooperativo do turno é tratado no loop do host (control_request
        // interrupt quando suportado, ou sinal de SO como fallback).
        // Pedido, não feito: o cancelamento é cooperativo, e o turno só vira
        // `Cancelled` quando o processo confirmar, no `finish`. Os subagentes
        // não são cancelados junto — a cascata é decisão de quem chama.
        self.inner.painel.cancelamento_pedido(id);
        n.notify_one();
        Ok(())
    }

    /// Roda um comando digitado com "!" (modo bash da CLI) na pasta da
    /// conversa, sem passar pela IA. Entra no chat como um bloco de comando
    /// (`ToolUse` + `ToolResult`), sem `User`: um `User` a mais deslocaria a
    /// numeração dos pontos de retorno, que conta os pedidos.
    pub async fn shell_do_usuario(
        &self,
        id: TaskId,
        comando: &str,
    ) -> Result<bool, OrchestratorError> {
        use super::shell_usuario;
        let comando = comando.trim();
        let cwd = {
            let tasks = self.inner.tasks.lock().unwrap();
            let t = tasks.get(&id).ok_or(OrchestratorError::UnknownTask(id))?;
            // Com o turno rodando, a saída se misturaria às ferramentas do agente.
            if t.state.is_active() {
                return Err(OrchestratorError::Busy);
            }
            t.workdir.clone().unwrap_or_else(|| t.project.clone())
        };
        // Um "!" por vez na conversa; a marca sai mesmo se o futuro for largado.
        if !self.inner.shell_voo.lock().unwrap().insert(id) {
            return Err(OrchestratorError::Busy);
        }
        struct Libera<'a>(&'a Mutex<std::collections::HashSet<TaskId>>, TaskId);
        impl Drop for Libera<'_> {
            fn drop(&mut self) {
                self.0.lock().unwrap().remove(&self.1);
            }
        }
        let _libera = Libera(&self.inner.shell_voo, id);
        let usar = AgentEvent::ToolUse {
            name: shell_usuario::ferramenta().into(),
            input: serde_json::json!({ "command": comando, "description": "Rodado por você com ! (sem a IA)" }),
        };
        self.gravar_avulso(id, usar);
        let saida = shell_usuario::rodar(&cwd, comando, shell_usuario::TEMPO_MAX).await;
        self.gravar_avulso(
            id,
            AgentEvent::ToolResult {
                ok: saida.ok,
                output: saida.output,
            },
        );
        Ok(saida.ok)
    }

    /// Grava e transmite um evento fora de um turno do agente.
    fn gravar_avulso(&self, id: TaskId, ev: AgentEvent) {
        if let Some(db) = &self.inner.db {
            let _ = db.insert_event(id as i64, ev.kind(), &json(&ev));
        }
        let _ = self.inner.tx.send(OrchestratorEvent::Agent {
            task: id,
            event: ev,
        });
    }

    fn provider(&self, id: &str) -> Result<Arc<dyn AgentProvider>, OrchestratorError> {
        self.inner
            .providers
            .get(id)
            .cloned()
            .ok_or_else(|| OrchestratorError::UnknownProvider(id.into()))
    }

    fn new_cancel(&self, id: TaskId) -> Arc<Notify> {
        let n = Arc::new(Notify::new());
        self.inner.cancels.lock().unwrap().insert(id, n.clone());
        n
    }

    /// Estado final do turno + limpeza do mapa de cancelamento.
    fn finish(&self, id: TaskId, cancel: &Arc<Notify>, st: TaskState) {
        {
            let mut m = self.inner.cancels.lock().unwrap();
            if m.get(&id).is_some_and(|n| Arc::ptr_eq(n, cancel)) {
                m.remove(&id);
            }
        }
        // Agente parado não segura arquivo: o mural só fala do que roda agora.
        crate::mural::global().clear_task(id as i64);
        // O turno fecha aqui, e só ele: o painel não toca nas tarefas em
        // segundo plano, que podem seguir vivas depois deste ponto. Antes do
        // descarte do host, porque é este estado — e não o "interrompido" que
        // o descarte marca — o fim verdadeiro do turno.
        self.inner
            .painel
            .turno_terminou(id, turno_de(&st), crate::mural::agora());
        // Rotina e sincronização abriram esta conversa e vivem por ela.
        let (fim, motivo) = match &st {
            TaskState::Completed | TaskState::Applied | TaskState::Discarded => (
                super::segundo_plano::BackgroundTaskState::Succeeded,
                String::new(),
            ),
            TaskState::Failed(e) => (super::segundo_plano::BackgroundTaskState::Failed, e.clone()),
            TaskState::Cancelled => (
                super::segundo_plano::BackgroundTaskState::Cancelled,
                String::new(),
            ),
            TaskState::Queued | TaskState::Running => (
                super::segundo_plano::BackgroundTaskState::Running,
                String::new(),
            ),
        };
        if fim.terminal() {
            self.inner
                .painel
                .conversa_terminou(id, fim, &motivo, crate::mural::agora());
        }
        // Só uma conversa que terminou bem — ou cujo cancelamento a CLI confirmou
        // sem encerrar o processo — mantém a CLI viva para o próximo turno.
        if !matches!(st, TaskState::Completed) {
            // Os dois sinais são consumidos sempre: com `||` o curto-circuito
            // deixava a marca do ACP para trás e ela valia num cancelamento
            // seguinte, preservando um host que devia ter sido descartado.
            let keep_cli = self.take_keep_on_cancel(id);
            let keep_acp = self.take_acp_keep(id);
            let preserved = matches!(st, TaskState::Cancelled) && (keep_cli || keep_acp);
            if !preserved {
                self.discard_host(id);
                self.discard_acp_host(id);
            }
        }
        self.set_state(id, st);
    }

    /// Modelo que a linha de uso do turno leva. A escolha da conversa vem na
    /// frente, depois o padrão do provedor. Sem os dois, o opencode ainda sabe
    /// qual modelo respondeu — ele não imprime isso no `run --format json`, mas
    /// o serviço guarda na mensagem. Era daí que vinha metade das linhas de uso
    /// sem modelo. O que for descoberto fica gravado na tarefa: a consulta sai
    /// uma vez por conversa, não uma por turno.
    fn turn_model(
        &self,
        task: &Task,
        prov: &Arc<dyn AgentProvider>,
        opts: &TurnOptions,
        session: Option<&str>,
    ) -> Option<String> {
        if let Some(m) = opts.model.clone().or_else(|| prov.default_model()) {
            return Some(m);
        }
        let sid = session?;
        if !prov.id().starts_with("opencode") {
            return None;
        }
        let m = super::opencode_session::session_model(sid)?;
        let _ = self.set_model(task.id, Some(&m));
        Some(m)
    }

    /// Consome o sinal de que o cancelamento deste host foi confirmado. Chamado
    /// uma vez por `finish`: um cancelamento posterior não herda a decisão.
    fn take_keep_on_cancel(&self, id: TaskId) -> bool {
        let hosts = self.inner.hosts.lock().unwrap();
        let Some(h) = hosts.get(&id) else {
            return false;
        };
        let mut guard = h.lock().unwrap_or_else(|e| e.into_inner());
        let keep = guard.keep_on_cancel;
        guard.keep_on_cancel = false;
        keep
    }

    fn take_acp_keep(&self, id: TaskId) -> bool {
        self.inner.acp_keep.lock().unwrap().remove(&id)
    }

    /// Remove o host ACP da conversa e encerra o processo.
    fn discard_acp_host(&self, id: TaskId) {
        self.inner.acp_hosts.lock().unwrap().remove(&id);
        let pid = self.inner.acp_pids.lock().unwrap().remove(&id);
        self.inner.acp_asks.lock().unwrap().remove(&id);
        self.inner.acp_keep.lock().unwrap().remove(&id);
        if let Some(pid) = pid {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    kill_pid(pid).await;
                });
            }
        }
    }

    /// Responde a um pedido de permissão do Claude (control_request), sem criar
    /// novo turno. A resposta vai direto no stdin do host vivo.
    pub async fn claude_permission_answer(
        &self,
        id: TaskId,
        request: &str,
        allow: bool,
    ) -> Result<(), OrchestratorError> {
        let host = self
            .inner
            .hosts
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or(OrchestratorError::NoSession)?;
        let (stdin, input, tool) = {
            let h = host.lock().unwrap_or_else(|e| e.into_inner());
            let ask = h.permission_asks.get(request).cloned().ok_or_else(|| {
                OrchestratorError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "pedido de permissão não existe mais",
                ))
            })?;
            (h.stdin.clone(), ask.input, ask.tool)
        };
        let line = super::claude::permission_response(request, allow, input, None, None);
        {
            let mut sin = stdin.lock().await;
            sin.write_all(format!("{line}\n").as_bytes())
                .await
                .map_err(OrchestratorError::Io)?;
            let _ = sin.flush().await;
        }
        // ExitPlanMode aprovado: tira a conversa do modo plan (a CLI espera isso para seguir).
        if allow && tool == "ExitPlanMode" {
            let _ = self.set_access(id, crate::permissions::AccessMode::Normal);
        }
        let now = crate::mural::agora();
        let still_waiting = {
            let mut h = host.lock().unwrap_or_else(|e| e.into_inner());
            h.permission_asks.remove(request);
            !h.permission_asks.is_empty()
        };
        if !still_waiting {
            self.inner.painel.permissao(id, None, false, now);
        }
        if let Some(t) = self.task(id) {
            self.record(
                id,
                &t,
                0,
                AgentEvent::PermissionAnswered {
                    request: request.to_string(),
                    allowed: allow,
                },
            );
        }
        Ok(())
    }

    /// Responde a um `AskUserQuestion` do Claude (control_request can_use_tool).
    /// Devolve `updatedInput` com `answers` preenchido, como a CLI espera.
    pub async fn claude_ask_answer(
        &self,
        id: TaskId,
        request: &str,
        answers: serde_json::Value,
    ) -> Result<(), OrchestratorError> {
        let host = self
            .inner
            .hosts
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or(OrchestratorError::NoSession)?;
        let (stdin, mut input) = {
            let h = host.lock().unwrap_or_else(|e| e.into_inner());
            let ask = h.permission_asks.get(request).cloned().ok_or_else(|| {
                OrchestratorError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "pedido de permissão não existe mais",
                ))
            })?;
            (h.stdin.clone(), ask.input)
        };
        if let Some(obj) = input.as_object_mut() {
            obj.insert("answers".into(), answers);
        } else {
            input = serde_json::json!({"answers": answers});
        }
        let line = super::claude::permission_response(request, true, input, None, None);
        {
            let mut sin = stdin.lock().await;
            sin.write_all(format!("{line}\n").as_bytes())
                .await
                .map_err(OrchestratorError::Io)?;
            let _ = sin.flush().await;
        }
        let now = crate::mural::agora();
        let still_waiting = {
            let mut h = host.lock().unwrap_or_else(|e| e.into_inner());
            h.permission_asks.remove(request);
            !h.permission_asks.is_empty()
        };
        if !still_waiting {
            self.inner.painel.permissao(id, None, false, now);
        }
        if let Some(t) = self.task(id) {
            // Reusa PermissionAnswered(allowed=true) para fechar o cartão na UI.
            self.record(
                id,
                &t,
                0,
                AgentEvent::PermissionAnswered {
                    request: request.to_string(),
                    allowed: true,
                },
            );
        }
        Ok(())
    }

    /// Pede status MCP da CLI Claude (sessão viva). Best-effort: escreve control_request.
    /// Estado dos servidores MCP da conversa aberta (`mcp_status` no host vivo).
    /// O resumo vai para o chat como aviso e volta para quem pediu. Sem host
    /// Claude vivo: `NoSession` (a interface abre Configurações › MCP).
    pub async fn claude_mcp_status(&self, id: TaskId) -> Result<String, OrchestratorError> {
        let host = self
            .inner
            .hosts
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or(OrchestratorError::NoSession)?;
        let (prov, stdin, waiters) = {
            let h = host.lock().unwrap_or_else(|e| e.into_inner());
            (
                h.key.provider.clone(),
                h.stdin.clone(),
                h.control_waiters.clone(),
            )
        };
        if prov != "claude" {
            return Err(OrchestratorError::NoSession);
        }
        let req_id = format!("argus-mcp-{}", crate::mural::agora());
        let line = self
            .provider("claude")?
            .host_mcp_status_message(&req_id)
            .ok_or(OrchestratorError::NoSession)?;
        let body = Self::host_control(
            stdin,
            waiters,
            req_id,
            line,
            std::time::Duration::from_secs(15),
        )
        .await
        .map_err(|e| OrchestratorError::Io(std::io::Error::other(format!("status MCP: {e}"))))?;
        let text = super::claude::mcp_status_summary(&body);
        if let Some(t) = self.task(id) {
            self.record(
                id,
                &t,
                0,
                AgentEvent::Notice {
                    level: "info".into(),
                    text: text.clone(),
                },
            );
        }
        Ok(text)
    }

    /// Responde a uma pergunta ACP pendente, sem criar novo turno.
    pub async fn acp_answer(
        &self,
        id: TaskId,
        request: &str,
        groups: &[Vec<String>],
        extras: &[String],
    ) -> Result<(), OrchestratorError> {
        let host = self
            .inner
            .acp_hosts
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or(OrchestratorError::NoSession)?;
        let line = {
            let mut h = host.lock().await;
            let ask = h.asks.get(request).cloned().ok_or_else(|| {
                OrchestratorError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "pergunta ACP não existe mais",
                ))
            })?;
            let line = super::acp::answer_line(&ask, groups, extras).ok_or_else(|| {
                OrchestratorError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "escolha inválida para esta pergunta",
                ))
            })?;
            h.asks.remove(request);
            line
        };
        // Não inventamos `ToolResult`: o ACP não confirma a escolha por aqui e
        // um resultado falso fecharia o cartão errado quando há duas perguntas.
        // Este evento carrega o id do pedido, então fecha só o cartão dele e
        // sobrevive ao recarregamento da janela.
        host.lock()
            .await
            .write_line(&line)
            .await
            .map_err(OrchestratorError::Io)?;
        {
            let mut asks = self.inner.acp_asks.lock().unwrap();
            let empty = asks.get_mut(&id).is_some_and(|v| {
                v.retain(|a| a.id != request);
                v.is_empty()
            });
            // Só volta a correr quando não sobra pergunta: com duas abertas,
            // responder uma não destrava o turno.
            if empty {
                asks.remove(&id);
                self.inner
                    .painel
                    .permissao(id, None, false, crate::mural::agora());
            }
        }
        if let Some(t) = self.task(id) {
            self.record(
                id,
                &t,
                0,
                AgentEvent::AcpAnswered {
                    request: request.to_string(),
                },
            );
        }
        Ok(())
    }

    async fn first_turn(
        &self,
        task: &Task,
        prov: Arc<dyn AgentProvider>,
        cancel: &Notify,
    ) -> Result<TaskState, OrchestratorError> {
        let id = task.id;
        let workdir = match task.mode {
            WorkMode::Isolated => {
                let wt = create_worktree(&task.project, id).await?;
                crate::audit::log(
                    crate::audit::Event::new(
                        crate::audit::ActorType::System,
                        crate::audit::Origin::Module,
                        "worktree.criou",
                    )
                    .task(id as i64)
                    .project(task.project.to_string_lossy().into_owned())
                    .resource("worktree", wt.to_string_lossy().into_owned())
                    .decision(crate::audit::Decision::NotApplicable)
                    .result(crate::audit::Outcome::Success)
                    .detail("branch", branch_name(id)),
                );
                wt
            }
            WorkMode::Direct => task.project.clone(),
        };
        if let Some(t) = self.inner.tasks.lock().unwrap().get_mut(&id) {
            t.workdir = Some(workdir.clone());
        }
        if let Some(db) = &self.inner.db {
            let _ = db.set_task_workdir(id as i64, &workdir.to_string_lossy());
        }
        self.set_state(id, TaskState::Running);
        let opts = self.turn_options(task);
        let prompt = self.with_todos(id, &task.prompt);
        Ok(self
            .run_turn(task, prov, &prompt, None, &workdir, &opts, cancel)
            .await?
            .0)
    }

    /// Título da sessão pelo próprio agente, depois do primeiro turno.
    ///
    /// Roda por fora da conversa (ver [`super::titler`]) e nunca atrapalha: se
    /// o provedor não tem modelo barato, se a sessão já tem título, se o turno
    /// não produziu resposta ou se a chamada falha, a sessão fica sem título
    /// próprio e a interface segue mostrando a primeira linha do pedido.
    ///
    /// Permissão `Restricted` de propósito: titular é ler duas strings e
    /// escrever uma frase. Nenhuma ferramenta precisa rodar sem ser pedida.
    async fn autotitle(&self, id: TaskId, prov: Arc<dyn AgentProvider>) {
        let _ = self.retitle_inner(id, prov, false).await;
    }

    /// Gera um nome curto para a sessão, reaproveitando o titler. `force`
    /// sobrescreve título existente (usado pelo menu "Gerar nome curto").
    pub async fn retitle(&self, id: TaskId) -> Result<(), OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        let prov = self.provider(&t.provider)?;
        self.retitle_inner(id, prov, true).await
    }

    async fn retitle_inner(
        &self,
        id: TaskId,
        prov: Arc<dyn AgentProvider>,
        force: bool,
    ) -> Result<(), OrchestratorError> {
        let Some(model) = prov.cheap_model() else {
            return if force {
                Err(OrchestratorError::InvalidModel(
                    "este agente não tem modelo barato configurado para titular".into(),
                ))
            } else {
                Ok(())
            };
        };
        let Some(t) = self.task(id) else {
            return Ok(());
        };
        if !force && t.title.is_some() {
            return Ok(());
        }
        // A primeira fala do agente é o que diz do que a conversa trata; os
        // eventos de ferramenta não ajudariam a nomear nada.
        let Some(resposta) = self.history(id).into_iter().find_map(|e| match e {
            AgentEvent::Text(t) if !t.trim().is_empty() => Some(t),
            _ => None,
        }) else {
            return if force {
                Err(OrchestratorError::NoSession)
            } else {
                Ok(())
            };
        };
        let cwd = t.workdir.clone().unwrap_or_else(|| t.project.clone());
        let opts = TurnOptions {
            model: Some(model),
            ..Default::default()
        };
        let spec = crate::permissions::apply_for(
            prov.task_command(
                &super::titler::prompt(&t.prompt, &resposta),
                &cwd,
                None,
                &opts,
            ),
            &t.project,
            self.git_levels(&t.project, t.mode),
            crate::permissions::PermissionMode::Restricted,
            crate::permissions::AccessMode::Normal,
        );
        let Some(titulo) = super::titler::run(spec, prov).await else {
            return if force {
                Err(OrchestratorError::Io(std::io::Error::other(
                    "não foi possível gerar o título",
                )))
            } else {
                Ok(())
            };
        };
        // A chamada leva segundos: se o usuário renomeou nesse meio-tempo, o
        // nome dele vale. Só o automático cede o lugar.
        if !force && self.task(id).is_some_and(|x| x.title.is_some()) {
            return Ok(());
        }
        self.publica_titulo(id, &titulo);
        Ok(())
    }

    /// Grava um título gerado e avisa a interface.
    fn publica_titulo(&self, id: TaskId, titulo: &str) {
        if self.grava_titulo(id, Some(titulo), true).is_ok() {
            // A lista de sessões se atualiza no `StateChanged`; sem reemitir, o
            // título só apareceria no próximo evento da tarefa.
            if let Some(t) = self.task(id) {
                self.emit_state(id, t.state);
            }
        }
    }

    /// Confere se o título automático ainda diz do que a conversa trata, a
    /// partir do pedido e da resposta mais recentes. O modelo responde
    /// [`super::titler::MANTER`] quando o assunto é o mesmo, e aí nada muda.
    ///
    /// Silencioso como o [`Self::autotitle`]: qualquer falha mantém o nome.
    /// Título posto à mão (antes ou durante a chamada) nunca é trocado.
    pub(crate) async fn reavaliar_titulo(&self, id: TaskId, prov: Arc<dyn AgentProvider>) {
        let Some(model) = prov.cheap_model() else {
            return;
        };
        let Some(t) = self.task(id) else { return };
        let (Some(atual), true) = (t.title.clone(), t.title_auto) else {
            return;
        };
        let Some((pedido, resposta)) = ultima_troca(&self.history(id)) else {
            return;
        };
        let cwd = t.workdir.clone().unwrap_or_else(|| t.project.clone());
        let opts = TurnOptions {
            model: Some(model),
            ..Default::default()
        };
        let spec = crate::permissions::apply_for(
            prov.task_command(
                &super::titler::prompt_reavaliar(&atual, &pedido, &resposta),
                &cwd,
                None,
                &opts,
            ),
            &t.project,
            self.git_levels(&t.project, t.mode),
            crate::permissions::PermissionMode::Restricted,
            crate::permissions::AccessMode::Normal,
        );
        let Some(novo) = super::titler::run(spec, prov).await else {
            return;
        };
        if super::titler::mantem(&novo, &atual) {
            return;
        }
        // Renomeado à mão enquanto a chamada rodava, ou título trocado por outro caminho.
        if !self
            .task(id)
            .is_some_and(|x| x.title_auto && x.title.as_deref() == Some(atual.as_str()))
        {
            return;
        }
        tracing::info!(task = id, "título reavaliado: o assunto mudou");
        self.publica_titulo(id, &novo);
    }

    /// Grava (se houver banco) e transmite um evento do agente. `turn` identifica
    /// o turno nas linhas de consumo (um turno com dois modelos grava duas linhas).
    fn record(&self, id: TaskId, task: &Task, turn: i64, ev: AgentEvent) {
        self.anotar_mural(id, &ev);
        audit_agent_event(id, task, &ev);
        self.anotar_fim_turno(id, &ev);
        self.enxame_brief(id, task, &ev);
        self.inner.painel.aplicar(id, &ev, crate::mural::agora());
        self.contar_em_voo(id, &ev);
        // Antes de qualquer `return` dos ramos abaixo. `BackgroundTasks` para
        // aqui: não é histórico nem tela.
        if !self.contar_segundo_plano(id, &ev) {
            return;
        }
        match &ev {
            AgentEvent::Session(s) => {
                let changed = {
                    let mut m = self.inner.tasks.lock().unwrap();
                    match m.get_mut(&id) {
                        Some(t) if t.session_id.as_deref() != Some(s) => {
                            t.session_id = Some(s.clone());
                            true
                        }
                        _ => false,
                    }
                };
                if !changed {
                    return; // não repete eventos de sessão
                }
                if let Some(db) = &self.inner.db {
                    let _ = db.set_task_session(id as i64, s);
                    // Ramo: a sessão própria chegou; os próximos turnos retomam ela, sem ramificar de novo.
                    let _ = db.set_setting(&super::todos::fork_key(id), None);
                }
            }
            AgentEvent::RateLimit {
                window,
                utilization,
                resets_at,
                status,
            } => {
                // Vale para a conta, não para a conversa: guarda o último de cada janela.
                // Guarda só o conteúdo, não o invólucro `{"RateLimit": …}`: é
                // neste formato que a interface lê os limites de volta.
                if let Some(db) = &self.inner.db {
                    let chave = rate_limit_key(&task.provider, window);
                    let anterior = db.get_setting(&chave).ok().flatten();
                    let info = serde_json::json!({
                        "window": window,
                        "utilization": manter_utilization(*utilization, *resets_at, anterior.as_deref()),
                        "resets_at": resets_at,
                        "status": status,
                    });
                    let _ = db.set_setting(&chave, Some(&info.to_string()));
                }
                let _ = self.inner.tx.send(OrchestratorEvent::Agent {
                    task: id,
                    event: ev,
                });
                return;
            }
            AgentEvent::ThinkingDelta(_) | AgentEvent::SubagentProgress { .. } => {
                let _ = self.inner.tx.send(OrchestratorEvent::Agent {
                    task: id,
                    event: ev,
                });
                return;
            }
            AgentEvent::TextDelta(_) => {
                // Texto parcial: só ao vivo, o `Text` completo é que fica no histórico.
                let _ = self.inner.tx.send(OrchestratorEvent::Agent {
                    task: id,
                    event: ev,
                });
                return;
            }
            AgentEvent::Context(c) => {
                // Só o último valor importa: fica na tarefa (e no banco), não no histórico.
                let mut c = c.clone();
                let model = self
                    .inner
                    .tasks
                    .lock()
                    .unwrap()
                    .get(&id)
                    .and_then(|t| t.model.clone())
                    .or_else(|| task.model.clone());
                crate::agents::context::resolve_window(&mut c, model.as_deref());
                if let Some(t) = self.inner.tasks.lock().unwrap().get_mut(&id) {
                    t.context = Some(c.clone());
                }
                if let Some(db) = &self.inner.db {
                    let _ = db.set_task_context(
                        id as i64,
                        &serde_json::to_string(&c).unwrap_or_default(),
                    );
                }
                let _ = self.inner.tx.send(OrchestratorEvent::Agent {
                    task: id,
                    event: AgentEvent::Context(c),
                });
                return;
            }
            // O agente principal marcou itens da lista do usuário como feitos.
            AgentEvent::Text(text) => {
                let nums = super::todos::marks(text);
                if !nums.is_empty() {
                    let mut list = self.todos(id);
                    if super::todos::apply_marks(&mut list, &nums) {
                        let _ = self.set_todos(id, list);
                    }
                }
            }
            // Compactou: o contexto passa a ser o resumo. Sem isso o valor antigo
            // (acima do limite) ficaria até o próximo pedido ao modelo e um turno
            // que falhasse antes dele compactaria de novo à toa.
            AgentEvent::Compacted { post_tokens, .. } if *post_tokens > 0 => {
                let c = {
                    let mut tasks = self.inner.tasks.lock().unwrap();
                    tasks
                        .get_mut(&id)
                        .and_then(|t| t.context.as_mut())
                        .map(|c| {
                            *c = crate::agents::context::ContextUsage {
                                input_tokens: *post_tokens,
                                model: c.model.clone(),
                                window: c.window,
                                ..Default::default()
                            };
                            c.clone()
                        })
                };
                if let (Some(c), Some(db)) = (c, &self.inner.db) {
                    let _ = db.set_task_context(
                        id as i64,
                        &serde_json::to_string(&c).unwrap_or_default(),
                    );
                }
            }
            AgentEvent::Usage(u) => {
                if let Some(db) = &self.inner.db {
                    let _ = db.insert_usage_turn(
                        id as i64,
                        &task.project.to_string_lossy(),
                        &task.provider,
                        u,
                        turn,
                    );
                }
            }
            _ => {}
        }
        if let Some(db) = &self.inner.db {
            let _ = db.insert_event_sub(id as i64, ev.kind(), &json(&ev), ev.subagent_id());
        }
        let _ = self.inner.tx.send(OrchestratorEvent::Agent {
            task: id,
            event: ev,
        });
    }

    /// Mural: toda ferramenta de arquivo que passa por `record` vira anotação,
    /// sem pedir nada à CLI. É o que alimenta o aviso do próximo turno.
    fn anotar_mural(&self, id: TaskId, ev: &AgentEvent) {
        if let AgentEvent::ToolUse { name, input } = ev.inner() {
            if let Some((claim, conflicts)) = crate::mural::global().note(
                id as i64,
                ev.subagent_id(),
                name,
                input,
                crate::mural::agora(),
            ) {
                let _ = self
                    .inner
                    .tx
                    .send(OrchestratorEvent::Mural { claim, conflicts });
            }
        }
    }

    /// Como o turno vai terminando, para a trilha e a caracterização.
    fn anotar_fim_turno(&self, id: TaskId, ev: &AgentEvent) {
        if let Some(f) = self.inner.fim_turno.lock().unwrap().get_mut(&id) {
            // Mexer em arquivo vale de qualquer agente; o resto, só do principal.
            if let AgentEvent::ToolUse { name, .. } = ev.inner() {
                f.mexeu |= mexe_em_arquivo(name);
            }
            if ev.subagent_id().is_none() {
                f.anotar(ev.inner());
            }
        }
    }

    /// Chamada em voo do turno principal: `ToolUse` abre, `ToolResult`
    /// fecha, `Result` zera. Só o agente principal conta — subagente que
    /// morre é o caso do `bg_live`, e um `Scoped` traz `subagent_id`.
    fn contar_em_voo(&self, id: TaskId, ev: &AgentEvent) {
        if ev.subagent_id().is_some() {
            return;
        }
        match ev.inner() {
            AgentEvent::ToolUse { .. } => {
                *self.inner.tool_voo.lock().unwrap().entry(id).or_default() += 1;
            }
            AgentEvent::ToolResult { .. } => {
                let mut m = self.inner.tool_voo.lock().unwrap();
                if let Some(n) = m.get_mut(&id) {
                    *n = n.saturating_sub(1);
                }
            }
            // Fim do turno: o que não devolveu até aqui não devolve mais.
            AgentEvent::Result { .. } => {
                self.inner.tool_voo.lock().unwrap().remove(&id);
            }
            _ => {}
        }
    }

    /// Contagem do trabalho em segundo plano. `false` = o evento acaba aqui
    /// (`BackgroundTasks`), sem ir ao histórico nem à tela.
    fn contar_segundo_plano(&self, id: TaskId, ev: &AgentEvent) -> bool {
        match ev.inner() {
            AgentEvent::BackgroundTasks { live } => {
                self.inner
                    .bg_live
                    .lock()
                    .unwrap()
                    .entry(id)
                    .or_default()
                    .listed = *live;
                return false;
            }
            // O fim de um subagente solto só chega pelo `task_notification`, que
            // pode cair num turno seguinte: é exatamente o trabalho que não se
            // pode matar no meio.
            AgentEvent::SubagentDetached { id: sub } => {
                self.inner
                    .bg_live
                    .lock()
                    .unwrap()
                    .entry(id)
                    .or_default()
                    .detached
                    .insert(sub.clone());
            }
            AgentEvent::SubagentEnd { id: sub, .. } => {
                let mut m = self.inner.bg_live.lock().unwrap();
                if let Some(w) = m.get_mut(&id) {
                    w.detached.remove(sub);
                }
            }
            _ => {}
        }
        true
    }

    /// Define o elenco do Enxame desta conversa. Vale do próximo turno em
    /// diante: o `--agents` é argumento de processo, e o turno em andamento já
    /// subiu com o elenco de antes.
    ///
    /// Não é persistido de propósito — ver o comentário em `Task::elenco`.
    pub fn set_elenco(
        &self,
        id: TaskId,
        papeis: Vec<crate::agents::elenco::Papel>,
    ) -> Result<(), OrchestratorError> {
        let mut tasks = self.inner.tasks.lock().unwrap();
        let t = tasks
            .get_mut(&id)
            .ok_or(OrchestratorError::UnknownTask(id))?;
        t.elenco = papeis;
        Ok(())
    }

    /// O elenco da conversa, como está agora.
    pub fn elenco(&self, id: TaskId) -> Vec<crate::agents::elenco::Papel> {
        self.inner
            .tasks
            .lock()
            .unwrap()
            .get(&id)
            .map(|t| t.elenco.clone())
            .unwrap_or_default()
    }

    /// Declara e encerra o `Brief` do papel conforme o subagente nasce e morre.
    ///
    /// É aqui, e não ao montar o `--agents`, porque declarar os papéis todos de
    /// uma vez seguraria terreno de quem nunca foi chamado: o principal pode
    /// usar dois de cinco, e os outros três bloqueariam arquivos sem ninguém
    /// trabalhando neles. O `subagent_type` do `SubagentStart` é o que liga o
    /// papel ao subagente que de fato nasceu.
    ///
    /// Choque não derruba o subagente — ele já está rodando, e matá-lo aqui
    /// seria pior que deixar a colisão aparecer. Vira recado no mural, que é
    /// onde o enxame resolve.
    fn enxame_brief(&self, id: TaskId, task: &Task, ev: &AgentEvent) {
        let elenco = &task.elenco;
        if elenco.is_empty() {
            return;
        }
        let m = crate::mural::global();
        let agora = crate::mural::agora();
        match ev {
            AgentEvent::SubagentStart {
                id: sub,
                subagent_type,
                ..
            } => {
                let Some(papel) = crate::agents::elenco::papel_de(elenco, subagent_type) else {
                    return;
                };
                if papel.arquivos.is_empty() {
                    return;
                }
                let quem = crate::mural::Quem::sub(id as i64, sub);
                let brief = crate::mural::Brief {
                    de: quem.clone(),
                    arquivos: papel.arquivos.clone(),
                    criterio: papel.criterio.clone(),
                    at: agora,
                };
                // O recado (brief aceito ou choque) não vira evento de tela: a
                // Fase 4 do Enxame, que desenha o mural, ainda não existe. Ele
                // chega a quem interessa pelo `aviso` do turno seguinte, que é
                // o caminho que já funciona.
                if let Err(choques) = m.declarar(brief) {
                    let texto = choques
                        .iter()
                        .map(|c| format!("{} invade {} de {}", c.meu, c.dele, c.com.nome()))
                        .collect::<Vec<_>>()
                        .join("; ");
                    m.postar(
                        quem,
                        vec![crate::mural::Alvo::Todos],
                        &format!("terreno em disputa: {texto}"),
                        agora,
                    );
                }
            }
            // O brief vale até o trabalho sair, não até o turno acabar — mas
            // subagente que terminou não segura mais nada.
            AgentEvent::SubagentEnd { id: sub, .. } => {
                m.encerrar_brief(&crate::mural::Quem::sub(id as i64, sub));
            }
            _ => {}
        }
    }

    /// Grava um evento do processo do turno: preenche o modelo do uso que veio
    /// sem ele (opencode: vale o da tarefa) e marca se algum modelo foi usado.
    fn record_turn_event(
        &self,
        id: TaskId,
        task: &Task,
        turn: i64,
        mut ev: AgentEvent,
        model: Option<&str>,
        used: &std::sync::atomic::AtomicBool,
    ) {
        if let AgentEvent::Usage(u) = &mut ev {
            if u.model.is_none() {
                u.model = model.map(str::to_string);
            }
        }
        if matches!(ev.inner(), AgentEvent::Usage(u) if !u.is_empty()) {
            used.store(true, Ordering::SeqCst);
        }
        self.record(id, task, turn, ev);
    }

    /// Quanto trabalho em segundo plano esta conversa tem de pé agora.
    /// Motivo da compactação em andamento (`size` ou `idle`), se houver.
    pub fn compacting(&self, id: TaskId) -> Option<String> {
        self.inner.compacting.lock().unwrap().get(&id).cloned()
    }

    fn background_live(&self, id: TaskId) -> usize {
        self.inner
            .bg_live
            .lock()
            .unwrap()
            .get(&id)
            .map_or(0, BackgroundWork::total)
    }

    /// Quantas chamadas de ferramenta do turno principal estão sem resultado.
    fn tool_in_flight(&self, id: TaskId) -> usize {
        self.inner
            .tool_voo
            .lock()
            .unwrap()
            .get(&id)
            .copied()
            .unwrap_or(0)
    }

    /// Zera a contagem da conversa e, se havia trabalho de pé, avisa no chat.
    /// Chamado por todo caminho que mata a árvore da CLI.
    fn warn_background_killed(&self, id: TaskId) {
        let live = self
            .inner
            .bg_live
            .lock()
            .unwrap()
            .remove(&id)
            .map_or(0, |w| w.total());
        let voo = self.inner.tool_voo.lock().unwrap().remove(&id).unwrap_or(0);
        if live == 0 && voo == 0 {
            return;
        }
        let mut partes = Vec::new();
        if live > 0 {
            let plural = if live == 1 {
                "tarefa encerrada"
            } else {
                "tarefas encerradas"
            };
            partes.push(format!("{live} {plural} em segundo plano"));
        }
        if voo > 0 {
            let plural = if voo == 1 {
                "chamada de ferramenta cortada"
            } else {
                "chamadas de ferramenta cortadas"
            };
            partes.push(format!("{voo} {plural} no meio"));
        }
        let ev = AgentEvent::Notice {
            level: "warn".into(),
            text: format!("{} junto com o processo do agente", partes.join(" e ")),
        };
        // Vai ao histórico, não só à tela. O descarte costuma acontecer *entre*
        // turnos (compactação, troca de opções, cancelamento sem ack), quando
        // ninguém está olhando: um aviso que só existe ao vivo some justamente
        // no caso que ele foi feito para cobrir. Sem tarefa conhecida resta a
        // transmissão — é o caminho da exclusão, onde não há histórico a gravar.
        match self.task(id) {
            Some(t) => {
                let turn = t.turns as i64;
                self.record(id, &t, turn, ev);
            }
            None => {
                let _ = self.inner.tx.send(OrchestratorEvent::Agent {
                    task: id,
                    event: ev,
                });
            }
        }
    }

    /// Remove o host da conversa e mata a árvore da CLI. Serve também em contexts
    /// síncronos (troca de provedor, exclusão): o kill roda numa task do runtime.
    fn discard_host(&self, id: TaskId) {
        // Matar a árvore leva junto shell em segundo plano e subagentes soltos.
        // Antes isso era silencioso: o usuário só descobria pelo silêncio, e o
        // turno seguinte ainda reabria a CLI como se nada tivesse acontecido.
        self.warn_background_killed(id);
        // Encerramento por decisão do Argus — o único jeito, fora falha real do
        // processo, de o host sair do ar (regra 3 da 4.7). Matar a árvore leva
        // junto o que estava em segundo plano, e `host_caiu` registra isso como
        // desconhecido: nenhum desses trabalhos devolveu resultado.
        self.inner
            .painel
            .host_caiu(id, "host descartado pelo Argus", crate::mural::agora());
        self.inner.painel.host_encerrado(id);
        self.inner.hosts.lock().unwrap().remove(&id);
        // Mata todo host já aberto nesta conversa, não só o que estava no mapa:
        // um pid que saiu do mapa por outro caminho ficava vivo até o Argus
        // fechar. `taskkill` num pid que já morreu é inofensivo.
        let pids = self
            .inner
            .host_pids
            .lock()
            .unwrap()
            .remove(&id)
            .unwrap_or_default();
        if pids.is_empty() {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                for pid in pids {
                    kill_pid(pid).await;
                }
            });
        }
    }

    /// Escolhe o modelo (quando pedido) e envia o prompt numa sessão ACP já aberta.
    async fn acp_send_prompt(
        host: &Arc<tokio::sync::Mutex<super::acp::AcpHost>>,
        session: &str,
        prompt: &str,
        model: Option<&str>,
    ) -> Result<(Option<String>, String), OrchestratorError> {
        let mut h = host.lock().await;
        let model_id = match model {
            Some(model) => {
                let id = h.new_id();
                let line = super::acp::set_model_line(&id, session, model);
                h.write_line(&line).await.map_err(OrchestratorError::Io)?;
                Some(id)
            }
            None => None,
        };
        let prompt_id = h.new_id();
        let line = super::acp::prompt_line(&prompt_id, session, prompt);
        h.write_line(&line).await.map_err(OrchestratorError::Io)?;
        Ok((model_id, prompt_id))
    }

    /// Turno ACP: uma sessão viva no mesmo processo, com perguntas que esperam
    /// resposta. Devolve o mesmo contrato de `run_turn` (estado + uso de modelo).
    async fn acp_turn(
        &self,
        task: &Task,
        spec: CommandSpec,
        prompt: &str,
        session: Option<&str>,
        workdir: &Path,
        opts: &TurnOptions,
        cancel: &Notify,
        timer: &crate::agentlog::TurnTimer,
        log: &crate::agentlog::TurnLog,
        turn: i64,
    ) -> Result<(TaskState, bool), OrchestratorError> {
        use super::acp::{self, Wire};
        let id = task.id;
        let existing = self.inner.acp_hosts.lock().unwrap().get(&id).cloned();
        let (host, host_novo) = match existing {
            Some(h) => {
                let pid = self.inner.acp_pids.lock().unwrap().get(&id).copied();
                log.line(
                    "meta",
                    &format!("host ACP reaproveitado do turno anterior (pid {pid:?})"),
                );
                (h, false)
            }
            None => {
                let t = std::time::Instant::now();
                log.line("cmd", &format!("{} {}", spec.program, spec.args.join(" ")));
                let h = self
                    .spawn_acp_host(&spec, id, workdir, session, log)
                    .await?;
                log.latency("host", t.elapsed().as_millis());
                (h, true)
            }
        };
        let rx = {
            let mut h = host.lock().await;
            h.set_log(log.clone());
            h.rx.take()
        };
        let Some(mut rx) = rx else {
            self.discard_acp_host(id);
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "host ACP sem leitor de saída",
            )));
        };
        // Num host vivo a sessão já existe: mandar `session/load` de novo faria
        // o ACP repetir o histórico na transcrição. Só abrimos sessão na primeira
        // vez (ou ao retomar um host recém-criado de uma tarefa com sessionId).
        let dirs =
            crate::attachments::dirs_for(&crate::attachments::root(), id, &[&task.prompt, prompt]);
        let (mut open_id, had_session) = {
            let mut h = host.lock().await;
            let sid = h.session.clone();
            // Só o host reaproveitado já tem a sessão viva dentro do processo.
            // Num host recém-aberto o `session_id` guardado é de um processo que
            // já morreu — o `opencode acp` não compartilha sessão com o serviço —
            // e mandar o prompt direto devolvia "session not found": a conversa
            // ficava quebrada para sempre. Host novo sempre abre a sessão.
            match sid.as_deref() {
                Some(_) if !host_novo => (None, true),
                _ => {
                    let open_id = h.new_id();
                    let retomar = session.or(sid.as_deref());
                    let line = match retomar {
                        Some(s) => acp::load_session_line(&open_id, s, workdir, &dirs),
                        None => acp::new_session_line(&open_id, workdir, &dirs),
                    };
                    // Sair daqui com `?` deixava o processo do opencode vivo e
                    // sem leitor (o `rx` já saiu do host): a conversa ficava
                    // presa e o host só morria quando o Argus fechasse.
                    if let Err(e) = h.write_line(&line).await {
                        drop(h);
                        self.discard_acp_host(id);
                        return Err(OrchestratorError::Io(e));
                    }
                    (Some(open_id), retomar.is_some())
                }
            }
        };
        log.line(
            "meta",
            &format!(
                "acp sessão {} ({}), prompt {}",
                open_id.as_deref().unwrap_or("-"),
                if had_session { "retomada" } else { "nova" },
                turn
            ),
        );
        let this = self.clone();
        let t = task.clone();
        let used = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // Mesmo motivo do `turn_model` dos outros caminhos: sem escolha no turno,
        // vale o modelo da tarefa, senão a linha de uso sai sem modelo.
        let model_out = opts.model.clone().or_else(|| task.model.clone());
        let mut prompt_id: Option<String> = None;
        let mut model_id: Option<String> = None;
        if open_id.is_none() {
            let sid = { host.lock().await.session.clone().unwrap_or_default() };
            if sid.is_empty() {
                self.discard_acp_host(id);
                return Err(OrchestratorError::Io(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "host ACP sem sessão",
                )));
            }
            let (mid, pid) =
                match Self::acp_send_prompt(&host, &sid, prompt, opts.model.as_deref()).await {
                    Ok(v) => v,
                    Err(e) => {
                        self.discard_acp_host(id);
                        return Err(e);
                    }
                };
            model_id = mid;
            prompt_id = Some(pid);
        }
        let mut ended = false;
        let mut cancelled = false;
        let mut eof = false;
        let mut was_cancelled = false;
        let mut stop_cancelled = false;
        let mut text = String::new();
        let mut saw_event = false;
        let mut cancel_deadline: Option<std::time::Instant> = None;
        // A abertura da sessão tem limite de tempo: no Windows o `opencode acp`
        // pode travar em `session/new` por um bug da CLI (issue #64686). Sem
        // isso o turno ficaria esperando para sempre, sem erro e sem log.
        let mut open_waiting = open_id.is_some();
        // Uma tentativa só: se a sessão nova também falhar, o erro vale.
        let mut tentou_sessao_nova = false;
        let open_deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut open_error: Option<String> = None;
        let mut last_usage = {
            let h = host.lock().await;
            h.last_usage
        };
        let init_id = {
            let h = host.lock().await;
            h.init_id.clone()
        };

        loop {
            let wire = if cancelled {
                let Some(deadline) = cancel_deadline else {
                    break;
                };
                let rest = deadline.saturating_duration_since(std::time::Instant::now());
                if rest.is_zero() {
                    log.line("meta", "cancel ACP sem resposta: host sera descartado");
                    break;
                }
                match tokio::time::timeout(rest, rx.recv()).await {
                    Ok(m) => m,
                    Err(_) => {
                        log.line(
                            "meta",
                            "cancel ACP sem resposta (timeout): host sera descartado",
                        );
                        break;
                    }
                }
            } else {
                tokio::select! {
                    m = rx.recv() => m,
                    _ = cancel.notified() => {
                        cancelled = true;
                        was_cancelled = true;
                        log.line("meta", "cancel: session/cancel enviado ao ACP");
                        let sid = { host.lock().await.session.clone() };
                        if let Some(sid) = sid {
                            let line = acp::cancel_line(&sid);
                            if let Err(e) = host.lock().await.write_line(&line).await {
                                log.line("err", &format!("falha ao enviar session/cancel: {e}"));
                            }
                        }
                        cancel_deadline = Some(std::time::Instant::now() + std::time::Duration::from_secs(8));
                        continue;
                    }
                    _ = tokio::time::sleep_until(tokio::time::Instant::from_std(open_deadline)), if open_waiting => {
                        open_error = Some("opencode acp não respondeu ao abrir a sessão (tempo esgotado). No Windows isso é um bug conhecido da CLI; use o provedor opencode padrão.".into());
                        break;
                    }
                }
            };
            let Some(wire) = wire else {
                eof = true;
                break;
            };
            let raw = match wire {
                Wire::Line(l) => l,
                Wire::Eof => {
                    eof = true;
                    break;
                }
            };
            if !saw_event {
                saw_event = true;
                log.latency("first_event", timer.elapsed_ms());
            }
            log.line("out", &raw);
            // O `id` do pedido pode ser número (opencode usa 0) ou string. Guarde
            // o valor original: responder "0" a um pedido com id 0 é descartado.
            let raw_id = serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .and_then(|v| v.get("id").cloned());
            let Some(msg) = acp::parse_message(&raw) else {
                continue;
            };
            match msg {
                acp::Message::Notification { method, params } if method == "session/update" => {
                    let update = params.get("update").unwrap_or(&params);
                    for ev in acp::update_events(update) {
                        if let AgentEvent::TextDelta(t) = &ev {
                            text.push_str(t);
                        }
                        this.record_turn_event(id, &t, turn, ev, model_out.as_deref(), &used);
                    }
                }
                acp::Message::Request {
                    id: req,
                    method,
                    params,
                } => {
                    let req_value = raw_id
                        .clone()
                        .unwrap_or_else(|| serde_json::Value::String(req.clone()));
                    let asks = match method.as_str() {
                        "session/request_permission" => acp::permission_ask(&req_value, &params)
                            .into_iter()
                            .collect::<Vec<_>>(),
                        "elicitation/create" => acp::elicitation_ask(&req_value, &params)
                            .into_iter()
                            .collect::<Vec<_>>(),
                        _ => Vec::new(),
                    };
                    if asks.is_empty() {
                        log.line("meta", &format!("pedido ACP sem tradução: {method}"));
                        continue;
                    }
                    for ask in asks {
                        log.line("ask", &format!("{req} {}", ask.parts[0].question));
                        {
                            let mut h = host.lock().await;
                            h.asks.insert(req.clone(), ask.clone());
                        }
                        this.inner
                            .acp_asks
                            .lock()
                            .unwrap()
                            .entry(id)
                            .or_default()
                            .push(ask.clone());
                        // O turno parou de verdade: a CLI não anda até a
                        // resposta. É o único ponto do Argus em que isso
                        // acontece — o cartão do claude aparece depois do fim
                        // do turno, e ali não há nada esperando.
                        this.inner
                            .painel
                            .permissao(id, None, true, crate::mural::agora());
                        this.record_turn_event(
                            id,
                            &t,
                            turn,
                            acp::ask_event(&ask),
                            model_out.as_deref(),
                            &used,
                        );
                    }
                }
                acp::Message::Response {
                    id: resp,
                    result,
                    error,
                } => {
                    if init_id.as_deref() == Some(resp.as_str()) {
                        if let Some(msg) = error {
                            log.line("err", &format!("initialize falhou: {msg}"));
                        } else {
                            {
                                let mut h = host.lock().await;
                                h.initialized = true;
                                h.init_id = None;
                            }
                            log.line("meta", "ACP inicializado");
                        }
                    } else if open_id.as_deref() == Some(resp.as_str()) {
                        open_waiting = false;
                        let achou = result
                            .get("sessionId")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string);
                        // A sessão gravada pode não existir mais no opencode (cada
                        // `opencode acp` tem as suas, e o processo anterior morreu).
                        // Abrir uma nova mantém a conversa utilizável: o que já foi
                        // dito continua no banco do Argus, só o contexto da CLI
                        // recomeça. Sem isso a conversa ficava inutilizável.
                        if achou.is_none() && had_session && !tentou_sessao_nova {
                            tentou_sessao_nova = true;
                            log.line(
                                "meta",
                                &format!(
                                    "sessão ACP não retomada ({}): abrindo uma nova",
                                    error.as_deref().unwrap_or("sem sessionId")
                                ),
                            );
                            let novo = { host.lock().await.new_id() };
                            let line = acp::new_session_line(&novo, workdir, &dirs);
                            if let Err(e) = host.lock().await.write_line(&line).await {
                                this.discard_acp_host(id);
                                return Err(OrchestratorError::Io(e));
                            }
                            open_id = Some(novo);
                            open_waiting = true;
                            continue;
                        }
                        let Some(sid) = achou else {
                            // Sem sessionId não há prompt para enviar: sair do loop
                            // evita esperar uma resposta que nunca vai chegar. O
                            // erro é gravado uma vez, no fim do turno.
                            open_error =
                                Some(error.unwrap_or_else(|| "session/new sem sessionId".into()));
                            break;
                        };
                        log.line("session", &sid);
                        {
                            let mut h = host.lock().await;
                            h.session = Some(sid.clone());
                            h.initialized = true;
                        }
                        this.record_turn_event(
                            id,
                            &t,
                            turn,
                            AgentEvent::Session(sid.clone()),
                            model_out.as_deref(),
                            &used,
                        );
                        let (mid, pline) =
                            match Self::acp_send_prompt(&host, &sid, prompt, opts.model.as_deref())
                                .await
                            {
                                Ok(v) => v,
                                Err(e) => {
                                    this.discard_acp_host(id);
                                    return Err(e);
                                }
                            };
                        model_id = mid;
                        prompt_id = Some(pline);
                        if cancelled {
                            let line = acp::cancel_line(&sid);
                            let _ = host.lock().await.write_line(&line).await;
                        }
                    } else if model_id.as_deref() == Some(resp.as_str()) {
                        if let Some(msg) = error {
                            log.line("err", &format!("set_config_option: {msg}"));
                        }
                    } else if prompt_id.as_deref() == Some(resp.as_str()) {
                        stop_cancelled =
                            result.get("stopReason").and_then(serde_json::Value::as_str)
                                == Some("cancelled");
                        if stop_cancelled {
                            self.inner.acp_keep.lock().unwrap().insert(id);
                        }
                        let events = acp::prompt_events(&result, &error, last_usage, was_cancelled);
                        let (input, output, _) = acp::prompt_usage(&result);
                        last_usage = Some((input, output));
                        {
                            let mut h = host.lock().await;
                            h.last_usage = last_usage;
                            h.asks.clear();
                            h.cancelled = false;
                        }
                        self.inner.acp_asks.lock().unwrap().remove(&id);
                        if !text.trim().is_empty() {
                            this.record_turn_event(
                                id,
                                &t,
                                turn,
                                AgentEvent::Text(text.trim().to_string()),
                                model_out.as_deref(),
                                &used,
                            );
                        }
                        for ev in events {
                            this.record_turn_event(id, &t, turn, ev, model_out.as_deref(), &used);
                        }
                        ended = true;
                        break;
                    } else {
                        log.line("out_other", &raw);
                    }
                }
                _ => {}
            }
        }
        if let Some(msg) = &open_error {
            log.line("err", msg);
            this.record_turn_event(
                id,
                &t,
                turn,
                AgentEvent::Result {
                    ok: false,
                    summary: msg.clone(),
                    cost: None,
                },
                model_out.as_deref(),
                &used,
            );
        }
        // Devolve o leitor: o próximo turno do mesmo host continua de onde parou.
        {
            let mut h = host.lock().await;
            if h.rx.is_none() {
                h.rx = Some(rx);
            }
        }
        let confirmed_cancel = was_cancelled && stop_cancelled && !eof;
        if ended && !eof && (!was_cancelled || confirmed_cancel) {
            if !confirmed_cancel {
                self.inner.acp_keep.lock().unwrap().remove(&id);
            }
            log.line(
                "meta",
                if confirmed_cancel {
                    "cancel ACP confirmado: host preservado"
                } else {
                    "turno ACP concluído"
                },
            );
        } else {
            if was_cancelled {
                log.line("meta", "cancel ACP sem confirmação: host descartado");
            }
            self.discard_acp_host(id);
        }
        log.latency("result", timer.elapsed_ms());
        let st = if let Some(msg) = open_error {
            TaskState::Failed(msg)
        } else if was_cancelled {
            TaskState::Cancelled
        } else if ended {
            // `Result { ok: false }` do ACP também é falha, mesmo com o
            // fim da sessão recebido e o host preservado.
            let falhou = self
                .inner
                .fim_turno
                .lock()
                .unwrap()
                .get(&id)
                .is_some_and(|f| f.ok == Some(false));
            if falhou {
                TaskState::Failed("o agente informou falha no turno".into())
            } else {
                TaskState::Completed
            }
        } else {
            TaskState::Failed("host ACP encerrou antes do resultado".into())
        };
        Ok((st, used.load(Ordering::SeqCst)))
    }

    async fn spawn_acp_host(
        &self,
        spec: &CommandSpec,
        id: TaskId,
        workdir: &Path,
        session: Option<&str>,
        log: &crate::agentlog::TurnLog,
    ) -> Result<Arc<tokio::sync::Mutex<super::acp::AcpHost>>, OrchestratorError> {
        use super::acp::{self, AcpHost, Wire};
        let mut cmd = build_command(spec, Some(workdir));
        #[cfg(unix)]
        cmd.process_group(0);
        #[cfg(windows)]
        cmd.creation_flags(0x0000_0200 | 0x0800_0000);
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        if let Some(pid) = child.id() {
            crate::procs::tracker().track(pid, crate::procs::Owner::Session(id));
        }
        crate::procs::tracker().track_dir(crate::procs::Owner::Session(id), workdir);
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "ACP sem stdin"))?;
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        let log_out = Arc::new(Mutex::new(log.clone()));
        let lp = log_out.clone();
        let le = log_out.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                lp.lock().unwrap_or_else(|e| e.into_inner()).line("out", &l);
                if tx.send(Wire::Line(l)).is_err() {
                    break;
                }
            }
            let _ = tx.send(Wire::Eof);
        });
        let this = self.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                le.lock().unwrap_or_else(|e| e.into_inner()).line("err", &l);
                if crate::agentlog::is_cli_log(&l) {
                    continue;
                }
                if let Some(db) = &this.inner.db {
                    let _ =
                        db.insert_event(id as i64, "Stderr", &json(&AgentEvent::Raw(l.clone())));
                }
                let _ = this
                    .inner
                    .tx
                    .send(OrchestratorEvent::Stderr { task: id, line: l });
            }
        });
        let mut host = AcpHost {
            child,
            stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
            rx: Some(rx),
            session: session.map(str::to_string),
            init_id: None,
            initialized: false,
            next_id: 0,
            last_usage: None,
            cancelled: false,
            asks: HashMap::new(),
            log: log_out.clone(),
        };
        let init = host.new_id();
        host.init_id = Some(init.clone());
        // `initialize` é obrigatório antes de qualquer sessão. A resposta é lida
        // no loop do turno; a CLI processa as mensagens na ordem recebida.
        let line = acp::initialize_line(&init);
        host.write_line(&line).await?;
        if let Some(pid) = host.child.id() {
            self.inner.acp_pids.lock().unwrap().insert(id, pid);
        }
        let host = Arc::new(tokio::sync::Mutex::new(host));
        self.inner
            .acp_hosts
            .lock()
            .unwrap()
            .insert(id, host.clone());
        Ok(host)
    }

    /// Sobe o processo que fica vivo entre turnos. As leituras de stdout e
    /// stderr começam já: pipe sem leitor trava a CLI.
    fn spawn_host(
        &self,
        spec: &CommandSpec,
        id: TaskId,
        workdir: &Path,
        key: HostKey,
        log: &crate::agentlog::TurnLog,
    ) -> Result<AgentHost, OrchestratorError> {
        let log_ref = Arc::new(Mutex::new(log.clone()));
        let mut cmd = build_command(spec, Some(workdir));
        #[cfg(unix)]
        cmd.process_group(0);
        // Grupo próprio no Windows permite interromper só a CLI com
        // CTRL_BREAK_EVENT. CREATE_NO_WINDOW evita que o Windows abra um
        // Windows Terminal visível para o host (que fica vivo entre turnos);
        // os outros spawns já usavam esse sinalizador.
        #[cfg(windows)]
        cmd.creation_flags(0x0000_0200 | 0x0800_0000); // CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        if let Some(pid) = child.id() {
            crate::procs::tracker().track(pid, crate::procs::Owner::Session(id));
            self.inner
                .host_pids
                .lock()
                .unwrap()
                .entry(id)
                .or_default()
                .push(pid);
        }
        crate::procs::tracker().track_dir(crate::procs::Owner::Session(id), workdir);
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "host sem stdin"))?;
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        let log_out = log_ref.clone();
        let waiters: ControlWaiters = Arc::new(Mutex::new(HashMap::new()));
        let waiters_out = waiters.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                log_out
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .line("out", &l);
                // Resposta a um pedido de controle do Argus: vai para quem espera.
                if let Some((rid, body)) = control_response_of(&l) {
                    let waiter = waiters_out
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&rid);
                    if let Some(w) = waiter {
                        let _ = w.send(body);
                        continue;
                    }
                }
                if tx.send(HostLine::Line(l)).is_err() {
                    break;
                }
            }
            let _ = tx.send(HostLine::Eof);
        });
        let this = self.clone();
        let log_err = log_ref.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                log_err
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .line("err", &l);
                if crate::agentlog::is_cli_log(&l) {
                    continue;
                }
                if let Some(db) = &this.inner.db {
                    let _ =
                        db.insert_event(id as i64, "Stderr", &json(&AgentEvent::Raw(l.clone())));
                }
                let _ = this
                    .inner
                    .tx
                    .send(OrchestratorEvent::Stderr { task: id, line: l });
            }
        });
        Ok(AgentHost {
            child,
            stdin: Arc::new(tokio::sync::Mutex::new(stdin)),
            lines: Mutex::new(Some(rx)),
            key,
            ack_capable: false,
            keep_on_cancel: false,
            log: log_ref,
            idle: None,
            permission_asks: HashMap::new(),
            control_waiters: waiters,
        })
    }

    /// Manda um pedido de controle ao host vivo e espera a resposta dele
    /// (`control_response` com o mesmo `request_id`). Err com a mensagem da
    /// CLI, ou "sem resposta" se ela não respondeu a tempo.
    async fn host_control(
        stdin: Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>,
        waiters: ControlWaiters,
        req_id: String,
        line: String,
        wait: std::time::Duration,
    ) -> Result<serde_json::Value, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        waiters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(req_id.clone(), tx);
        let sent = {
            let mut sin = stdin.lock().await;
            sin.write_all(format!("{line}\n").as_bytes()).await.is_ok() && sin.flush().await.is_ok()
        };
        let out = if !sent {
            Err("não deu para escrever no processo da CLI".to_string())
        } else {
            match tokio::time::timeout(wait, rx).await {
                Ok(Ok(body)) => control_outcome(&body),
                _ => Err("a CLI não respondeu a tempo".to_string()),
            }
        };
        waiters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&req_id);
        out
    }

    /// Entrega o leitor do host a um vigia enquanto a conversa está parada.
    /// O turno seguinte pede o leitor de volta por [`IdleWatch`].
    fn watch_idle(
        &self,
        id: TaskId,
        host: &Arc<Mutex<AgentHost>>,
        rx: mpsc::UnboundedReceiver<HostLine>,
        leftover: Vec<HostLine>,
        prov: Arc<dyn AgentProvider>,
    ) {
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let (back_tx, back_rx) = tokio::sync::oneshot::channel();
        host.lock().unwrap_or_else(|e| e.into_inner()).idle = Some(IdleWatch {
            stop: stop_tx,
            back: back_rx,
        });
        let this = self.clone();
        let host = host.clone();
        tokio::spawn(async move {
            this.idle_loop(id, host, rx, leftover, prov, stop_rx, back_tx)
                .await;
        });
    }

    /// Lê o host com a conversa parada. Linha de estado solta (fim de comando
    /// em segundo plano, limite de uso) vai ao histórico na hora. Quando a CLI
    /// começa um turno sozinha, ele vira um turno de segundo plano: a conversa
    /// fica "trabalhando", os eventos aparecem ao vivo e o `result` fecha.
    #[allow(clippy::too_many_arguments)]
    async fn idle_loop(
        &self,
        id: TaskId,
        host: Arc<Mutex<AgentHost>>,
        mut rx: mpsc::UnboundedReceiver<HostLine>,
        leftover: Vec<HostLine>,
        prov: Arc<dyn AgentProvider>,
        mut stop: tokio::sync::oneshot::Receiver<()>,
        back: tokio::sync::oneshot::Sender<HostReader>,
    ) {
        let mut queue: std::collections::VecDeque<HostLine> = leftover.into();
        let mut bg: Option<BgTurn> = None;
        let mut closed = false;
        loop {
            // Conversa ativa sem turno de segundo plano: é o turno do usuário
            // terminando ou começando. As linhas esperam — se ele pedir o
            // leitor, elas vão junto; se a conversa parar, são processadas aqui.
            let busy = bg.is_none() && self.task(id).is_some_and(|t| t.state.is_active());
            let msg = if !busy && !queue.is_empty() {
                queue.pop_front()
            } else {
                None
            };
            let Some(msg) = msg else {
                let cancel = bg.as_ref().map(|b| b.cancel.clone());
                let deadline = bg.as_ref().and_then(|b| b.cancel_deadline);
                tokio::select! {
                    biased;
                    _ = &mut stop => {
                        if let Some(b) = bg.take() {
                            b.log.line("meta", "turno de segundo plano entregue ao turno do usuario");
                        }
                        let _ = back.send((rx, queue.into()));
                        return;
                    }
                    _ = async {
                        match &cancel {
                            Some(c) => c.notified().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        let (pid, stdin) = {
                            let h = host.lock().unwrap_or_else(|e| e.into_inner());
                            (h.child.id(), h.stdin.clone())
                        };
                        if let Some(b) = bg.as_mut() {
                            if b.cancel_deadline.is_none() {
                                b.log.line("meta", "cancel: interrompendo o turno de segundo plano");
                                let mut sent_protocol = false;
                                let req_id = format!("argus-interrupt-{}", crate::mural::agora());
                                if let Some(line) = prov.host_interrupt_message(&req_id) {
                                    let mut sin = stdin.lock().await;
                                    if sin.write_all(format!("{line}\n").as_bytes()).await.is_ok() && sin.flush().await.is_ok() {
                                        b.log.line("meta", "cancel: interrupt enviado por control_request");
                                        sent_protocol = true;
                                    } else {
                                        b.log.line("meta", "cancel: falha ao enviar interrupt por control_request");
                                    }
                                }
                                if !sent_protocol {
                                    if let Some(pid) = pid {
                                        if !interrupt_host(pid).await {
                                            b.log.line("meta", "cancel: sinal de interrupt nao entregue ao host");
                                        }
                                    }
                                }
                                b.cancel_deadline = Some(tokio::time::Instant::now() + std::time::Duration::from_secs(5));
                            }
                        }
                    }
                    _ = async {
                        match deadline {
                            Some(d) => tokio::time::sleep_until(d).await,
                            None => std::future::pending().await,
                        }
                    } => {
                        // Sem `result` depois do interrupt: o host não é
                        // confiável, e o `finish` cancelado o descarta.
                        if let Some(b) = bg.take() {
                            b.log.line("meta", "cancel sem ack da CLI (timeout): host sera descartado");
                            self.end_bg_turn(id, b, TurnEnd::Cancelled, TaskState::Cancelled);
                        }
                        return;
                    }
                    _ = tokio::time::sleep(std::time::Duration::from_millis(100)), if busy => {}
                    m = rx.recv(), if !closed => {
                        let m = m.unwrap_or(HostLine::Eof);
                        if matches!(m, HostLine::Eof) {
                            closed = true;
                        }
                        queue.push_back(m);
                    }
                }
                continue;
            };
            let raw = match msg {
                HostLine::Line(l) => l,
                HostLine::Eof => {
                    match bg.take() {
                        Some(b) => {
                            let st =
                                TaskState::Failed("host da CLI encerrou antes do resultado".into());
                            self.end_bg_turn(id, b, TurnEnd::Exited { ok: false }, st);
                        }
                        // A CLI saiu com a conversa parada. Se foi o Argus que
                        // descartou, o host já saiu do mapa e não há o que fazer.
                        None => {
                            let ainda = self
                                .inner
                                .hosts
                                .lock()
                                .unwrap()
                                .get(&id)
                                .is_some_and(|h| Arc::ptr_eq(h, &host));
                            if ainda {
                                self.discard_host(id);
                            }
                        }
                    }
                    return;
                }
            };
            if prov.host_ack_id(&raw).is_some() {
                host.lock().unwrap_or_else(|e| e.into_inner()).ack_capable = true;
            }
            let ends = prov.host_turn_ended(&raw);
            let Some(task) = self.task(id) else { return };
            if bg.is_none() {
                if ends {
                    // `result` sem turno aberto aqui: o uso já foi contado (ou é
                    // de um turno que não vimos começar). Não vira evento.
                    host.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .log
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .line("out_stale_idle", &raw);
                    continue;
                }
                if !prov.host_turn_started(&raw) {
                    // Linha entre turnos (ex.: aviso de fim de subagente). Vai
                    // para o log do último turno, senão o diagnóstico não a vê.
                    host.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .log
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .line("out_idle", &raw);
                    for ev in prov.parse_line(&raw) {
                        self.record(id, &task, task.turns as i64, ev);
                    }
                    continue;
                }
                bg = Some(self.begin_bg_turn(id, &task, &host, &prov));
            }
            let Some(b) = bg.as_mut() else { continue };
            let evs = prov.parse_line(&raw);
            b.tracker.observe(&raw, &evs);
            for ev in b.tracker.transform(evs) {
                if let AgentEvent::PermissionRequest {
                    request,
                    input,
                    tool,
                    ..
                } = &ev
                {
                    host.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .permission_asks
                        .insert(
                            request.clone(),
                            PendingPermission {
                                input: input.clone(),
                                tool: tool.clone(),
                            },
                        );
                    self.inner
                        .painel
                        .permissao(id, None, true, crate::mural::agora());
                }
                let repeating = b.guard.observe(&ev);
                self.record_turn_event(id, &task, b.turn, ev, b.model.as_deref(), &b.used);
                if let Some(msg) = repeating {
                    let aviso = AgentEvent::Notice {
                        level: "warn".into(),
                        text: msg,
                    };
                    self.record_turn_event(id, &task, b.turn, aviso, b.model.as_deref(), &b.used);
                }
            }
            if ends {
                let Some(b) = bg.take() else { continue };
                let st = if b.cancel_deadline.is_some() {
                    // A CLI fechou o turno depois do interrupt: o processo
                    // continua bom para a conversa, como no turno comum.
                    host.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .keep_on_cancel = true;
                    TaskState::Cancelled
                } else {
                    TaskState::Completed
                };
                self.end_bg_turn(id, b, TurnEnd::Exited { ok: true }, st);
            }
        }
    }

    /// Abre o turno que a CLI começou sozinha: log próprio, cancelamento e o
    /// estado "trabalhando" na tela, como num turno pedido pelo usuário.
    fn begin_bg_turn(
        &self,
        id: TaskId,
        task: &Task,
        host: &Arc<Mutex<AgentHost>>,
        prov: &Arc<dyn AgentProvider>,
    ) -> BgTurn {
        let turn = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let log = crate::agentlog::TurnLog::new(&task.provider, id, turn);
        log.line(
            "meta",
            &format!(
                "provider={} task={} turn={} turno de segundo plano: a CLI comecou um turno sozinha cwd={}",
                task.provider,
                id,
                turn,
                task.workdir.as_ref().unwrap_or(&task.project).display()
            ),
        );
        host.lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_log(log.clone());
        let opts = self.turn_options(task);
        let model = self.turn_model(task, prov, &opts, task.session_id.as_deref());
        let cancel = self.new_cancel(id);
        self.set_state(id, TaskState::Running);
        BgTurn {
            turn,
            log,
            tracker: prov.turn_tracker(),
            guard: super::loop_guard::RepeatGuard::new(),
            used: std::sync::atomic::AtomicBool::new(false),
            model,
            cancel,
            cancel_deadline: None,
        }
    }

    /// Fecha o turno de segundo plano pelo mesmo `finish` do turno comum.
    fn end_bg_turn(&self, id: TaskId, mut b: BgTurn, end: TurnEnd, st: TaskState) {
        if let Some(task) = self.task(id) {
            for ev in b.tracker.finish(end) {
                self.record_turn_event(id, &task, b.turn, ev, b.model.as_deref(), &b.used);
            }
        }
        if b.used.load(Ordering::SeqCst) || st == TaskState::Cancelled {
            if let Some(x) = self.inner.tasks.lock().unwrap().get_mut(&id) {
                x.turns += 1;
            }
        }
        b.log.line(
            "meta",
            &format!("turno de segundo plano terminou: {}", st.to_db()),
        );
        self.finish(id, &b.cancel, st);
    }

    /// Turno num host persistente (abre um se ainda não houver). Mantém o mesmo
    /// contrato de `run_turn`: estado final e se algum modelo foi chamado.
    async fn host_turn(
        &self,
        task: &Task,
        prov: Arc<dyn AgentProvider>,
        spec: CommandSpec,
        prompt: &str,
        session: Option<&str>,
        workdir: &Path,
        opts: &TurnOptions,
        cancel: &Notify,
        timer: &crate::agentlog::TurnTimer,
        log: &crate::agentlog::TurnLog,
        turn: i64,
    ) -> Result<(TaskState, bool), OrchestratorError> {
        let id = task.id;
        let key = HostKey {
            provider: task.provider.clone(),
            workdir: workdir.to_path_buf(),
            session: session.map(str::to_string),
            opts: opts.clone(),
            perms: permission_args(&spec.args),
        };
        // Modelo, esforço, limites, acesso, cwd, sessão ou comandos liberados
        // diferentes: a CLI não muda isso em um processo vivo. Descarta e abre
        // outro com as novas opções.
        let stale_pid = {
            let hosts = self.inner.hosts.lock().unwrap();
            hosts.get(&id).and_then(|h| {
                let guard = h.lock().unwrap_or_else(|e| e.into_inner());
                (!guard.key.matches(&key))
                    .then(|| guard.child.id())
                    .flatten()
            })
        };
        if let Some(pid) = stale_pid {
            let bg = self.background_live(id);
            log.line("meta", &format!("host descartado: opcoes mudaram entre turnos (pid {pid:?}, {bg} em segundo plano)"));
            self.warn_background_killed(id);
            self.inner.hosts.lock().unwrap().remove(&id);
            kill_pid(pid).await;
        }
        let host = {
            let mut hosts = self.inner.hosts.lock().unwrap();
            if let Some(h) = hosts.get(&id) {
                let pid = h.lock().unwrap_or_else(|e| e.into_inner()).child.id();
                log.line(
                    "meta",
                    &format!("host reaproveitado do turno anterior (pid {pid:?})"),
                );
                h.clone()
            } else {
                let t = std::time::Instant::now();
                log.line("cmd", &format!("{} {}", spec.program, spec.args.join(" ")));
                let h = Arc::new(Mutex::new(self.spawn_host(&spec, id, workdir, key, log)?));
                hosts.insert(id, h.clone());
                log.latency("host", t.elapsed().as_millis());
                h
            }
        };
        let (rx, idle) = {
            let mut h = host.lock().unwrap_or_else(|e| e.into_inner());
            let taken = h.lines.lock().unwrap_or_else(|e| e.into_inner()).take();
            (taken, h.idle.take())
        };
        // Reaproveitar host não pode herdar pedidos de permissão do turno anterior.
        host.lock()
            .unwrap_or_else(|e| e.into_inner())
            .permission_asks
            .clear();
        // Entre turnos o leitor fica com o vigia ocioso: pede de volta, junto
        // com o que ele guardou enquanto este turno se preparava.
        let mut pending: std::collections::VecDeque<HostLine> = std::collections::VecDeque::new();
        let rx = match (rx, idle) {
            (Some(rx), _) => Some(rx),
            (None, Some(w)) => {
                let _ = w.stop.send(());
                match w.back.await {
                    Ok((rx, held)) => {
                        pending.extend(held);
                        Some(rx)
                    }
                    Err(_) => None,
                }
            }
            (None, None) => None,
        };
        let Some(mut rx) = rx else {
            // Turno anterior abortou sem devolver o leitor: o host não é confiável.
            log.line("meta", "host sem leitor de saida");
            self.discard_host(id);
            return Err(OrchestratorError::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "host da CLI sem leitor de saída",
            )));
        };
        let stdin = {
            let h = host.lock().unwrap_or_else(|e| e.into_inner());
            h.stdin.clone()
        };
        let ack_capable = {
            let h = host.lock().unwrap_or_else(|e| e.into_inner());
            h.ack_capable
        };
        let host_pid = {
            let h = host.lock().unwrap_or_else(|e| e.into_inner());
            h.child.id()
        };
        // As leituras do processo escrevem no log deste turno, não no da primeira
        // vez em que o host foi aberto (bug A do relatório de validação).
        {
            let h = host.lock().unwrap_or_else(|e| e.into_inner());
            h.set_log(log.clone());
        }
        let mut message_id = host_message_id(id, turn);
        let line = prov.host_message(prompt, &message_id);
        {
            let mut sin = stdin.lock().await;
            if let Err(e) = sin.write_all(format!("{line}\n").as_bytes()).await {
                self.discard_host(id);
                return Err(e.into());
            }
            let _ = sin.flush().await;
        }
        let this = self.clone();
        let t = task.clone();
        let used_model = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let used = used_model.clone();
        // Sem modelo escolhido no turno, o uso herda o padrao do provedor: a
        // linha de custo do opencode saia sempre sem modelo (bug da validacao).
        let turn_model = self.turn_model(task, &prov, opts, session);
        let model_out = turn_model.clone();
        let tracker = Arc::new(Mutex::new(prov.turn_tracker()));
        let tracker_out = tracker.clone();
        let prov_out = prov.clone();
        let log_out = log.clone();
        let timer_out = *timer;
        let mut guard = super::loop_guard::RepeatGuard::new();
        let mut saw_event = false;
        let mut ended = false;
        let mut cancelled = false;
        let mut eof = false;
        let mut cancel_acknowledged = false;
        let mut cancel_deadline: Option<std::time::Instant> = None;
        // Só reutiliza o host com prova de que o `result` é deste comando:
        // `user_message_uuids` (CLI que correlaciona) ou o `command_uuid`
        // devolvido no `command_lifecycle` (claude 2.1.220). Sem prova, um
        // result de segundo plano poderia fechar o próximo turno.
        let mut correlated = false;
        let mut acknowledged = false;
        let mut saw_lifecycle = ack_capable;
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum AutoCompactPhase {
            UserTurn,
            Compact,
            Continue,
        }
        let mut auto_compact_phase = AutoCompactPhase::UserTurn;
        let mut auto_compact_due = false;
        let mut compact_interrupt_sent = false;
        let auto_compact_limit = self.autocompact_limit();

        loop {
            let msg = if let Some(m) = pending.pop_front() {
                Some(m)
            } else if cancelled {
                // Depois do interrupt, continua lendo só até a CLI confirmar que
                // parou o comando (ou dar timeout). O host continua vivo se houver
                // confirmação: encerrar o processo aqui mataria os subagentes.
                let Some(deadline) = cancel_deadline else {
                    break;
                };
                let rest = deadline.saturating_duration_since(std::time::Instant::now());
                if rest.is_zero() {
                    log_out.line("meta", "cancel sem ack da CLI: host sera descartado");
                    break;
                }
                match tokio::time::timeout(rest, rx.recv()).await {
                    Ok(m) => m,
                    Err(_) => {
                        log_out.line(
                            "meta",
                            "cancel sem ack da CLI (timeout): host sera descartado",
                        );
                        break;
                    }
                }
            } else {
                tokio::select! {
                    m = rx.recv() => m,
                    _ = cancel.notified() => {
                        cancelled = true;
                        log_out.line("meta", "cancel: interrompendo o comando deste turno");
                        let mut sent_protocol = false;
                        let req_id = format!("argus-interrupt-{}", crate::mural::agora());
                        if let Some(line) = prov_out.host_interrupt_message(&req_id) {
                            let stdin = { host.lock().unwrap_or_else(|e| e.into_inner()).stdin.clone() };
                            let mut sin = stdin.lock().await;
                            if sin.write_all(format!("{line}\n").as_bytes()).await.is_ok() && sin.flush().await.is_ok() {
                                log_out.line("meta", "cancel: interrupt enviado por control_request");
                                sent_protocol = true;
                            } else {
                                log_out.line("meta", "cancel: falha ao enviar interrupt por control_request");
                            }
                        }
                        if !sent_protocol {
                            if let Some(pid) = host_pid {
                                if !interrupt_host(pid).await {
                                    log_out.line("meta", "cancel: sinal de interrupt nao entregue ao host");
                                }
                            }
                        }
                        cancel_deadline = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
                        continue;
                    }
                }
            };
            let Some(msg) = msg else {
                eof = true;
                break;
            };
            let raw = match msg {
                HostLine::Line(l) => l,
                HostLine::Eof => {
                    eof = true;
                    break;
                }
            };
            if !saw_event {
                saw_event = true;
                log_out.latency("first_event", timer_out.elapsed_ms());
            }
            // A linha já foi gravada por quem lê o stdout do host (`spawn_host`),
            // que é por onde toda linha passa. Gravar de novo aqui escrevia o
            // turno inteiro em dobro — num turno com print colado, dois blocos
            // base64 de 115 KB para a mesma saída.
            if let Some(id) = prov_out.host_ack_id(&raw) {
                saw_lifecycle = true;
                if id == message_id {
                    acknowledged = true;
                } else {
                    log_out.line("ack_stale", &raw);
                }
                let mut h = host.lock().unwrap_or_else(|e| e.into_inner());
                h.ack_capable = true;
            }
            if let Some(id) = prov_out.host_cancel_ack_id(&raw) {
                if id == message_id {
                    cancel_acknowledged = true;
                    log_out.line("cancel_acknowledged", &raw);
                } else {
                    log_out.line("cancel_ack_stale", &raw);
                }
            }
            let ends_turn = prov_out.host_turn_ended(&raw);
            if ends_turn {
                match prov_out.host_result_message_ids(&raw) {
                    // Result de outro prompt (background ou atrasado): não
                    // pode virar evento do turno atual.
                    Some(ids) if !ids.iter().any(|x| x == &message_id) => {
                        log_out.line("out_stale", &raw);
                        continue;
                    }
                    Some(_) => correlated = true,
                    // A CLI fala lifecycle mas não confirmou este comando:
                    // é result de segundo plano, não fecha o turno.
                    None if saw_lifecycle && !acknowledged => {
                        log_out.line("out_stale_no_ack", &raw);
                        continue;
                    }
                    // CLI antiga sem `user_message_uuids` nem lifecycle: aceita
                    // o result para não travar, mas não reutiliza o host.
                    None if !acknowledged => {
                        log_out.line("out_no_correlation", &raw);
                    }
                    // O lifecycle confirmou o comando: o result é deste turno.
                    None => {
                        correlated = true;
                        log_out.line("out_acknowledged", &raw);
                    }
                }
            }
            let evs = prov_out.parse_line(&raw);
            let evs = {
                let mut tr = tracker_out.lock().unwrap_or_else(|e| e.into_inner());
                tr.observe(&raw, &evs);
                tr.transform(evs)
            };
            let mut result_ok = None;
            for ev in evs {
                if let AgentEvent::PermissionRequest {
                    request,
                    input,
                    tool,
                    ..
                } = &ev
                {
                    host.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .permission_asks
                        .insert(
                            request.clone(),
                            PendingPermission {
                                input: input.clone(),
                                tool: tool.clone(),
                            },
                        );
                    this.inner
                        .painel
                        .permissao(id, None, true, crate::mural::agora());
                }
                if let AgentEvent::Context(ctx) = ev.inner() {
                    if auto_compact_phase == AutoCompactPhase::UserTurn
                        && auto_compact_limit > 0
                        && ctx.total() >= auto_compact_limit
                    {
                        auto_compact_due = true;
                    }
                }
                let principal_tool_result = auto_compact_phase == AutoCompactPhase::UserTurn
                    && ev.subagent_id().is_none()
                    && matches!(ev.inner(), AgentEvent::ToolResult { .. });
                if let AgentEvent::Result { ok, .. } = ev.inner() {
                    result_ok = Some(*ok);
                }
                let repeating = guard.observe(&ev);
                this.record_turn_event(id, &t, turn, ev, model_out.as_deref(), &used);
                if let Some(msg) = repeating {
                    this.record_turn_event(
                        id,
                        &t,
                        turn,
                        AgentEvent::Notice {
                            level: "warn".into(),
                            text: msg,
                        },
                        model_out.as_deref(),
                        &used,
                    );
                }
                if principal_tool_result
                    && auto_compact_due
                    && !compact_interrupt_sent
                    && this.tool_in_flight(id) == 0
                {
                    let request = format!("argus-autocompact-{}", crate::mural::agora());
                    let interrupt = prov_out.host_interrupt_message(&request);
                    if let Some(line) = interrupt {
                        let mut sin = stdin.lock().await;
                        if sin.write_all(format!("{line}\n").as_bytes()).await.is_ok()
                            && sin.flush().await.is_ok()
                        {
                            compact_interrupt_sent = true;
                            log_out.line(
                                "meta",
                                "contexto acima do limite: interrupt enviado após a ferramenta",
                            );
                        } else {
                            log_out.line(
                                "meta",
                                "falha ao enviar interrupt para compactação automática",
                            );
                        }
                    } else {
                        log_out.line(
                            "meta",
                            "provedor não aceita interrupt para compactação automática",
                        );
                    }
                }
            }
            if ends_turn {
                match auto_compact_phase {
                    AutoCompactPhase::UserTurn if compact_interrupt_sent && correlated => {
                        this.record_turn_event(
                            id,
                            &t,
                            turn,
                            AgentEvent::Compacting {
                                reason: "size".into(),
                            },
                            model_out.as_deref(),
                            &used,
                        );
                        auto_compact_phase = AutoCompactPhase::Compact;
                        auto_compact_due = false;
                        message_id = host_message_id(id, turn);
                        correlated = false;
                        acknowledged = false;
                        let line = prov_out.host_message("/compact", &message_id);
                        let mut sin = stdin.lock().await;
                        if sin.write_all(format!("{line}\n").as_bytes()).await.is_err()
                            || sin.flush().await.is_err()
                        {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::BrokenPipe,
                                "não foi possível iniciar a compactação automática",
                            )
                            .into());
                        }
                        log_out.line("meta", "compactação automática no meio do turno");
                        continue;
                    }
                    AutoCompactPhase::Compact if correlated && result_ok == Some(true) => {
                        auto_compact_phase = AutoCompactPhase::Continue;
                        message_id = host_message_id(id, turn);
                        correlated = false;
                        acknowledged = false;
                        let line = prov_out.host_message(
                            "Continue de onde parou, concluindo o pedido original. Não repita o que já foi feito.",
                            &message_id,
                        );
                        let mut sin = stdin.lock().await;
                        if sin.write_all(format!("{line}\n").as_bytes()).await.is_err()
                            || sin.flush().await.is_err()
                        {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::BrokenPipe,
                                "não foi possível retomar após a compactação",
                            )
                            .into());
                        }
                        log_out.line("meta", "turno retomado após compactação automática");
                        continue;
                    }
                    _ => {
                        ended = true;
                        break;
                    }
                }
            }
            if cancelled && cancel_acknowledged {
                break;
            }
        }
        // A CLI pode acordar sozinha depois do result (trabalho em segundo plano)
        // e imprimir outro. O que já chegou vai para o vigia ocioso, que mostra
        // esse turno como turno de segundo plano; o próximo turno do usuário
        // não lê mais esse result como se fosse dele.
        let mut leftover = Vec::new();
        while let Ok(extra) = rx.try_recv() {
            match extra {
                HostLine::Line(l) => {
                    log_out.line("out_extra", &l);
                    leftover.push(HostLine::Line(l));
                }
                HostLine::Eof => {
                    eof = true;
                    break;
                }
            }
        }
        let cancel_confirmed =
            cancelled && host_survives_cancel(cancel_acknowledged, ended, correlated, eof);
        if cancelled && !cancel_confirmed {
            log.line("meta", "cancel sem confirmacao: host descartado");
        }
        let keep = (ended && !eof && !cancelled && correlated) || cancel_confirmed;
        if ended && !correlated && !cancel_confirmed {
            log.line("meta", "result sem correlacao: host descartado");
        }
        if keep {
            self.watch_idle(id, &host, rx, leftover, prov.clone());
            if cancel_confirmed {
                let mut h = host.lock().unwrap_or_else(|e| e.into_inner());
                h.keep_on_cancel = true;
                log.line("meta", "cancel confirmado: host preservado");
            }
        } else {
            // Sem prova de que a CLI parou o comando, o host não é confiável:
            // mata a árvore e o próximo turno retoma com `--resume`.
            self.discard_host(id);
        }
        log.latency("result", timer.elapsed_ms());
        let end = if cancelled {
            TurnEnd::Cancelled
        } else if ended {
            TurnEnd::Exited { ok: true }
        } else {
            TurnEnd::Exited { ok: false }
        };
        let tail = tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .finish(end);
        for ev in tail {
            self.record_turn_event(id, task, turn, ev, turn_model.as_deref(), &used_model);
        }
        let st = if cancelled {
            TaskState::Cancelled
        } else if ended {
            // O `result` ter chegado não basta: a CLI pode informar falha nele
            // (modelo inexistente, por exemplo) e manter o host vivo. A mesma
            // regra do turno por processo vale aqui.
            let falhou = self
                .inner
                .fim_turno
                .lock()
                .unwrap()
                .get(&id)
                .is_some_and(|f| f.ok == Some(false));
            if falhou {
                TaskState::Failed("o agente informou falha no turno".into())
            } else {
                TaskState::Completed
            }
        } else {
            TaskState::Failed("host da CLI encerrou antes do resultado".into())
        };
        Ok((st, used_model.load(Ordering::SeqCst)))
    }

    /// Roda um turno. Devolve o estado final e se algum modelo foi usado (houve
    /// consumo): um comando de barra resolvido pela própria CLI devolve `false`.
    async fn run_turn(
        &self,
        task: &Task,
        prov: Arc<dyn AgentProvider>,
        prompt: &str,
        session: Option<&str>,
        workdir: &Path,
        opts: &TurnOptions,
        cancel: &Notify,
    ) -> Result<(TaskState, bool), OrchestratorError> {
        let id = task.id;
        // Relógio do turno: os tempos vão só para o arquivo de log, nunca para
        // a conversa. Mede a montagem, o spawn, o primeiro evento e o fim.
        let timer = crate::agentlog::TurnTimer::new();
        // Identifica o turno nas linhas de consumo: uma tarefa roda um turno por vez.
        let turn = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        // Log bruto deste turno, sempre ligado. Antes do retrato: a espera do
        // git tem linha própria (`snapshot_ms`) e não fica escondida em `prepare`.
        let log = crate::agentlog::TurnLog::new(&task.provider, id, turn);
        // ACP é um caminho próprio: a pergunta ao vivo precisa de um processo
        // que espere a resposta do usuário, não de um `run` não-interativo.
        if prov.acp() {
            let spec = crate::permissions::apply_for(
                prov.task_command(prompt, workdir, session, opts),
                &task.project,
                self.git_levels(&task.project, task.mode),
                self.permission_mode(&task.project),
                opts.access,
            );
            log.latency("prepare", timer.elapsed_ms());
            log.line(
                "meta",
                &format!(
                    "provider={} task={} turn={} cwd={}",
                    task.provider,
                    id,
                    turn,
                    workdir.display()
                ),
            );
            // A linha `cmd` sai dentro do `acp_turn`, só quando há spawn de
            // verdade: aqui ela registrava processo que o turno não abriu
            // sempre que o host do turno anterior foi reaproveitado.
            return self
                .acp_turn(
                    task, spec, prompt, session, workdir, opts, cancel, &timer, &log, turn,
                )
                .await;
        }
        // Ponto de retorno: a pasta como estava antes deste pedido.
        let t_snapshot = std::time::Instant::now();
        let n = self.user_count(id);
        let wd = workdir.to_path_buf();
        let retrato = tokio::task::spawn_blocking(move || crate::checkpoints::snapshot(&wd, id, n))
            .await
            .ok()
            .flatten();
        log.latency("snapshot", t_snapshot.elapsed().as_millis());
        if let Some(r) = retrato.filter(|r| r.pulados.arquivos > 0) {
            let p = &r.pulados;
            log.line(
                "meta",
                &format!(
                    "retrato parcial: {} arquivos novos fora ({} bytes) em {}",
                    p.arquivos,
                    p.bytes,
                    p.prefixos.iter().cloned().collect::<Vec<_>>().join(", ")
                ),
            );
            self.record(
                id,
                task,
                turn,
                AgentEvent::Notice {
                    level: "warn".into(),
                    text: aviso_retrato_parcial(p),
                },
            );
        }
        prov.begin_turn(session);
        // Recado do mural antes do pedido: é por aqui que um agente fica sabendo
        // que outro está no mesmo arquivo. Fora de turno de comando (`/compact`),
        // que não é conversa, e só quando há alguém mais no campo.
        let com_mural;
        let aviso = if prompt.starts_with('/') {
            None
        } else {
            // Diferença da caracterização do turno anterior vai na frente, junto do mural.
            let carac = self.inner.carac_recado.lock().unwrap().remove(&id);
            let mural = crate::mural::global().aviso(id as i64, crate::mural::agora());
            match (carac, mural) {
                (Some(c), Some(m)) => Some(format!("{c}\n\n{m}")),
                (c, m) => c.or(m),
            }
        };
        let prompt = match aviso {
            Some(aviso) => {
                com_mural = format!("{aviso}\n\n{prompt}");
                com_mural.as_str()
            }
            None => prompt,
        };
        // stdout (eventos) e stderr (logs da CLI) vão para o mesmo arquivo do
        // retrato, fora da conversa: é o que permite investigar os defeitos do
        // opencode sem repetir a execução.
        // Provedor com host mantém o processo vivo entre turnos; os demais seguem
        // com um spawn por turno, exatamente como antes.
        let host_spec = prov.host_command(workdir, session, opts);
        let using_host = host_spec.is_some();
        let spec = host_spec.unwrap_or_else(|| prov.task_command(prompt, workdir, session, opts));
        // Comandos de shell liberados: o padrão (git de leitura, inspeção), os níveis
        // de git do projeto neste modo e a lista "Comandos permitidos" do projeto.
        let levels = self.git_levels(&task.project, task.mode);
        let mode = self.permission_mode(&task.project);
        let mut spec =
            crate::permissions::apply_for(spec, &task.project, levels, mode, opts.access);
        // O opencode roda no serviço compartilhado: as regras vão na sessão, não
        // numa config que o serviço já iniciado não leria. A sessão nova é criada
        // aqui para que o `--session` vá no comando; a CLI oficial cuida do token.
        // Sem regras o turno não começa: rodar seria fail open.
        if !using_host && super::opencode_session::applies(&spec) {
            let rules = crate::permissions::opencode_session_rules(
                &task.project,
                levels,
                mode,
                opts.access,
            );
            let t_session = std::time::Instant::now();
            match super::opencode_session::ensure_session(session, workdir, &rules) {
                Ok(sid) => {
                    log.latency("session", t_session.elapsed().as_millis());
                    if !spec.args.iter().any(|a| a == "--session") {
                        spec.args.push("--session".into());
                        spec.args.push(sid);
                    }
                }
                Err(e) => {
                    let msg = format!("não foi possível preparar a sessão do opencode: {e}");
                    log.line("err", &msg);
                    return Err(OrchestratorError::Io(std::io::Error::other(msg)));
                }
            }
        }
        // Os anexos do chat ficam fora da pasta de trabalho: libera a leitura deles.
        let mut dirs =
            crate::attachments::dirs_for(&crate::attachments::root(), id, &[&task.prompt, prompt]);
        // Preferências, memória e notas de projeto: o aviso de sistema aponta
        // `<raiz>/_Argus` e `<raiz>/<Projeto>.md`. A raiz inteira fica legível
        // (decisão do usuário), para a nota do projeto e as outras do vault.
        // Codex e gemini liberam com escrita: para eles, só a pasta `_Argus`.
        if crate::memory::for_project(&task.project).is_some() {
            if let Some(root) = crate::memory::root() {
                let claude = Path::new(&spec.program)
                    .file_stem()
                    .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("claude"));
                dirs.push(if claude {
                    root
                } else {
                    crate::memory::dir(&root)
                });
            }
        }
        // Chat geral: a raiz do disco fica legível (o turno é sempre Planejar).
        if crate::chat_geral::is(&task.project) {
            dirs.extend(crate::chat_geral::read_dirs(&spec.program));
        }
        let spec = crate::attachments::apply_add_dirs(spec, &dirs);
        // Celulares Android: MCP do Screen-Mirror, se configurado e ligado.
        // Cronometrado à parte: é a etapa que mais pode esperar um servidor
        // externo (o `MCP_TIMEOUT` da CLI) e por isso merece linha própria.
        let t_mcp = std::time::Instant::now();
        let spec = crate::devices::apply_agent_mcp(spec, workdir);
        log.latency("mcp", t_mcp.elapsed().as_millis());
        log.latency("prepare", timer.elapsed_ms());
        log.line(
            "meta",
            &format!(
                "provider={} task={} turn={} cwd={}",
                task.provider,
                id,
                turn,
                workdir.display()
            ),
        );
        // No caminho do host a linha `cmd` sai em `host_turn`, e só quando um
        // processo é mesmo criado: registrar aqui sugeria um spawn que não houve
        // quando o host do turno anterior foi reaproveitado.
        if using_host {
            return self
                .host_turn(
                    task, prov, spec, prompt, session, workdir, opts, cancel, &timer, &log, turn,
                )
                .await;
        }
        log.line("cmd", &format!("{} {}", spec.program, spec.args.join(" ")));
        let mut cmd = build_command(&spec, Some(workdir));
        #[cfg(unix)]
        cmd.process_group(0); // permite matar a árvore inteira no cancelamento
        let t_spawn = std::time::Instant::now();
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .stdin(if spec.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .kill_on_drop(true)
            .spawn()?;
        log.latency("spawn", t_spawn.elapsed().as_millis());
        if let Some(pid) = child.id() {
            crate::procs::tracker().track(pid, crate::procs::Owner::Session(id));
        }
        // Agente que executa comandos por um daemon próprio (opencode) deixa o
        // servidor fora da árvore do processo lançado aqui: a pasta de trabalho
        // é o que permite reconhecê-lo mesmo assim.
        crate::procs::tracker().track_dir(crate::procs::Owner::Session(id), workdir);

        if let (Some(mut sin), Some(text)) = (child.stdin.take(), spec.stdin.clone()) {
            tokio::spawn(async move {
                let _ = sin.write_all(text.as_bytes()).await;
                let _ = sin.shutdown().await; // fecha o stdin (EOF)
            });
        }

        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let this = self.clone();
        let t = task.clone();
        let used_model = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let used = used_model.clone();
        // Sem modelo escolhido no turno, o uso herda o padrao do provedor: a
        // linha de custo do opencode saia sempre sem modelo (bug da validacao).
        let turn_model = self.turn_model(task, &prov, opts, session);
        // Acompanha o processo para completar o que a CLI não imprimiu (uso de
        // turno cancelado, resultado que faltou). Compartilhado com a leitura.
        let tracker = Arc::new(std::sync::Mutex::new(prov.turn_tracker()));
        let tracker_out = tracker.clone();
        let model_out = turn_model.clone();
        let log_out = log.clone();
        let log_err = log.clone();
        let log_first = log.clone();
        let first_timer = timer;
        // Provedor de turno único: o `Result` do agente principal avisa que o
        // turno acabou, sem esperar a CLI sair (ver `turn_ends_on_result`).
        let (fim_tx, fim_rx) = if prov.turn_ends_on_result() {
            let (tx, rx) = mpsc::unbounded_channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let out_task = tokio::spawn(async move {
            let mut guard = super::loop_guard::RepeatGuard::new();
            let mut lines = BufReader::new(stdout).lines();
            let mut saw_event = false;
            while let Ok(Some(l)) = lines.next_line().await {
                if !saw_event {
                    saw_event = true;
                    log_first.latency("first_event", first_timer.elapsed_ms());
                }
                log_out.line("out", &l);
                let evs = prov.parse_line(&l);
                let evs = {
                    let mut tr = tracker_out.lock().unwrap_or_else(|e| e.into_inner());
                    tr.observe(&l, &evs);
                    tr.transform(evs)
                };
                for ev in evs {
                    if let Some(tx) = &fim_tx {
                        match ev.inner() {
                            AgentEvent::Result { .. } if ev.subagent_id().is_none() => {
                                let _ = tx.send(Fim::Resultado);
                            }
                            AgentEvent::BackgroundTasks { .. } => {
                                let _ = tx.send(Fim::Fundo);
                            }
                            _ => {}
                        }
                    }
                    // Repetição avisa e segue: o turno continua, e quem para é o
                    // usuário pelo "Interromper".
                    let repeating = guard.observe(&ev);
                    this.record_turn_event(id, &t, turn, ev, model_out.as_deref(), &used);
                    if let Some(msg) = repeating {
                        this.record_turn_event(
                            id,
                            &t,
                            turn,
                            AgentEvent::Notice {
                                level: "warn".into(),
                                text: msg,
                            },
                            model_out.as_deref(),
                            &used,
                        );
                    }
                }
            }
        });
        let this = self.clone();
        let err_task = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                log_err.line("err", &l);
                // `--print-logs` enche o stderr de linhas `timestamp=... level=...`.
                // Elas já estão no arquivo do turno; não viram mensagem no chat.
                if crate::agentlog::is_cli_log(&l) {
                    continue;
                }
                if let Some(db) = &this.inner.db {
                    let _ =
                        db.insert_event(id as i64, "Stderr", &json(&AgentEvent::Raw(l.clone())));
                }
                let _ = this
                    .inner
                    .tx
                    .send(OrchestratorEvent::Stderr { task: id, line: l });
            }
        });

        /// Espera o leitor terminar de drenar a saída, com prazo: um processo
        /// que herdou o cano e não é mais deste turno não segura a conversa.
        async fn drenar(mut t: tokio::task::JoinHandle<()>) {
            if tokio::time::timeout(std::time::Duration::from_secs(1), &mut t)
                .await
                .is_err()
            {
                t.abort();
            }
        }
        let (result, end) = tokio::select! {
            s = child.wait() => {
                drenar(out_task).await;
                drenar(err_task).await;
                let s = s?;
                (if s.success() { None } else { Some(TaskState::Failed(format!("código de saída {:?}", s.code()))) },
                 TurnEnd::Exited { ok: s.success() })
            }
            _ = cancel.notified() => {
                kill_tree(&mut child).await;
                out_task.abort();
                err_task.abort();
                (Some(TaskState::Cancelled), TurnEnd::Cancelled)
            }
            // O agente já disse que acabou (provedor de turno único). A CLI
            // costuma sair logo depois; se não sair, o turno acaba mesmo assim.
            _ = async {
                match fim_rx {
                    Some(rx) => espera_fim(rx, std::time::Duration::from_secs(2)).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                let saida = tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await;
                if saida.is_err() {
                    log.line("meta", "result chegou e a CLI não saiu: encerrando a árvore");
                    kill_tree(&mut child).await;
                }
                drenar(out_task).await;
                drenar(err_task).await;
                match saida {
                    Ok(s) => {
                        let s = s?;
                        (if s.success() { None } else { Some(TaskState::Failed(format!("código de saída {:?}", s.code()))) },
                         TurnEnd::Exited { ok: s.success() })
                    }
                    Err(_) => (None, TurnEnd::Exited { ok: true }),
                }
            }
        };
        log.latency("result", timer.elapsed_ms());
        let tail = tracker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .finish(end);
        for ev in tail {
            self.record_turn_event(id, task, turn, ev, turn_model.as_deref(), &used_model);
        }
        let st = result.unwrap_or_else(|| {
            // Saída 0 não basta: o próprio agente pode mandar `Result { ok: false }`
            // (modelo inexistente, por exemplo) e pedir falha com código 0.
            let falhou = self
                .inner
                .fim_turno
                .lock()
                .unwrap()
                .get(&id)
                .is_some_and(|f| f.ok == Some(false));
            if falhou {
                TaskState::Failed("o agente informou falha no turno".into())
            } else {
                TaskState::Completed
            }
        });
        Ok((st, used_model.load(Ordering::SeqCst)))
    }

    /// Diff das mudanças da tarefa (inclui arquivos novos). No modo isolado, o que
    /// mudou no worktree; no modo direto, a pasta do projeto em relação ao último
    /// commit (sem tocar no índice do git do usuário).
    pub async fn diff(&self, id: TaskId) -> Result<String, OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        if t.mode == WorkMode::Direct {
            return direct_diff(&t.project).await;
        }
        let wt = self.worktree_of(id)?;
        git_index_safe(&wt, &["add", "-A", "-N"]).await?;
        git_index_safe(&wt, &["diff", "HEAD"]).await
    }

    /// Pasta onde a tarefa altera arquivos: o worktree (isolado) ou o projeto (direto).
    fn change_dir(&self, id: TaskId) -> Result<(Task, PathBuf), OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        let dir = if t.mode == WorkMode::Direct {
            t.project.clone()
        } else {
            self.worktree_of(id)?
        };
        Ok((t, dir))
    }

    /// Quantos pedidos do usuário a conversa tem (o do turno que começa incluso).
    fn user_count(&self, id: TaskId) -> u32 {
        match &self.inner.db {
            Some(db) => db
                .list_events(id as i64)
                .map(|v| v.iter().filter(|e| e.kind == "User").count() as u32)
                .unwrap_or(0),
            None => self.task(id).map(|t| t.turns).unwrap_or(0),
        }
    }

    /// Pedidos da tarefa com ponto de retorno (1 = o primeiro pedido).
    pub fn checkpoints(&self, id: TaskId) -> Vec<u32> {
        match self.change_dir(id) {
            Ok((t, dir))
                if !matches!(t.state, TaskState::Applied | TaskState::Discarded)
                    && dir.exists() =>
            {
                crate::checkpoints::list(&dir, id)
            }
            _ => Vec::new(),
        }
    }

    /// Volta a pasta de trabalho ao estado de antes do pedido `n`. Devolve quantos
    /// arquivos criados depois foram apagados.
    pub async fn restore_checkpoint(&self, id: TaskId, n: u32) -> Result<usize, OrchestratorError> {
        let (t, dir) = self.change_dir(id)?;
        if t.state.is_active() {
            return Err(OrchestratorError::Busy);
        }
        if matches!(t.state, TaskState::Applied | TaskState::Discarded) {
            return Err(OrchestratorError::Closed);
        }
        tokio::task::spawn_blocking(move || crate::checkpoints::restore(&dir, id, n))
            .await
            .map_err(|e| OrchestratorError::Git(e.to_string()))?
            .map_err(OrchestratorError::Git)
    }

    /// Rejeita as alterações da tarefa num arquivo: volta ao último commit (ou
    /// apaga o arquivo novo). `path` é relativo à pasta de trabalho, como no diff.
    pub async fn revert_file(&self, id: TaskId, path: &str) -> Result<(), OrchestratorError> {
        let (t, dir) = self.change_dir(id)?;
        if t.state.is_active() {
            return Err(OrchestratorError::Busy);
        }
        revert_file_in(&dir, path, t.mode == WorkMode::Isolated).await
    }

    /// Rejeita um trecho do diff de um arquivo (`hunk` = a linha `@@ -a,b +c,d @@`).
    pub async fn revert_hunk(
        &self,
        id: TaskId,
        path: &str,
        hunk: &str,
    ) -> Result<(), OrchestratorError> {
        let (t, dir) = self.change_dir(id)?;
        if t.state.is_active() {
            return Err(OrchestratorError::Busy);
        }
        revert_hunk_in(&dir, path, hunk, t.mode == WorkMode::Isolated).await
    }

    /// Commita no worktree, faz merge da branch no projeto e remove o worktree.
    pub async fn apply(&self, id: TaskId) -> Result<(), OrchestratorError> {
        self.discard_host(id);
        // A conferência roda dentro do worktree que vai sair (e no Windows o
        // processo dela prende a pasta).
        self.esquecer_caracterizacao(id);
        let wt = self.worktree_of(id)?;
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        // Pasta já removida numa tentativa anterior: só faltam o merge e a branch.
        if wt.exists() {
            commit_worktree(&wt, id).await?;
        }
        let branch = branch_name(id);
        // O merge já feito se repete sem efeito ("Already up to date"): se a
        // remoção abaixo falhar, Aplicar pode ser chamado de novo; a tarefa só
        // vira Aplicada quando o worktree e a branch saíram.
        git(&t.project, &["merge", "--no-ff", "--no-edit", &branch]).await?;
        remove_worktree(&t.project, &wt, &branch, id).await?;
        crate::checkpoints::forget(&t.project, id);
        self.set_state(id, TaskState::Applied);
        Ok(())
    }

    /// Commita no worktree, envia a branch e abre o PR contra a branch atual do
    /// projeto. Não aplica nem encerra a conversa. Devolve a URL do PR.
    pub async fn create_pr(&self, id: TaskId, title: &str) -> Result<String, OrchestratorError> {
        let title = title.trim().to_string();
        if title.is_empty() {
            return Err(OrchestratorError::Git("o PR precisa de um título".into()));
        }
        let wt = self.worktree_of(id)?;
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        if t.state.is_active() {
            return Err(OrchestratorError::Busy);
        }
        commit_worktree(&wt, id).await?;
        let branch = branch_name(id);
        let base = git(&t.project, &["branch", "--show-current"]).await?.trim().to_string();
        if base.is_empty() {
            return Err(OrchestratorError::Git("o projeto está com HEAD destacado".into()));
        }
        let range = format!("{base}..{branch}");
        if git(&t.project, &["rev-list", "--count", &range]).await?.trim() == "0" {
            return Err(OrchestratorError::Git("a conversa não tem alterações para enviar".into()));
        }
        let body = crate::github::pr_body(&t.prompt);
        tokio::task::spawn_blocking(move || crate::github::push_and_create_pr(&t.project, &branch, &base, &title, &body))
            .await
            .map_err(|e| OrchestratorError::Git(e.to_string()))?
            .map_err(OrchestratorError::Git)
    }

    /// Remove o worktree e a branch sem aplicar.
    pub async fn discard(&self, id: TaskId) -> Result<(), OrchestratorError> {
        self.discard_host(id);
        // A conferência roda dentro do worktree que vai sair (e no Windows o
        // processo dela prende a pasta).
        self.esquecer_caracterizacao(id);
        let wt = self.worktree_of(id)?;
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        let branch = branch_name(id);
        remove_worktree(&t.project, &wt, &branch, id).await?;
        crate::checkpoints::forget(&t.project, id);
        self.set_state(id, TaskState::Discarded);
        Ok(())
    }

    /// Exclui a tarefa: cancela o turno em andamento (e espera ele parar), no
    /// modo isolado remove o worktree e a branch que ainda existirem (as
    /// alterações não aplicadas se perdem) e apaga a tarefa e seus eventos do
    /// banco. No modo direto a pasta do projeto nunca é tocada. O consumo fica
    /// nas métricas (ver `Db::delete_task`). Emite `Removed`.
    pub async fn delete(&self, id: TaskId) -> Result<(), OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        self.discard_host(id);
        self.esquecer_caracterizacao(id);
        if t.state.is_active() {
            let _ = self.cancel(id);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
            while self.task(id).is_some_and(|t| t.state.is_active()) {
                if std::time::Instant::now() >= deadline {
                    return Err(OrchestratorError::Busy);
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        crate::checkpoints::forget(&t.project, id);
        let closed = matches!(t.state, TaskState::Applied | TaskState::Discarded);
        if t.mode == WorkMode::Isolated && !closed {
            if let Some(wt) = t.workdir.as_deref() {
                if wt.exists() {
                    if t.project.is_dir() {
                        remove_worktree(&t.project, wt, &branch_name(id), id).await?;
                    } else {
                        tracing::warn!(task = id, path = %wt.display(), "projeto removido; worktree isolado preservado fora da pasta do projeto");
                    }
                } else if t.project.is_dir() {
                    // Pasta já removida: só sobra (talvez) a branch.
                    let _ = git(&t.project, &["worktree", "prune"]).await;
                    let _ = git(&t.project, &["branch", "-D", &branch_name(id)]).await;
                }
            }
        }
        if let Some(db) = &self.inner.db {
            db.delete_task(id as i64)?;
        }
        self.inner.tasks.lock().unwrap().remove(&id);
        self.inner.cancels.lock().unwrap().remove(&id);
        self.inner.painel.esquecer(id);
        let _ = self.inner.tx.send(OrchestratorEvent::Removed { task: id });
        Ok(())
    }

    /// Exclui as tarefas encerradas (aplicadas ou descartadas) de um projeto.
    /// Devolve os ids excluídos.
    pub async fn delete_closed(&self, project: &Path) -> Result<Vec<TaskId>, OrchestratorError> {
        let key = mode_key(Some(project));
        let ids: Vec<TaskId> = self
            .tasks()
            .into_iter()
            .filter(|t| {
                matches!(t.state, TaskState::Applied | TaskState::Discarded)
                    && mode_key(Some(&t.project)) == key
            })
            .map(|t| t.id)
            .collect();
        for id in &ids {
            self.delete(*id).await?;
        }
        Ok(ids)
    }

    /// Worktree da tarefa; no modo direto não há (nada a aplicar nem a descartar).
    fn worktree_of(&self, id: TaskId) -> Result<PathBuf, OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        if t.mode != WorkMode::Isolated {
            return Err(OrchestratorError::NoWorktree);
        }
        t.workdir.ok_or(OrchestratorError::NoWorktree)
    }

    fn set_state(&self, id: TaskId, st: TaskState) {
        let (ctx, vizinhas, pastas) = {
            let mut tasks = self.inner.tasks.lock().unwrap();
            let ctx = tasks.get_mut(&id).map(|t| {
                t.state = st.clone();
                (
                    t.project.to_string_lossy().into_owned(),
                    t.provider.clone(),
                    t.session_id.clone(),
                )
            });
            let pastas = tasks.get(&id).map(|t| {
                (
                    t.project.clone(),
                    t.workdir.clone().unwrap_or_else(|| t.project.clone()),
                )
            });
            let vizinhas = if st == TaskState::Running {
                diretas_na_mesma_pasta(&tasks, id)
            } else {
                Vec::new()
            };
            (ctx, vizinhas, pastas)
        };
        // Duas conversas no modo Direto da mesma pasta editam os mesmos
        // arquivos sem saber uma da outra (tarefas 165 e 166 da auditoria de
        // 09/12/2026). Não impede: avisa no chat e deixa na trilha.
        if !vizinhas.is_empty() {
            let lista = vizinhas
                .iter()
                .map(|v| format!("#{v}"))
                .collect::<Vec<_>>()
                .join(", ");
            let texto = format!(
                "Outra conversa ({lista}) está rodando no modo Direto nesta mesma pasta. As duas podem editar os mesmos arquivos ao mesmo tempo; para trabalhar em paralelo, use o modo Isolado."
            );
            self.gravar_avulso(
                id,
                AgentEvent::Notice {
                    level: "warn".into(),
                    text: texto,
                },
            );
            let (project, provider, _) = ctx.clone().unwrap_or_default();
            crate::audit::log(
                crate::audit::Event::new(
                    crate::audit::ActorType::System,
                    crate::audit::Origin::Module,
                    "tarefa.concorrente",
                )
                .actor(ATOR_ORQUESTRADOR)
                .task(id as i64)
                .resource("tarefa", id.to_string())
                .project(project)
                .result(crate::audit::Outcome::Partial)
                .detail("provedor", provider)
                .detail("outras", lista),
            );
        }
        if let Some(db) = &self.inner.db {
            let _ = db.update_task_state(id as i64, &st.to_db());
        }
        // Começo do turno no painel. Os fins não passam por aqui: quem os marca
        // é o `finish`, antes deste ponto, porque ele sabe distinguir
        // cancelamento confirmado de interrupção.
        match st {
            TaskState::Queued => self.inner.painel.turno_pedido(id),
            TaskState::Running => self.inner.painel.turno_comecou(id, crate::mural::agora()),
            _ => {}
        }
        // O fim do turno é colhido entre o `Running` e o estado final.
        let fim = match st {
            TaskState::Queued => None,
            TaskState::Running => {
                let marca = pastas
                    .as_ref()
                    .and_then(|(_, w)| crate::caracterizacao::marca_do_esperado(w));
                self.inner.fim_turno.lock().unwrap().insert(
                    id,
                    FimTurno {
                        marca_esperado: marca,
                        ..Default::default()
                    },
                );
                None
            }
            _ => self.inner.fim_turno.lock().unwrap().remove(&id),
        };
        let pendente = matches!(st, TaskState::Completed)
            && self.inner.carac_pendente.lock().unwrap().remove(&id);
        let conferir = matches!(st, TaskState::Completed)
            && (pendente || fim.as_ref().is_some_and(|f| f.mexeu));
        // Os quatro provedores fecham o turno com `Result`. Processo que saiu
        // bem sem ele (resposta cortada, stream interrompido) virava um
        // "Concluída" igual aos outros; agora o chat diz.
        if matches!(st, TaskState::Completed) && fim.as_ref().is_some_and(|f| f.ok.is_none()) {
            self.gravar_avulso(
                id,
                AgentEvent::Notice {
                    level: "warn".into(),
                    text: AVISO_SEM_RESULTADO.into(),
                },
            );
        }
        self.audit_state(id, &st, ctx, fim.as_ref());
        self.emit_state(id, st);
        if conferir {
            if let Some((projeto, workdir)) = pastas {
                self.conferir_caracterizacao(
                    id,
                    projeto,
                    workdir,
                    fim.and_then(|f| f.marca_esperado),
                    false,
                    pendente,
                );
            }
        }
    }

    /// Conferência da caracterização (`crate::caracterizacao`) depois de um
    /// turno que mexeu em arquivo ou rodou comando. Roda fora do turno; o
    /// resultado entra no chat e, se há algo a corrigir, vai com o próximo
    /// pedido. Uma por conversa de cada vez. `pedida_pelo_usuario` (botões do
    /// cartão): o pedido de ativar aparece mesmo que já tenha sido mostrado.
    fn conferir_caracterizacao(
        &self,
        id: TaskId,
        projeto: PathBuf,
        workdir: PathBuf,
        marca: Option<String>,
        pedida_pelo_usuario: bool,
        forcar: bool,
    ) {
        // Sem registro, nada a fazer (e nada de tarefa assíncrona à toa).
        if !workdir.join(crate::caracterizacao::CONFIG).is_file() {
            return;
        }
        // Automática só de vez em quando: o comando de teste depois de cada
        // turno pesa e o resultado se repete. O botão do cartão e a conferência
        // que ficou pendente de um turno interrompido passam por cima.
        if !pedida_pelo_usuario && !forcar {
            let ultima = self
                .inner
                .carac_ultima
                .lock()
                .unwrap()
                .get(&workdir)
                .copied();
            if ultima
                .is_some_and(|t| crate::mural::agora().saturating_sub(t) < CARAC_MIN_INTERVALO_S)
            {
                return;
            }
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(
                task = id,
                "caracterização: sem runtime tokio, conferência não iniciada"
            );
            return;
        };
        let mut voo = self.inner.carac_voo.lock().unwrap();
        if voo.contains_key(&id) {
            return;
        }
        let this = self.clone();
        let geracao = self.inner.carac_geracao.fetch_add(1, Ordering::Relaxed);
        let h = rt.spawn(async move {
            let r = crate::caracterizacao::conferir(&projeto, &workdir, marca.as_deref()).await;
            let r = {
                // O recado é gravado com `carac_voo` preso: um pedido novo que
                // chega agora ou já levou a conferência daqui (`parar_caracterizacao`,
                // e aí nada é gravado) ou espera e acha o recado pronto. Sem
                // isso, o recado podia cair depois de o pedido ser montado e ir
                // só no turno seguinte.
                let mut voo = this.inner.carac_voo.lock().unwrap();
                if voo.get(&id).map(|(g, _)| *g) != Some(geracao) {
                    return;
                }
                voo.remove(&id);
                // Conferência que valeu conta para o intervalo das automáticas
                // (uma interrompida não conta: ela roda de novo no turno seguinte).
                this.inner
                    .carac_ultima
                    .lock()
                    .unwrap()
                    .insert(workdir.clone(), crate::mural::agora());
                let Some(r) = r else { return };
                if r.estado == "aprovar" {
                    let mut pedida = this.inner.carac_pedida.lock().unwrap();
                    if !pedida_pelo_usuario && pedida.get(&id) == Some(&r.digital) {
                        return;
                    }
                    pedida.insert(id, r.digital.clone());
                }
                let mut m = this.inner.carac_recado.lock().unwrap();
                match r.recado() {
                    Some(t) => m.insert(id, t),
                    None => m.remove(&id),
                };
                r
            };
            this.gravar_avulso(id, AgentEvent::Caracterizacao(r));
        });
        voo.insert(id, (geracao, h.abort_handle()));
    }

    /// Interrompe a conferência em voo da conversa (pedido novo, cancelar,
    /// aplicar, descartar, excluir). Devolve se havia uma.
    fn parar_caracterizacao(&self, id: TaskId) -> bool {
        match self.inner.carac_voo.lock().unwrap().remove(&id) {
            Some((_, h)) => {
                h.abort();
                true
            }
            None => false,
        }
    }

    /// Encerra tudo o que a caracterização guarda da conversa (ela acabou).
    fn esquecer_caracterizacao(&self, id: TaskId) {
        self.parar_caracterizacao(id);
        self.inner.carac_recado.lock().unwrap().remove(&id);
        self.inner.carac_pendente.lock().unwrap().remove(&id);
        self.inner.carac_pedida.lock().unwrap().remove(&id);
    }

    /// Botão "Conferir de novo" do cartão.
    pub fn conferir_caracterizacao_agora(&self, id: TaskId) -> Result<(), OrchestratorError> {
        let t = self.task(id).ok_or(OrchestratorError::UnknownTask(id))?;
        // Turno rodando: a conferência sai no fim dele. Outra conferência
        // rodando: o resultado dela já vem.
        if t.state.is_active() || self.inner.carac_voo.lock().unwrap().contains_key(&id) {
            return Err(OrchestratorError::Busy);
        }
        let workdir = t.workdir.clone().unwrap_or_else(|| t.project.clone());
        self.conferir_caracterizacao(id, t.project, workdir, None, true, true);
        Ok(())
    }

    /// Botão "Ativar" do cartão: aprova o comando registrado e já confere.
    pub fn aprovar_caracterizacao(&self, id: TaskId, digital: &str) -> Result<(), String> {
        let t = self
            .task(id)
            .ok_or_else(|| format!("conversa {id} não existe"))?;
        if t.state.is_active() || self.inner.carac_voo.lock().unwrap().contains_key(&id) {
            return Err("A conversa está ocupada (turno ou conferência rodando). Tente de novo quando terminar.".into());
        }
        let workdir = t.workdir.clone().unwrap_or_else(|| t.project.clone());
        crate::caracterizacao::aprovar(&t.project, &workdir, digital)?;
        self.conferir_caracterizacao(id, t.project, workdir, None, true, true);
        Ok(())
    }

    /// Estado da conversa nos três ciclos de vida separados: o turno, o
    /// trabalho em segundo plano e o processo que hospeda a sessão.
    pub fn painel_da(&self, id: TaskId) -> Option<super::segundo_plano::Conversa> {
        self.inner.painel.conversa(id)
    }

    /// O painel inteiro, para quem registra trabalho que não nasce de conversa
    /// (rotina, servidor, sincronia, comando do próprio Argus).
    pub fn painel(&self) -> &super::segundo_plano::Painel {
        &self.inner.painel
    }

    /// Ciclo de vida da tarefa na trilha de auditoria (7.2, primeiro item).
    ///
    /// `Queued` fica de fora: desde que o semáforo saiu (7.2 do PENDENCIAS) ele
    /// é só o instante antes de `Running`, e registrá-lo dobraria a trilha sem
    /// dizer nada. O que vai é começo, fim, falha, cancelamento e o destino do
    /// worktree (aplicado/descartado), que é o 3º item do 7.2.
    fn audit_state(
        &self,
        id: TaskId,
        st: &TaskState,
        ctx: Option<(String, String, Option<String>)>,
        fim: Option<&FimTurno>,
    ) {
        use crate::audit::{ActorType, Decision, Event, Origin, Outcome};
        let (action, result) = match st {
            TaskState::Queued => return,
            TaskState::Running => ("tarefa.iniciou", Outcome::Success),
            TaskState::Completed => (
                "tarefa.terminou",
                fim.map_or(Outcome::Success, FimTurno::resultado),
            ),
            TaskState::Cancelled => ("tarefa.cancelou", Outcome::Partial),
            TaskState::Failed(_) => ("tarefa.falhou", Outcome::Failure),
            TaskState::Applied => ("worktree.aplicou", Outcome::Success),
            TaskState::Discarded => ("worktree.descartou", Outcome::Success),
        };
        let (project, provider, session) = ctx.unwrap_or_default();
        let mut e = Event::new(ActorType::System, Origin::Module, action)
            .actor(ATOR_ORQUESTRADOR)
            .task(id as i64)
            .resource("tarefa", id.to_string())
            .decision(Decision::NotApplicable)
            .result(result)
            .detail("provedor", provider);
        if !project.is_empty() {
            e = e.project(project);
        }
        if let Some(s) = session {
            e = e.session(s);
        }
        // O motivo da falha é metadado, não conteúdo: é a frase que o próprio
        // orquestrador montou ("código de saída 1"), nunca saída de comando.
        if let TaskState::Failed(msg) = st {
            e = e.detail("motivo", msg.clone());
        }
        if let (TaskState::Completed, Some(f)) = (st, fim) {
            e = e
                .detail("fim", f.fim())
                .detail("negacoes", f.negacoes as i64);
            if f.hooks_com_erro > 0 {
                e = e.detail("hooks_com_erro", f.hooks_com_erro as i64);
            }
        }
        crate::audit::log(e);
    }

    fn emit_state(&self, id: TaskId, st: TaskState) {
        let _ = self.inner.tx.send(OrchestratorEvent::StateChanged {
            task: id,
            state: st,
        });
    }
}

/// Ferramentas que rodam comando no sistema, por provedor. É esta lista que
/// decide o que entra na trilha como "execução de comando" (7.2, 4º item).
///
/// Ler e editar arquivo **não** entra. São milhares de chamadas por conversa, e
/// quem as guarda é a transcrição da sessão e o mural, cada uma com o caminho
/// tocado. Encher a auditoria com elas afogaria justamente o que ela existe
/// para achar: o comando que rodou e a permissão que foi negada.
fn roda_comando(tool: &str) -> bool {
    matches!(
        tool.to_ascii_lowercase().as_str(),
        "bash"
            | "powershell"
            | "shell"
            | "run_command"
            | "execute"
            | "exec"
            | "terminal"
            | "run_terminal_cmd"
    )
}

/// O comando de dentro do `input` da ferramenta, qualquer que seja o nome do
/// campo nos quatro provedores.
fn comando_de(input: &serde_json::Value) -> Option<String> {
    for k in ["command", "cmd", "script", "commandLine"] {
        if let Some(s) = input.get(k).and_then(serde_json::Value::as_str) {
            if !s.trim().is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

/// Outras conversas no modo Direto rodando agora na mesma pasta que `id`
/// (que também precisa estar no Direto). Isolado tem worktree próprio e fica
/// de fora.
fn diretas_na_mesma_pasta(tasks: &HashMap<TaskId, Task>, id: TaskId) -> Vec<TaskId> {
    let Some(t) = tasks.get(&id).filter(|t| t.mode == WorkMode::Direct) else {
        return Vec::new();
    };
    let mut v: Vec<TaskId> = tasks
        .values()
        .filter(|o| {
            o.id != id
                && o.mode == WorkMode::Direct
                && o.state == TaskState::Running
                && o.project == t.project
        })
        .map(|o| o.id)
        .collect();
    v.sort_unstable();
    v
}

/// Ator dos eventos que o próprio orquestrador registra (início e fim de
/// tarefa). Sem ele a trilha mostrava `system:?`.
const ATOR_ORQUESTRADOR: &str = "orquestrador";

/// Aviso do turno que terminou sem `Result` do agente principal.
const AVISO_SEM_RESULTADO: &str =
    "O agente encerrou o turno sem mandar o resultado final; a resposta pode ter ficado incompleta.";

/// Motivo de negação quando a CLI não manda um (ver `audit_agent_event`).
const MOTIVO_SEM_REGRA: &str = "fora das permissões da conversa";

/// Avisos do processo do turno que interessam ao fim antecipado.
#[derive(Debug)]
enum Fim {
    /// O agente principal mandou o `Result`.
    Resultado,
    /// A CLI anunciou trabalho em segundo plano: o turno segue depois.
    Fundo,
}

/// Espera o fim do turno pelo `Result` (ver [`AgentProvider::turn_ends_on_result`]).
///
/// O `Result` só encerra quando a CLI não anunciou trabalho em segundo plano
/// antes nem logo depois dele: o `background_wait` vem colado ao passo que
/// terminou, mas o trabalho em si pode demorar, e o turno continua depois dele.
/// `janela` é o tempo para ouvir esse anúncio.
async fn espera_fim(mut rx: mpsc::UnboundedReceiver<Fim>, janela: std::time::Duration) {
    let mut fundo = false;
    while let Some(f) = rx.recv().await {
        match f {
            Fim::Fundo => fundo = true,
            Fim::Resultado if !fundo => {
                // Janela curta para o anúncio que viria logo depois do `result`.
                let logo_depois = async {
                    while let Some(f) = rx.recv().await {
                        if matches!(f, Fim::Fundo) {
                            return;
                        }
                    }
                    std::future::pending::<()>().await
                };
                if tokio::time::timeout(janela, logo_depois).await.is_err() {
                    return;
                }
                fundo = true;
            }
            Fim::Resultado => {}
        }
    }
    // Sem avisos e sem fim: nunca encerra o `select`.
    std::future::pending::<()>().await
}

/// O que o turno do agente principal informou até o estado final.
#[derive(Debug, Default, Clone)]
struct FimTurno {
    /// `ok` do último `Result`; `None` = o turno acabou sem `Result`.
    ok: Option<bool>,
    negacoes: u32,
    hooks_com_erro: u32,
    /// Algum agente editou arquivo ou rodou comando: vale conferir a caracterização.
    mexeu: bool,
    /// Assinatura do esperado da caracterização no começo do turno.
    marca_esperado: Option<String>,
    /// Subagentes em primeiro plano ainda rodando (`SubagentStart` sem `SubagentEnd`/`SubagentDetached`).
    /// Enquanto houver, os hooks de ferramenta são deles: a mensagem `hook_response`
    /// da CLI não diz de quem é.
    subagentes: std::collections::HashSet<String>,
}

/// Hook que falhou: resultado de erro, ou código de saída diferente de 0 mesmo
/// com a CLI dizendo "success" (ela informa o resultado do hook para o fluxo,
/// não se o script deu certo). Cancelado não é erro.
fn hook_com_erro(outcome: &str, code: Option<i64>) -> bool {
    outcome != "cancelled" && (outcome != "success" || code.is_some_and(|c| c != 0))
}

/// Ferramenta que pode mudar arquivo: as de edição e as de comando.
fn mexe_em_arquivo(tool: &str) -> bool {
    roda_comando(tool)
        || matches!(
            tool.to_ascii_lowercase().as_str(),
            "edit"
                | "write"
                | "multiedit"
                | "notebookedit"
                | "apply_patch"
                | "patch"
                | "write_file"
                | "replace"
                | "edit_file"
                | "create_file"
        )
}

impl FimTurno {
    fn anotar(&mut self, ev: &AgentEvent) {
        match ev {
            AgentEvent::Result { ok, .. } => self.ok = Some(*ok),
            AgentEvent::Denied { .. } => self.negacoes += 1,
            AgentEvent::SubagentStart { id, .. } => {
                self.subagentes.insert(id.clone());
            }
            AgentEvent::SubagentEnd { id, .. } | AgentEvent::SubagentDetached { id } => {
                self.subagentes.remove(id);
            }
            AgentEvent::Hook {
                event,
                outcome,
                code,
                ..
            } if hook_com_erro(outcome, *code) => {
                let do_subagente = event.starts_with("Subagent")
                    || (!self.subagentes.is_empty()
                        && matches!(
                            event.as_str(),
                            "PreToolUse" | "PostToolUse" | "PostToolUseFailure"
                        ));
                if !do_subagente {
                    self.hooks_com_erro += 1
                }
            }
            _ => {}
        }
    }

    /// Como o turno acabou, para o detalhe `fim`.
    fn fim(&self) -> &'static str {
        match (self.ok, self.negacoes) {
            (Some(false), _) => "erro_do_agente",
            (None, _) => "sem_resultado",
            (Some(true), 0) => "concluiu",
            (Some(true), _) => "concluiu_com_negacoes",
        }
    }

    fn resultado(&self) -> crate::audit::Outcome {
        use crate::audit::Outcome;
        match self.fim() {
            "concluiu" => Outcome::Success,
            "erro_do_agente" => Outcome::Failure,
            _ => Outcome::Partial,
        }
    }
}

/// Ação da trilha para uma negação: `comando.bloqueado` quando o comando casa
/// com a lista de `harmful.rs` (devolve também a regra), senão `ferramenta.negada`.
fn acao_da_negacao(command: &str) -> (&'static str, Option<&'static str>) {
    match (!command.is_empty())
        .then(|| crate::harmful::is_harmful(command))
        .flatten()
    {
        Some(r) => ("comando.bloqueado", Some(r)),
        None => ("ferramenta.negada", None),
    }
}

/// Negação de permissão e execução de comando na trilha (7.2, itens 4 e 5).
///
/// O `record` é o funil por onde passa todo evento de agente dos quatro
/// provedores, então basta um ponto aqui para cobrir os quatro.
fn audit_agent_event(id: TaskId, task: &Task, ev: &AgentEvent) {
    use crate::audit::{ActorType, Decision, Event, Origin, Outcome};
    let base = |action: &str| {
        let mut e = Event::new(ActorType::Agent, Origin::Cli, action)
            .task(id as i64)
            .project(task.project.to_string_lossy().into_owned())
            .detail("provedor", task.provider.clone())
            .detail("modo_acesso", task.access.as_str());
        if let Some(s) = &task.session_id {
            e = e.session(s.clone());
        }
        // Subagente é outro ator que o principal: sem isso, "quem fez" no 7.1
        // responderia sempre "a conversa", e não quem dentro dela.
        if let Some(sub) = ev.subagent_id() {
            e = e.actor(format!("subagente:{sub}"));
        } else {
            e = e.actor(task.provider.clone());
        }
        e
    };
    match ev.inner() {
        AgentEvent::Denied {
            tool,
            command,
            reason,
        } => {
            // Quem barra é a CLI, mas com a lista de `harmful.rs` que o Argus
            // passa a ela no modo Auto. Quando o comando casa com a lista, a
            // trilha diz que foi a regra de comando nocivo, e qual.
            let (acao, regra) = acao_da_negacao(command);
            let mut e = base(acao)
                .resource(
                    "ferramenta",
                    if tool.is_empty() {
                        "(sem nome)".into()
                    } else {
                        tool.clone()
                    },
                )
                .decision(Decision::Denied)
                .result(Outcome::Failure);
            if !command.is_empty() {
                e = e.detail("comando", command.clone());
            }
            if let Some(r) = regra {
                e = e.detail("regra", r.trim());
            }
            // Sem motivo próprio, a negação veio da regra de permissões da
            // conversa: no modo sem terminal a CLI não tem a quem perguntar e
            // nega o que não está liberado (no claude, `decision_reason_type`
            // "rule" ou nenhum `permission_denied`; no codex, `declined`).
            let motivo = reason
                .clone()
                .unwrap_or_else(|| MOTIVO_SEM_REGRA.to_string());
            e = e.detail("motivo", motivo);
            crate::audit::log(e);
        }
        AgentEvent::Hook {
            name,
            event,
            outcome,
            code,
            ..
        } => {
            // Hook na trilha sem a saída: ela é do script do projeto e pode
            // trazer qualquer coisa. Ficam o evento, o nome, o resultado e o
            // código, que bastam para contar quem rodou e quem falhou.
            let res = match outcome.as_str() {
                "success" => Outcome::Success,
                "cancelled" => Outcome::Partial,
                _ => Outcome::Failure,
            };
            let mut e = base("hook.executou")
                .resource(
                    "hook",
                    if name.is_empty() {
                        event.clone()
                    } else {
                        name.clone()
                    },
                )
                .decision(Decision::NotApplicable)
                .result(res)
                .detail("evento", event.clone())
                .detail("resultado_hook", outcome.clone());
            if let Some(c) = code {
                e = e.detail("codigo", *c);
            }
            crate::audit::log(e);
        }
        AgentEvent::ToolUse { name, input } if roda_comando(name) => {
            // `allowed` porque a CLI só chega a executar o que a política
            // deixou passar: o que ela barra vira `Denied`, acima.
            let mut e = base("comando.executou")
                .resource("ferramenta", name.clone())
                .decision(Decision::Allowed)
                .result(Outcome::Success);
            if let Some(cmd) = comando_de(input) {
                e = e.detail("comando", cmd);
            }
            crate::audit::log(e);
        }
        AgentEvent::ToolUse { name, input } => {
            // Leitura só quando importa (decidido em 04/12/2026): as milhares
            // de leituras dentro do projeto afogariam a trilha, e edição fica
            // com a transcrição e o diff. Entra a leitura de arquivo com cara
            // de credencial ou fora da pasta da conversa.
            if let Some((caminho, motivo)) =
                leitura_que_importa(name, input, &task.project, task.workdir.as_deref())
            {
                crate::audit::log(
                    base("arquivo.lido")
                        .resource("arquivo", caminho)
                        .decision(Decision::Allowed)
                        .result(Outcome::Success)
                        .detail("ferramenta", name.clone())
                        .detail("motivo", motivo),
                );
            }
        }
        _ => {}
    }
}

/// Leitura de arquivo que vale registro: `Some((caminho, motivo))`.
///
/// Só a ferramenta de ler (`Read` do claude, `read` do opencode, `read_file`
/// do gemini). O motivo é "credencial" para nome que costuma guardar segredo
/// (`.env`, chave, `credentials`, `.ssh`…) e "fora do projeto" para caminho
/// absoluto fora da pasta da conversa e do worktree. O conteúdo nunca vai.
fn leitura_que_importa(
    name: &str,
    input: &serde_json::Value,
    project: &Path,
    workdir: Option<&Path>,
) -> Option<(String, &'static str)> {
    if !matches!(
        name.to_ascii_lowercase().as_str(),
        "read" | "read_file" | "readfile" | "view"
    ) {
        return None;
    }
    let caminho = ["file_path", "filePath", "path", "absolute_path"]
        .iter()
        .find_map(|k| input.get(*k).and_then(serde_json::Value::as_str))?
        .to_string();
    let baixo = caminho.replace('\\', "/").to_ascii_lowercase();
    let nome = baixo.rsplit('/').next().unwrap_or(&baixo);
    let credencial = nome == ".env"
        || nome.starts_with(".env.")
        || nome.ends_with(".pem")
        || nome.ends_with(".key")
        || nome.ends_with(".p12")
        || nome.ends_with(".pfx")
        || nome.ends_with(".keystore")
        || nome.ends_with(".jks")
        || nome.starts_with("id_rsa")
        || nome.starts_with("id_ed25519")
        || nome.contains("credential")
        || nome.contains("secret")
        || nome == "key.properties"
        || baixo.contains("/.ssh/")
        || baixo.contains("/.aws/")
        || baixo.contains("/.gnupg/");
    if credencial {
        return Some((caminho, "credencial"));
    }
    let p = Path::new(&caminho);
    if !p.is_absolute() {
        return None;
    }
    let dentro = |raiz: &Path| p.starts_with(raiz);
    // A pasta raiz (a que contém o projeto) também é casa: o vault de
    // preferências e os projetos vizinhos são lidos em toda conversa.
    if dentro(project) || workdir.is_some_and(dentro) || project.parent().is_some_and(dentro) {
        return None;
    }
    // O chat geral lê o disco todo por natureza: lá só a credencial conta.
    if crate::chat_geral::is(project) {
        return None;
    }
    Some((caminho, "fora do projeto"))
}

pub fn branch_name(id: TaskId) -> String {
    format!("argus/{id}")
}

/// `<proj>/../.argus-worktrees/<proj>-<id>`
pub fn worktree_path(project: &Path, id: TaskId) -> PathBuf {
    let name = project
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "proj".into());
    project
        .parent()
        .unwrap_or(project)
        .join(".argus-worktrees")
        .join(format!("{name}-{id}"))
}

async fn create_worktree(project: &Path, id: TaskId) -> Result<PathBuf, OrchestratorError> {
    let wt = worktree_path(project, id);
    if let Some(p) = wt.parent() {
        tokio::fs::create_dir_all(p).await?;
    }
    let wt_s = wt.to_string_lossy().into_owned();
    git(project, &["worktree", "add", "-b", &branch_name(id), &wt_s]).await?;
    Ok(wt)
}

/// Encerra os processos que prendem o worktree (a árvore da sessão e os que
/// rodam dentro dele; ver `procs::worktree_pids`). Devolve quantos.
async fn release_worktree(id: TaskId, wt: &Path) -> usize {
    let wt = wt.to_path_buf();
    tokio::task::spawn_blocking(move || {
        crate::procs::tracker()
            .kill_in_dir(crate::procs::Owner::Session(id), &wt)
            .len()
    })
    .await
    .unwrap_or(0)
}

/// Remove o worktree e, só se ele saiu, a branch. Um processo da sessão (o
/// serviço em segundo plano do opencode, um servidor) pode manter a pasta
/// aberta: encerra esses processos e tenta de novo algumas vezes; por fim,
/// `--force --force` + `prune`. Se ainda assim a pasta ficar, devolve erro e
/// mantém a branch, para que a operação possa ser repetida.
async fn remove_worktree(
    project: &Path,
    wt: &Path,
    branch: &str,
    id: TaskId,
) -> Result<(), OrchestratorError> {
    const TRIES: u32 = 4;
    let wt_s = wt.to_string_lossy().into_owned();
    let mut last = String::new();
    if !wt.exists() {
        let _ = git(project, &["worktree", "prune"]).await;
        git(project, &["branch", "-D", branch]).await?;
        return Ok(());
    }
    for i in 0..TRIES {
        if i > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(400 * i as u64)).await;
        }
        release_worktree(id, wt).await;
        match git(project, &["worktree", "remove", "--force", &wt_s]).await {
            Ok(_) => {
                last.clear();
                break;
            }
            Err(e) => last = e.to_string(),
        }
    }
    if !last.is_empty() {
        // Último recurso: força dupla (também para worktree travado) e limpeza do registro.
        if let Err(e) = git(
            project,
            &["worktree", "remove", "--force", "--force", &wt_s],
        )
        .await
        {
            last = e.to_string();
            if wt.exists() {
                let _ = tokio::fs::remove_dir_all(wt).await;
            }
        }
        let _ = git(project, &["worktree", "prune"]).await;
        if wt.exists() {
            return Err(OrchestratorError::Git(format!(
                "não foi possível remover o worktree {wt_s}: a pasta continua em uso por outro processo. \
                 Feche programas abertos nessa pasta e tente de novo. A branch {branch} foi mantida. ({})",
                last.trim()
            )));
        }
    }
    git(project, &["branch", "-D", branch]).await?;
    Ok(())
}

/// Diff da pasta do projeto em relação ao último commit, com os arquivos novos
/// (não versionados e não ignorados) no fim. Só lê: não usa `git add -N`.
async fn direct_diff(project: &Path) -> Result<String, OrchestratorError> {
    if !crate::isolation::is_git_repo(project) {
        return Err(OrchestratorError::Git(
            "a pasta do projeto não é um repositório git: não há commit para comparar".into(),
        ));
    }
    // Repositório sem nenhum commit: não há HEAD; ficam só os arquivos novos.
    let mut out = git(project, &["diff", "HEAD"]).await.unwrap_or_default();
    let new_files = git(
        project,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )
    .await
    .unwrap_or_default();
    const MAX_NEW: usize = 60;
    for file in new_files
        .split('\0')
        .filter(|f| !f.is_empty() && !crate::isolation::is_noise(f))
        .take(MAX_NEW)
    {
        // `--no-index` sai com código 1 quando há diferença: a saída vale mesmo assim.
        let raw = build_command(&CommandSpec::new("git"), Some(project))
            .args(["diff", "--no-index", "--", "/dev/null", file])
            .stdin(Stdio::null())
            .output()
            .await?;
        out.push_str(&String::from_utf8_lossy(&raw.stdout));
    }
    Ok(out)
}

/// Caminho relativo seguro vindo da tela (sem `..`, absoluto ou opção do git).
fn safe_rel(path: &str) -> Result<String, OrchestratorError> {
    let p = path.replace('\\', "/");
    let bad = p.is_empty()
        || p.starts_with('/')
        || p.starts_with('-')
        || p.contains(':')
        || p.split('/').any(|c| c == ".." || c.is_empty());
    if bad {
        return Err(OrchestratorError::CaminhoInvalido(path.to_string()));
    }
    Ok(p)
}

/// Volta um arquivo ao último commit; arquivo novo é apagado (e, no isolado, sai
/// do índice, onde o `add -N` o pôs). No direto o índice do usuário não é tocado.
async fn revert_file_in(dir: &Path, path: &str, isolated: bool) -> Result<(), OrchestratorError> {
    let rel = safe_rel(path)?;
    let tracked = git(dir, &["cat-file", "-e", &format!("HEAD:{rel}")])
        .await
        .is_ok();
    if tracked {
        git(dir, &["restore", "--source=HEAD", "--worktree", "--", &rel]).await?;
    } else {
        if isolated {
            git(
                dir,
                &["rm", "--cached", "-q", "--ignore-unmatch", "--", &rel],
            )
            .await?;
        }
        let f = dir.join(&rel);
        if f.is_file() {
            std::fs::remove_file(f)?;
        }
    }
    Ok(())
}

/// Patch com só um trecho de um arquivo: o cabeçalho do arquivo e o hunk cujo
/// cabeçalho começa com `hunk` (`@@ -a,b +c,d @@`). Mantém as quebras de linha
/// originais. None se o trecho não está no diff (o diff mudou).
pub fn hunk_patch(diff: &str, hunk: &str) -> Option<String> {
    let want = hunk.trim_end_matches(['\r', '\n']);
    let want = match want.find(" @@") {
        Some(i) => &want[..i + 3],
        None => want,
    };
    let lines: Vec<&str> = diff.split_inclusive('\n').collect();
    let first = lines.iter().position(|l| l.starts_with("@@"))?;
    let mut out: String = lines[..first].concat();
    let start = lines.iter().position(|l| l.starts_with(want))?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.starts_with("@@") || l.starts_with("diff --git"))
        .map(|i| start + 1 + i)
        .unwrap_or(lines.len());
    out.extend(lines[start..end].iter().copied());
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

/// Desfaz um trecho com `git apply -R` (só nos arquivos, sem índice). Arquivo novo
/// ou apagado tem um trecho só: volta o arquivo inteiro.
async fn revert_hunk_in(
    dir: &Path,
    path: &str,
    hunk: &str,
    isolated: bool,
) -> Result<(), OrchestratorError> {
    let rel = safe_rel(path)?;
    if isolated {
        git(dir, &["add", "-A", "-N"]).await?;
    }
    let diff = git(dir, &["diff", "HEAD", "--", &rel]).await?;
    if diff.trim().is_empty()
        || diff
            .lines()
            .any(|l| l.starts_with("new file mode") || l.starts_with("deleted file mode"))
    {
        return revert_file_in(dir, &rel, isolated).await;
    }
    let patch = hunk_patch(&diff, hunk).ok_or_else(|| {
        OrchestratorError::Git("o trecho não está mais no diff: recarregue as alterações".into())
    })?;
    let mut child = build_command(&CommandSpec::new("git"), Some(dir))
        .args(["apply", "-R", "--whitespace=nowarn", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut sin) = child.stdin.take() {
        sin.write_all(patch.as_bytes()).await?;
        sin.shutdown().await?;
    }
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        return Err(OrchestratorError::Git(format!(
            "git apply -R: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

/// Commita o que estiver solto no worktree da tarefa; sem mudança, não faz nada.
async fn commit_worktree(wt: &Path, id: TaskId) -> Result<(), OrchestratorError> {
    git(wt, &["add", "-A"]).await?;
    if !git(wt, &["status", "--porcelain"]).await?.trim().is_empty() {
        let msg = format!("argus: tarefa {id}");
        git(wt, &["commit", "-m", &msg]).await?;
    }
    Ok(())
}

async fn git(dir: &Path, args: &[&str]) -> Result<String, OrchestratorError> {
    let out = build_command(&CommandSpec::new("git"), Some(dir))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .await?;
    if !out.status.success() {
        return Err(OrchestratorError::Git(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `git add -N` e um `git status` paralelo disputam o índice do worktree e
/// deixam um `index.lock` que some sozinho em segundos. Repete só esse erro
/// transitório; qualquer outra falha continua indo para a interface.
async fn git_index_safe(dir: &Path, args: &[&str]) -> Result<String, OrchestratorError> {
    for attempt in 0..4 {
        match git(dir, args).await {
            Ok(out) => return Ok(out),
            Err(e) => {
                let transient =
                    e.to_string().contains("index.lock") && e.to_string().contains("File exists");
                if !transient || attempt == 3 {
                    return Err(e);
                }
                tokio::time::sleep(std::time::Duration::from_millis(120 * (attempt as u64 + 1)))
                    .await;
            }
        }
    }
    unreachable!("o loop sempre devolve ou erra")
}

fn json(ev: &AgentEvent) -> String {
    serde_json::to_string(ev).unwrap_or_default()
}

/// O cancelamento só preserva o host com prova de que a CLI parou o comando:
/// lifecycle `cancelled` do mesmo `command_uuid`, ou `result` correlacionado.
/// Processo que saiu (EOF) nunca é reaproveitado.
fn host_survives_cancel(
    cancel_acknowledged: bool,
    ended: bool,
    correlated: bool,
    eof: bool,
) -> bool {
    !eof && (cancel_acknowledged || (ended && correlated))
}

/// Id no formato uuid para correlacionar a mensagem enviada ao host. Não é
/// segredo e não participa de autenticação: só distingue turnos no stream.
fn host_message_id(id: TaskId, turn: i64) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let a = (now as u64) ^ ((id as u64) << 32) ^ n;
    let b = ((now >> 64) as u64) ^ (turn as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        a as u32,
        (a >> 32) as u16,
        (b >> 32) as u16,
        b as u16,
        b & 0xFFFF_FFFF_FFFF
    )
}

/// Mata o processo e seus filhos (wrappers `.cmd`/shell deixam netos órfãos).
async fn kill_tree(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        kill_pid(pid).await;
    }
    let _ = child.kill().await;
}

/// Mata uma árvore só pelo pid. Usado quando o `Child` já saiu do escopo, como
/// no descarte de um host vivo entre turnos.
async fn kill_pid(pid: u32) {
    #[cfg(windows)]
    let _ = build_command(&CommandSpec::new("taskkill"), None)
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    #[cfg(unix)]
    let _ = tokio::process::Command::new("kill")
        .args(["-KILL", "--", &format!("-{pid}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
}

/// Interrompe só o comando atual, mantendo o host vivo para a próxima mensagem.
/// No Windows usa `CTRL_BREAK_EVENT` no grupo próprio criado em `spawn_host`:
/// `CTRL_C_EVENT` iria para todo o console, inclusive o Argus. No Unix manda
/// SIGINT para o grupo (`process_group(0)` no spawn).
async fn interrupt_host(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::Console::{
            AttachConsole, FreeConsole, GenerateConsoleCtrlEvent, CTRL_BREAK_EVENT,
        };
        unsafe {
            // O Argus é GUI: não tem console próprio. Sem anexar ao console do
            // host, o CTRL_BREAK_EVENT não alcança o grupo da CLI e a espera
            // pelo ack termina em timeout (foi o que apareceu com bash à frente).
            let _ = FreeConsole();
            if AttachConsole(pid).is_err() {
                return false;
            }
            let sent = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid).is_ok();
            let _ = FreeConsole();
            sent
        }
    }
    #[cfg(unix)]
    {
        tokio::process::Command::new("kill")
            .args(["-INT", "--", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

/// Monta um tokio Command a partir do CommandSpec (resolve o executável real,
/// preferindo `.exe` a wrappers `.cmd`; sem janela no Windows).
pub fn build_command(spec: &CommandSpec, default_cwd: Option<&Path>) -> tokio::process::Command {
    let program = resolve_program(&spec.program);
    let mut cmd = tokio::process::Command::new(program);
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args(&spec.args);
    if let Some(c) = spec.cwd.as_deref().or(default_cwd) {
        cmd.current_dir(c);
        // Quem abre o Argus por um shell (Git Bash, `npm run tauri dev`) deixa a
        // variável `PWD` apontando para a pasta de onde ele foi aberto. Há CLI que
        // confia nela em vez do diretório real: o `opencode run`, visto numa execução
        // real, trabalhou nessa pasta e não no worktree da tarefa.
        cmd.env("PWD", c);
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    cmd
}

/// Caminho real do programa (ordem do PATH/PATHEXT, ver `which_bin`), ou o nome como veio.
pub fn resolve_program(program: &str) -> PathBuf {
    let p = Path::new(program);
    if p.components().count() > 1 || p.is_absolute() {
        return p.to_path_buf();
    }
    super::provider::which_bin(program).unwrap_or_else(|| PathBuf::from(program))
}

/// Em que turnos o título automático é conferido de novo: no 4º, 8º, 16º…
/// O intervalo dobra porque conversa longa costuma ficar no mesmo assunto, e
/// cada conferência é uma chamada a mais à CLI. A conta de turnos recomeça em
/// 1 quando o app reabre; no pior caso a conferência atrasa, nunca repete.
fn deve_reavaliar_titulo(turns: u32) -> bool {
    turns >= 4 && turns.is_power_of_two()
}

/// O pedido mais recente do usuário e a última fala do agente depois dele.
/// `None` se o turno não produziu texto.
fn ultima_troca(hist: &[AgentEvent]) -> Option<(String, String)> {
    let i = hist
        .iter()
        .rposition(|e| matches!(e, AgentEvent::User(_) | AgentEvent::AskAnswered { .. }))?;
    let pedido = match &hist[i] {
        AgentEvent::User(m) => m.clone(),
        AgentEvent::AskAnswered { text, .. } => text.clone(),
        _ => return None,
    };
    let resposta = hist[i + 1..].iter().rev().find_map(|e| match e {
        AgentEvent::Text(t) if !t.trim().is_empty() => Some(t.clone()),
        _ => None,
    })?;
    Some((pedido, resposta))
}

/// Caracterização do orquestrador (`testes/orquestrador/`), à parte dos testes.
#[cfg(test)]
#[path = "orquestrador_carac.rs"]
mod carac;

#[cfg(test)]
mod tests {
    /// Respostas reais da CLI 2.1.335 a pedidos de controle: sucesso devolve o
    /// corpo, erro devolve a mensagem; outras linhas não são resposta.
    #[test]
    fn resposta_de_controle_por_request_id() {
        let ok = r#"{"type":"control_response","response":{"subtype":"success","request_id":"argus-set-model-1","response":{"model":"claude-sonnet-5-5"}}}"#;
        let erro = r#"{"type":"control_response","response":{"subtype":"error","request_id":"bad","error":"Model 'x' not found","error_code":"not_found","model":"claude-haiku-5-5"}}"#;
        let (id, body) = super::control_response_of(ok).unwrap();
        assert_eq!(id, "argus-set-model-1");
        assert_eq!(
            super::control_outcome(&body).unwrap()["model"],
            "claude-sonnet-5-5"
        );
        let (id, body) = super::control_response_of(erro).unwrap();
        assert_eq!(id, "bad");
        assert_eq!(
            super::control_outcome(&body).unwrap_err(),
            "Model 'x' not found"
        );
        assert!(super::control_response_of(r#"{"type":"result","subtype":"success"}"#).is_none());
        assert!(super::control_response_of(
            r#"{"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool"}}"#
        )
        .is_none());
    }

    /// Trocar o acesso com o host vivo manda o mesmo modo que o spawn usaria:
    /// aprovar um plano (vira Normal) não pode deixar a CLI em `default`, que
    /// pediria permissão até para gravar dentro do projeto.
    #[test]
    fn modo_ao_vivo_segue_o_spawn() {
        use crate::permissions::AccessMode;
        let s = |v: &[&str]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let accept = s(&["--permission-mode", "acceptEdits"]);
        let auto = s(&["--allowedTools", "Edit", "--permission-mode", "auto"]);
        assert_eq!(
            super::live_permission_mode(AccessMode::Normal, &accept),
            "acceptEdits"
        );
        assert_eq!(
            super::live_permission_mode(AccessMode::Normal, &auto),
            "auto"
        );
        assert_eq!(
            super::live_permission_mode(AccessMode::Normal, &[]),
            "acceptEdits"
        );
        assert_eq!(
            super::live_permission_mode(AccessMode::Plan, &auto),
            "default"
        );
        assert_eq!(
            super::live_permission_mode(AccessMode::Bypass, &accept),
            "bypassPermissions"
        );
    }

    /// `/x/Proj` sem preferência própria não herda a de `/x/proj` quando as
    /// duas pastas existem, e gravar nela não apaga a da outra.
    #[cfg(target_os = "linux")]
    #[test]
    fn preferencia_antiga_de_outra_pasta_nao_e_migrada() {
        // Pasta base toda em minúsculas: o `tempdir` sorteia maiúsculas no nome,
        // e a chave antiga é o caminho inteiro em minúsculas.
        let base = std::env::temp_dir().join(format!("argus-pref-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let maius = base.join("Proj");
        let minus = base.join("proj");
        std::fs::create_dir_all(&maius).unwrap();
        std::fs::create_dir_all(&minus).unwrap();
        struct Limpa(PathBuf);
        impl Drop for Limpa {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _limpa = Limpa(base.clone());
        let db = crate::db::Db::open_in_memory().unwrap();
        let k_minus = super::mode_key(Some(&minus));
        let k_maius = super::mode_key(Some(&maius));
        assert_eq!(k_minus, k_maius.to_lowercase());
        db.set_setting(&k_minus, Some("direct")).unwrap();
        assert_eq!(super::ler_pref(&db, &k_maius, Some(&maius)), None);
        super::gravar_pref(&db, &k_maius, Some(&maius), Some("isolated")).unwrap();
        super::gravar_pref(&db, &k_maius, Some(&maius), None).unwrap();
        assert_eq!(
            super::ler_pref(&db, &k_minus, Some(&minus)).as_deref(),
            Some("direct")
        );

        // Sem a pasta em minúsculas, a chave antiga é desta pasta: migra uma vez.
        std::fs::remove_dir(&minus).unwrap();
        assert_eq!(
            super::ler_pref(&db, &k_maius, Some(&maius)).as_deref(),
            Some("direct")
        );
        assert_eq!(db.get_setting(&k_minus).unwrap(), None);
    }

    /// Hook com código ≠ 0 conta como erro mesmo com "success"; hook de
    /// subagente (SubagentStop, ou de ferramenta com subagente rodando) não conta.
    #[test]
    fn hooks_que_contam_no_fim_do_turno() {
        let hook = |event: &str, outcome: &str, code: Option<i64>| AgentEvent::Hook {
            name: format!("{event}:x"),
            event: event.into(),
            outcome: outcome.into(),
            code,
            detail: String::new(),
        };
        let mut f = super::FimTurno::default();
        f.anotar(&hook("PreToolUse", "success", Some(2)));
        f.anotar(&hook("PreToolUse", "success", Some(0)));
        f.anotar(&hook("Stop", "cancelled", Some(1)));
        f.anotar(&hook("Stop", "error", None));
        assert_eq!(f.hooks_com_erro, 2);
        f.anotar(&hook("SubagentStop", "error", Some(1)));
        f.anotar(&AgentEvent::SubagentStart {
            id: "t1".into(),
            parent: None,
            description: String::new(),
            subagent_type: String::new(),
            prompt: String::new(),
        });
        f.anotar(&hook("PostToolUse", "error", Some(1)));
        assert_eq!(f.hooks_com_erro, 2);
        f.anotar(&AgentEvent::SubagentEnd {
            id: "t1".into(),
            ok: true,
            result: String::new(),
        });
        f.anotar(&hook("PostToolUse", "error", Some(1)));
        assert_eq!(f.hooks_com_erro, 3);
    }

    #[test]
    fn negacao_nociva_vira_comando_bloqueado() {
        let (acao, regra) = super::acao_da_negacao("git push --force origin main");
        assert_eq!(acao, "comando.bloqueado");
        assert!(regra.is_some());
        assert_eq!(
            super::acao_da_negacao("git status"),
            ("ferramenta.negada", None)
        );
        assert_eq!(super::acao_da_negacao(""), ("ferramenta.negada", None));
    }

    #[test]
    fn avisa_so_conversa_direta_na_mesma_pasta() {
        let t = |id: u64, pasta: &str, mode: WorkMode, state: TaskState| Task {
            id,
            project: PathBuf::from(pasta),
            provider: "claude".into(),
            prompt: String::new(),
            state,
            workdir: None,
            session_id: None,
            turns: 1,
            model: None,
            mode,
            handoff: false,
            context: None,
            access: Default::default(),
            archived: false,
            fork_of: None,
            others: HashMap::new(),
            title: None,
            title_auto: false,
            titulo_automatico: None,
            elenco: Vec::new(),
        };
        let mut m = HashMap::new();
        for x in [
            t(1, "/p", WorkMode::Direct, TaskState::Running),
            t(2, "/p", WorkMode::Direct, TaskState::Running),
            t(3, "/p", WorkMode::Isolated, TaskState::Running),
            t(4, "/p", WorkMode::Direct, TaskState::Completed),
            t(5, "/q", WorkMode::Direct, TaskState::Running),
            t(6, "/p", WorkMode::Isolated, TaskState::Running),
        ] {
            m.insert(x.id, x);
        }
        assert_eq!(super::diretas_na_mesma_pasta(&m, 2), vec![1]);
        assert!(super::diretas_na_mesma_pasta(&m, 5).is_empty());
        // Quem está no Isolado não é avisado.
        assert!(super::diretas_na_mesma_pasta(&m, 6).is_empty());
    }

    #[test]
    fn fim_do_turno_distingue_erro_negacao_e_sucesso() {
        use crate::audit::Outcome;
        let res = |ok| AgentEvent::Result {
            ok,
            summary: String::new(),
            cost: None,
        };
        let neg = AgentEvent::Denied {
            tool: "Bash".into(),
            command: "x".into(),
            reason: None,
        };
        let mut f = super::FimTurno::default();
        assert_eq!(f.fim(), "sem_resultado");
        f.anotar(&res(true));
        assert_eq!((f.fim(), f.resultado()), ("concluiu", Outcome::Success));
        f.anotar(&neg);
        assert_eq!(
            (f.fim(), f.resultado()),
            ("concluiu_com_negacoes", Outcome::Partial)
        );
        f.anotar(&res(false));
        assert_eq!(
            (f.fim(), f.resultado()),
            ("erro_do_agente", Outcome::Failure)
        );
        let hook = |outcome: &str| AgentEvent::Hook {
            name: "PreToolUse:Bash".into(),
            event: "PreToolUse".into(),
            outcome: outcome.into(),
            code: Some(2),
            detail: String::new(),
        };
        // Código 2 com "success" também é erro do hook (achado de 10/12/2026).
        f.anotar(&hook("success"));
        f.anotar(&hook("cancelled"));
        f.anotar(&hook("error"));
        assert_eq!(f.hooks_com_erro, 2);
    }

    use super::*;

    /// Leitura entra na trilha só quando importa: credencial ou fora da raiz.
    #[test]
    fn leitura_que_importa_so_credencial_ou_fora_da_raiz() {
        let proj = PathBuf::from("/raiz/proj");
        let r = |p: &str| {
            leitura_que_importa("Read", &serde_json::json!({ "file_path": p }), &proj, None)
                .map(|x| x.1)
        };
        assert_eq!(r("/raiz/proj/src/main.rs"), None);
        assert_eq!(r("/raiz/_Argus/Memoria.md"), None);
        assert_eq!(r("/raiz/proj/.env"), Some("credencial"));
        assert_eq!(r("/home/u/.ssh/config"), Some("credencial"));
        // Fora do projeto: um caminho absoluto de verdade neste sistema
        // ("/etc/fstab" não é absoluto no Windows, que exige unidade).
        let fora = std::env::temp_dir()
            .join("argus-fora-do-projeto")
            .join("x.txt");
        assert_eq!(r(&fora.to_string_lossy()), Some("fora do projeto"));
        #[cfg(unix)]
        assert_eq!(r("/etc/fstab"), Some("fora do projeto"));
        assert_eq!(r("src/lib.rs"), None);
        assert!(leitura_que_importa(
            "Edit",
            &serde_json::json!({ "file_path": "/etc/fstab" }),
            &proj,
            None
        )
        .is_none());
    }
    use crate::agents::provider::LoginStatus;
    use std::time::Duration;

    /// Provider falso: roda um comando de shell e transforma cada linha em Text.
    /// "SESSION:x" vira `Session`; "USAGE" vira `Usage`. Com sessão (reply),
    /// ecoa o prompt recebido pelo stdin.
    struct Fake(Vec<String>);
    impl AgentProvider for Fake {
        fn id(&self) -> &str {
            "fake"
        }
        fn display_name(&self) -> &str {
            "Fake"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn task_command(
            &self,
            p: &str,
            cwd: &Path,
            session: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            let mut c = CommandSpec::new(if cfg!(windows) { "cmd" } else { "sh" })
                .cwd(cwd)
                .stdin(p);
            c.args = if session.is_some() {
                stdin_echo_args()
            } else {
                self.0.clone()
            };
            c
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            let l = l.trim();
            if let Some(s) = l.strip_prefix("SESSION:") {
                return vec![AgentEvent::Session(s.to_string())];
            }
            if l == "USAGE" {
                return vec![AgentEvent::Usage(crate::agents::provider::TokenUsage {
                    input_tokens: 10,
                    output_tokens: 5,
                    model: Some("claude-sonnet-4-5".into()),
                    ..Default::default()
                })];
            }
            if l.is_empty() {
                vec![]
            } else {
                vec![AgentEvent::Text(l.to_string())]
            }
        }
    }

    /// Provedor falso com modelo barato: responde uma coisa na conversa e outra
    /// na chamada de título, para dar para distinguir as duas.
    struct FakeTitler;
    impl AgentProvider for FakeTitler {
        fn id(&self) -> &str {
            "fake-titler"
        }
        fn display_name(&self) -> &str {
            "Fake Titler"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn cheap_model(&self) -> Option<String> {
            Some("barato".into())
        }
        fn task_command(
            &self,
            p: &str,
            cwd: &Path,
            _s: Option<&str>,
            o: &TurnOptions,
        ) -> CommandSpec {
            // A chamada de título é a que pede o modelo barato e leva a pergunta
            // do `titler` no stdin; a da conversa não.
            let titulando =
                o.model.as_deref() == Some("barato") && p.contains("PEDIDO DO USUÁRIO:");
            // Reavaliação: troca de nome só quando o pedido recente fala do celular.
            let reavaliando = o.model.as_deref() == Some("barato") && p.contains("NOME ATUAL:");
            let mut c = CommandSpec::new(if cfg!(windows) { "cmd" } else { "sh" })
                .cwd(cwd)
                .stdin(p);
            // Sem aspas no texto: o `echo` do cmd as escapa e o fixture viraria
            // o assunto do teste. A limpeza de aspas tem teste próprio no `titler`.
            c.args = echo_args(if titulando {
                "Nota fiscal travando no envio"
            } else if reavaliando && p.contains("celular") {
                "Login do app celular"
            } else if reavaliando {
                "MANTER"
            } else {
                "resposta da conversa"
            });
            c
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            let l = l.trim();
            if l.is_empty() {
                vec![]
            } else {
                vec![AgentEvent::Text(l.to_string())]
            }
        }
    }

    /// Depois do primeiro turno a sessão ganha título próprio, tirado da
    /// chamada separada — e o `taskTitle` da interface passa a usá-lo.
    #[tokio::test]
    async fn primeiro_turno_rende_titulo() {
        let dir = tempfile::tempdir().unwrap();
        let dbp = dir.path().join("t.db");
        let o = Orchestrator::with_db(vec![Arc::new(FakeTitler)], Some(Db::open(&dbp).unwrap()));
        let id = o
            .submit(dir.path(), "fake-titler", "a nf 45677 nao sai")
            .unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        // O título chega depois do estado final: é de propósito (ver `autotitle`).
        let mut titulo = None;
        for _ in 0..100 {
            titulo = o.task(id).unwrap().title;
            if titulo.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // Veio da chamada de título (o modelo barato), não da resposta da conversa.
        assert_eq!(titulo.as_deref(), Some("Nota fiscal travando no envio"));
        // E fica gravado, não só em memória.
        assert_eq!(
            Db::open(&dbp)
                .unwrap()
                .get_task(id as i64)
                .unwrap()
                .unwrap()
                .title
                .as_deref(),
            Some("Nota fiscal travando no envio")
        );
    }

    /// A conferência do título roda no 4º, 8º, 16º… turno.
    #[test]
    fn reavaliacao_do_titulo_dobra_o_intervalo() {
        let sim: Vec<u32> = (1..=40).filter(|&n| deve_reavaliar_titulo(n)).collect();
        assert_eq!(sim, vec![4, 8, 16, 32]);
    }

    /// Espera o titler do primeiro turno gravar o título automático.
    async fn espera_titulo(o: &Orchestrator, id: TaskId) -> Option<String> {
        for _ in 0..100 {
            if let Some(t) = o.task(id).unwrap().title {
                return Some(t);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        None
    }

    /// Assunto novo troca o título automático; o mesmo assunto mantém.
    #[tokio::test]
    async fn titulo_automatico_acompanha_o_assunto() {
        let dir = tempfile::tempdir().unwrap();
        let dbp = dir.path().join("t.db");
        let o = Orchestrator::with_db(vec![Arc::new(FakeTitler)], Some(Db::open(&dbp).unwrap()));
        let id = o
            .submit(dir.path(), "fake-titler", "a nf 45677 nao sai")
            .unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert_eq!(
            espera_titulo(&o, id).await.as_deref(),
            Some("Nota fiscal travando no envio")
        );
        assert!(o.task(id).unwrap().title_auto);

        // Mesmo assunto: o modelo responde MANTER e nada muda.
        let t = o.task(id).unwrap();
        o.record(id, &t, 0, AgentEvent::User("e a nf 45678?".into()));
        o.record(id, &t, 0, AgentEvent::Text("também travou".into()));
        o.reavaliar_titulo(id, Arc::new(FakeTitler)).await;
        assert_eq!(
            o.task(id).unwrap().title.as_deref(),
            Some("Nota fiscal travando no envio")
        );

        // Assunto novo: o título troca e continua automático, também no banco.
        o.record(
            id,
            &t,
            0,
            AgentEvent::User("agora o login do celular".into()),
        );
        o.record(id, &t, 0, AgentEvent::Text("o token expira cedo".into()));
        o.reavaliar_titulo(id, Arc::new(FakeTitler)).await;
        assert_eq!(
            o.task(id).unwrap().title.as_deref(),
            Some("Login do app celular")
        );
        let rec = Db::open(&dbp)
            .unwrap()
            .get_task(id as i64)
            .unwrap()
            .unwrap();
        assert_eq!(
            (rec.title.as_deref(), rec.title_auto),
            (Some("Login do app celular"), true)
        );
    }

    /// A reavaliação nunca toca no título posto à mão.
    #[tokio::test]
    async fn reavaliacao_respeita_titulo_manual() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(FakeTitler)],
            Some(Db::open(dir.path().join("t.db")).unwrap()),
        );
        let id = o
            .submit(dir.path(), "fake-titler", "a nf 45677 nao sai")
            .unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        espera_titulo(&o, id).await;
        o.set_title(id, Some("Meu nome")).unwrap();
        assert!(!o.task(id).unwrap().title_auto);
        let t = o.task(id).unwrap();
        o.record(
            id,
            &t,
            0,
            AgentEvent::User("agora o login do celular".into()),
        );
        o.record(id, &t, 0, AgentEvent::Text("o token expira cedo".into()));
        o.reavaliar_titulo(id, Arc::new(FakeTitler)).await;
        assert_eq!(o.task(id).unwrap().title.as_deref(), Some("Meu nome"));
    }

    /// "Voltar ao nome automático" devolve o nome que o titler tinha dado, mesmo
    /// depois de reabrir o banco; sem nome do titler, fica vazio e avisa.
    #[tokio::test]
    async fn voltar_ao_nome_automatico_devolve_o_do_titler() {
        let dir = tempfile::tempdir().unwrap();
        let dbp = dir.path().join("t.db");
        let o = Orchestrator::with_db(vec![Arc::new(FakeTitler)], Some(Db::open(&dbp).unwrap()));
        let id = o
            .submit(dir.path(), "fake-titler", "a nf 45677 nao sai")
            .unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let automatico = espera_titulo(&o, id).await.expect("titler não deu nome");
        assert!(o.task(id).unwrap().title_auto);
        o.set_title(id, Some("Meu nome")).unwrap();
        assert_eq!(
            o.task(id).unwrap().titulo_automatico.as_deref(),
            Some(automatico.as_str())
        );
        drop(o);
        let o = Orchestrator::with_db(vec![Arc::new(FakeTitler)], Some(Db::open(&dbp).unwrap()));
        assert!(o.voltar_titulo_automatico(id).unwrap());
        let t = o.task(id).unwrap();
        assert_eq!(
            (t.title.as_deref(), t.title_auto),
            (Some(automatico.as_str()), true)
        );

        // Conversa que nunca teve nome do titler: fica sem título e avisa.
        let id2 = o.submit(dir.path(), "fake-titler", "outra").unwrap();
        assert_eq!(wait_final(&o, id2).await, TaskState::Completed);
        tokio::time::sleep(Duration::from_millis(600)).await;
        o.set_title(id2, Some("Só à mão")).unwrap();
        o.inner
            .tasks
            .lock()
            .unwrap()
            .get_mut(&id2)
            .unwrap()
            .titulo_automatico = None;
        assert!(!o.voltar_titulo_automatico(id2).unwrap());
        assert_eq!(o.task(id2).unwrap().title, None);
    }

    /// Título posto à mão não é trocado pelo automático.
    #[tokio::test]
    async fn titulo_manual_vence_o_automatico() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(FakeTitler)],
            Some(Db::open(dir.path().join("t.db")).unwrap()),
        );
        let id = o
            .submit(dir.path(), "fake-titler", "a nf 45677 nao sai")
            .unwrap();
        o.set_title(id, Some("  Meu nome  ")).unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        tokio::time::sleep(Duration::from_millis(600)).await;
        // Gravado sem os espaços das pontas, e intocado pelo `autotitle`.
        assert_eq!(o.task(id).unwrap().title.as_deref(), Some("Meu nome"));
        // Vazio apaga e a sessão volta a não ter título próprio.
        o.set_title(id, Some("   ")).unwrap();
        assert_eq!(o.task(id).unwrap().title, None);
    }

    /// Conferência da caracterização: a que perdeu a vaga (pedido novo levou ela
    /// depois do último ponto de espera) não grava cartão nem recado; o pedido
    /// de ativar não repete sozinho, mas repete quando o usuário pede.
    #[tokio::test]
    async fn conferencia_interrompida_nao_grava_e_botao_repete_o_pedido() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("p");
        std::fs::create_dir_all(proj.join(".argus")).unwrap();
        // Projeto não aprovado: a conferência só pede para ativar, sem rodar nada.
        std::fs::write(
            proj.join(crate::caracterizacao::CONFIG),
            r#"{"comando":"true","esperado":"e.txt"}"#,
        )
        .unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(FakeTitler)],
            Some(Db::open(dir.path().join("t.db")).unwrap()),
        );
        let id = o.submit(&proj, "fake-titler", "oi").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let cartoes = |o: &Orchestrator| {
            o.history(id)
                .iter()
                .filter(|e| matches!(e, AgentEvent::Caracterizacao(_)))
                .count()
        };
        async fn pousa(o: &Orchestrator, id: TaskId) {
            for _ in 0..200 {
                if !o.inner.carac_voo.lock().unwrap().contains_key(&id) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("conferência não terminou");
        }
        let base = cartoes(&o);
        o.conferir_caracterizacao(id, proj.clone(), proj.clone(), None, false, true);
        // Como `parar_caracterizacao` chegando tarde demais para o `abort`.
        o.inner.carac_voo.lock().unwrap().remove(&id);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(cartoes(&o), base, "conferência interrompida gravou cartão");
        assert!(!o.inner.carac_recado.lock().unwrap().contains_key(&id));

        o.conferir_caracterizacao(id, proj.clone(), proj.clone(), None, false, true);
        pousa(&o, id).await;
        assert_eq!(cartoes(&o), base + 1);
        o.conferir_caracterizacao(id, proj.clone(), proj.clone(), None, false, true);
        pousa(&o, id).await;
        assert_eq!(cartoes(&o), base + 1, "pedido de ativar repetiu sozinho");
        o.conferir_caracterizacao_agora(id).unwrap();
        pousa(&o, id).await;
        assert_eq!(
            cartoes(&o),
            base + 2,
            "\"Conferir de novo\" não mostrou o pedido"
        );
    }

    /// A conferência automática respeita o intervalo entre uma e outra na mesma
    /// pasta; o pedido do usuário (forçado) roda sempre.
    #[tokio::test]
    async fn conferencia_automatica_respeita_intervalo() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("p");
        std::fs::create_dir_all(proj.join(".argus")).unwrap();
        std::fs::write(
            proj.join(crate::caracterizacao::CONFIG),
            r#"{"comando":"true","esperado":"e.txt"}"#,
        )
        .unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(FakeTitler)],
            Some(Db::open(dir.path().join("t.db")).unwrap()),
        );
        let id = o.submit(&proj, "fake-titler", "oi").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        async fn pousa(o: &Orchestrator, id: TaskId) {
            for _ in 0..200 {
                if !o.inner.carac_voo.lock().unwrap().contains_key(&id) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("conferência não terminou");
        }
        // Primeira automática: sem registro anterior, roda e grava o instante.
        o.conferir_caracterizacao(id, proj.clone(), proj.clone(), None, false, false);
        pousa(&o, id).await;
        // Segunda logo depois: dentro do intervalo, não roda.
        o.conferir_caracterizacao(id, proj.clone(), proj.clone(), None, false, false);
        assert!(
            !o.inner.carac_voo.lock().unwrap().contains_key(&id),
            "automática rodou dentro do intervalo"
        );
        // Forçada (botão ou pendente): roda sempre.
        o.conferir_caracterizacao(id, proj.clone(), proj.clone(), None, false, true);
        assert!(
            o.inner.carac_voo.lock().unwrap().contains_key(&id),
            "conferência forçada não rodou"
        );
    }

    /// Provedor falso que informa falha no `Result` e sai com código 0, como a
    /// CLI do claude faz quando o modelo não existe. Cada palavra da linha vira
    /// um evento `Result` com o `ok` ajustado.
    struct FakeResult(PathBuf);
    impl AgentProvider for FakeResult {
        fn id(&self) -> &str {
            "fake-result"
        }
        fn display_name(&self) -> &str {
            "Fake Result"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn task_command(
            &self,
            p: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            let mut c = CommandSpec::new(if cfg!(windows) { "cmd" } else { "sh" })
                .cwd(cwd)
                .stdin(p);
            let script = self.0.to_string_lossy().into_owned();
            c.args = if cfg!(windows) {
                vec!["/c".into(), script]
            } else {
                vec![script]
            };
            c
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            match l.trim() {
                "RESULT_OK" => vec![AgentEvent::Result {
                    ok: true,
                    summary: String::new(),
                    cost: None,
                }],
                "RESULT_ERRO" => vec![AgentEvent::Result {
                    ok: false,
                    summary: "modelo inexistente".into(),
                    cost: None,
                }],
                _ => Vec::new(),
            }
        }
    }

    /// `Result { ok: false }` com saída 0 não pode virar "Concluída": o estado
    /// final respeita o que o agente informou, não só o código do processo.
    #[tokio::test]
    async fn resultado_com_erro_e_saida_zero_e_falha() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir
            .path()
            .join(if cfg!(windows) { "res.cmd" } else { "res.sh" });
        std::fs::write(&script, "echo RESULT_ERRO\n").unwrap();
        let dbp = dir.path().join("f.db");
        let o = Orchestrator::with_db(
            vec![Arc::new(FakeResult(script))],
            Some(Db::open(&dbp).unwrap()),
        );
        let id = o.submit(dir.path(), "fake-result", "oi").unwrap();
        match wait_final(&o, id).await {
            TaskState::Failed(msg) => assert!(msg.contains("agente informou falha"), "{msg}"),
            other => panic!("esperado Failed, veio {other:?}"),
        }
        assert!(o
            .history(id)
            .iter()
            .any(|e| matches!(e, AgentEvent::Result { ok: false, .. })));

        // O caminho de sucesso continua igual: saída 0 com `Result { ok: true }`.
        let script = dir
            .path()
            .join(if cfg!(windows) { "res2.cmd" } else { "res2.sh" });
        std::fs::write(&script, "echo RESULT_OK\n").unwrap();
        let o = Orchestrator::new(vec![Arc::new(FakeResult(script))]);
        let id = o.submit(dir.path(), "fake-result", "oi").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
    }

    /// Provider ACP falso: um script devolve `initialize` e um erro em
    /// `session/new`, sem depender da CLI do opencode.
    struct FakeAcp(PathBuf);
    impl AgentProvider for FakeAcp {
        fn id(&self) -> &str {
            "fake-acp"
        }
        fn display_name(&self) -> &str {
            "Fake ACP"
        }
        fn detect(&self) -> Option<PathBuf> {
            Some(self.0.clone())
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new(if cfg!(windows) { "cmd" } else { "sh" })
        }
        fn task_command(
            &self,
            _p: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            let mut c = CommandSpec::new(if cfg!(windows) { "cmd" } else { "sh" }).cwd(cwd);
            let script = self.0.to_string_lossy().into_owned();
            c.args = if cfg!(windows) {
                vec!["/c".into(), script]
            } else {
                vec![script]
            };
            c
        }
        fn acp(&self) -> bool {
            true
        }
        fn parse_line(&self, _l: &str) -> Vec<AgentEvent> {
            Vec::new()
        }
    }

    /// Provider com host persistente, sem depender da CLI: um script que conta
    /// cada mensagem num arquivo e responde com uma linha `result`. A linha
    /// `host N` identifica o processo, para provar reutilização e descarte.
    /// `N` sai do número de linhas já gravadas: hosts diferentes abrem em
    /// momentos diferentes e veem contagens diferentes, sem depender de relógio.
    struct HostFake(PathBuf, PathBuf);
    impl HostFake {
        fn new(dir: &Path) -> Self {
            let count = dir.join("contagem.txt");
            let script = dir.join(if cfg!(windows) { "host.cmd" } else { "host.sh" });
            let c = count.to_string_lossy().replace('\\', "/");
            let body = if cfg!(windows) {
                format!(
                    "@echo off\r\nfor /f %%n in ('%SystemRoot%\\System32\\find.exe /c /v \"\" ^< \"{}\"') do set hid=%%n\r\necho SESSION:host-%hid%\r\necho host %hid% >> \"{}\"\r\n:loop\r\nset /p linha=\r\nif errorlevel 1 exit /b\r\necho turno %hid% >> \"{}\"\r\necho {{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"%linha%\"]}}\r\ngoto loop\r\n",
                    c, c, c
                )
            } else {
                format!(
                    "hid=$(wc -l < '{}'); echo SESSION:host-$hid; echo host $hid >> '{}'; while read l; do echo turno $hid >> '{}'; printf '{{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"%s\"]}}\\n' \"$l\"; done\n",
                    c, c, c
                )
            };
            std::fs::write(&script, body).unwrap();
            std::fs::write(&count, "").unwrap();
            Self(script, count)
        }
    }
    impl AgentProvider for HostFake {
        fn id(&self) -> &str {
            "hostfake"
        }
        fn display_name(&self) -> &str {
            "Host Fake"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn task_command(
            &self,
            prompt: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            CommandSpec::new("cmd").stdin(prompt).cwd(cwd)
        }
        fn host_command(
            &self,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> Option<CommandSpec> {
            let script = self.0.to_string_lossy().into_owned();
            let c = if cfg!(windows) {
                CommandSpec::new("cmd").arg("/c").arg(script)
            } else {
                CommandSpec::new("sh").arg(script)
            };
            Some(c.cwd(cwd))
        }
        fn host_message(&self, _prompt: &str, id: &str) -> String {
            // O script devolve este id em `user_message_uuids`.
            id.to_string()
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            if let Some(s) = l.trim().strip_prefix("SESSION:") {
                return vec![AgentEvent::Session(s.to_string())];
            }
            if l.contains("\"result\"") {
                vec![AgentEvent::Result {
                    ok: true,
                    summary: "ok".into(),
                    cost: None,
                }]
            } else {
                vec![]
            }
        }
        fn host_turn_ended(&self, l: &str) -> bool {
            l.contains("\"result\"")
        }
    }

    /// Host persistente que devolve um `result` com `is_error` ajustável. Serve
    /// para provar o bug do claude em modo host: a CLI informa falha no `result`
    /// mas mantém o processo vivo, então o código de saída não existe.
    struct HostResult(PathBuf);
    impl HostResult {
        fn new(dir: &Path, erro: bool) -> Self {
            let script = dir.join(if cfg!(windows) {
                "result.cmd"
            } else {
                "result.sh"
            });
            let is_error = if erro { "true" } else { "false" };
            let body = if cfg!(windows) {
                format!(
                    "@echo off\r\necho SESSION:host-result\r\n:loop\r\nset /p l=\r\nif errorlevel 1 exit /b\r\necho {{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"%l%\"],\"is_error\":{is_error}}}\r\ngoto loop\r\n"
                )
            } else {
                format!(
                    "echo SESSION:host-result; while read l; do printf '{{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"%s\"],\"is_error\":{is_error}}}\\n' \"$l\"; done\n"
                )
            };
            std::fs::write(&script, body).unwrap();
            Self(script)
        }
    }
    impl AgentProvider for HostResult {
        fn id(&self) -> &str {
            "hostresult"
        }
        fn display_name(&self) -> &str {
            "Host Result"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn task_command(
            &self,
            prompt: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            CommandSpec::new(if cfg!(windows) { "cmd" } else { "sh" })
                .stdin(prompt)
                .cwd(cwd)
        }
        fn host_command(
            &self,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> Option<CommandSpec> {
            let script = self.0.to_string_lossy().into_owned();
            let c = if cfg!(windows) {
                CommandSpec::new("cmd").arg("/c").arg(script)
            } else {
                CommandSpec::new("sh").arg(script)
            };
            Some(c.cwd(cwd))
        }
        fn host_message(&self, _prompt: &str, id: &str) -> String {
            id.to_string()
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            if let Some(s) = l.trim().strip_prefix("SESSION:") {
                return vec![AgentEvent::Session(s.to_string())];
            }
            if l.contains("\"result\"") {
                let erro = l.contains("\"is_error\":true");
                vec![AgentEvent::Result {
                    ok: !erro,
                    summary: String::new(),
                    cost: None,
                }]
            } else {
                vec![]
            }
        }
        fn host_turn_ended(&self, l: &str) -> bool {
            l.contains("\"result\"")
        }
    }

    /// Host que reproduz o claude 2.1.220: devolve o uuid no
    /// `command_lifecycle`, mas não põe `user_message_uuids` no `result`.
    /// `stale` faz o script soltar um result de outro comando depois do
    /// lifecycle e antes do result deste, para testar a filtragem.
    struct HostAck(PathBuf);
    impl HostAck {
        fn new(dir: &Path, stale: bool) -> Self {
            let count = dir.join("contagem.txt");
            let script = dir.join(if cfg!(windows) { "ack.cmd" } else { "ack.sh" });
            let c = count.to_string_lossy().replace('\\', "/");
            let extra = if stale {
                if cfg!(windows) {
                    "echo {\"type\":\"command_lifecycle\",\"command_uuid\":\"alheio\",\"state\":\"started\"}\r\necho {\"type\":\"result\",\"subtype\":\"success\"}\r\n"
                } else {
                    "echo '{\"type\":\"command_lifecycle\",\"command_uuid\":\"alheio\",\"state\":\"started\"}'; echo '{\"type\":\"result\",\"subtype\":\"success\"}'; "
                }
            } else {
                ""
            };
            let body = if cfg!(windows) {
                format!(
                    "@echo off\r\nfor /f %%n in ('%SystemRoot%\\System32\\find.exe /c /v \"\" ^< \"{}\"') do set hid=%%n\r\necho SESSION:host-%hid%\r\necho host %hid% >> \"{}\"\r\n:loop\r\nset /p linha=\r\nif errorlevel 1 exit /b\r\necho turno %hid% >> \"{}\"\r\necho {{\"type\":\"command_lifecycle\",\"command_uuid\":\"%linha%\",\"state\":\"started\"}}\r\n{}echo {{\"type\":\"result\",\"subtype\":\"success\"}}\r\ngoto loop\r\n",
                    c, c, c, extra
                )
            } else {
                format!(
                    "hid=$(wc -l < '{}'); echo SESSION:host-$hid; echo host $hid >> '{}'; while read l; do echo turno $hid >> '{}'; echo \"{{\\\"type\\\":\\\"command_lifecycle\\\",\\\"command_uuid\\\":\\\"$l\\\",\\\"state\\\":\\\"started\\\"}}\"; {}echo '{{\"type\":\"result\",\"subtype\":\"success\"}}'; done\n",
                    c, c, c, extra
                )
            };
            std::fs::write(&script, body).unwrap();
            std::fs::write(&count, "").unwrap();
            Self(script)
        }
    }
    impl AgentProvider for HostAck {
        fn id(&self) -> &str {
            "hostack"
        }
        fn display_name(&self) -> &str {
            "Host Ack"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn task_command(
            &self,
            prompt: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            CommandSpec::new(if cfg!(windows) { "cmd" } else { "sh" })
                .stdin(prompt)
                .cwd(cwd)
        }
        fn host_command(
            &self,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> Option<CommandSpec> {
            let script = self.0.to_string_lossy().into_owned();
            let c = if cfg!(windows) {
                CommandSpec::new("cmd").arg("/c").arg(script)
            } else {
                CommandSpec::new("sh").arg(script)
            };
            Some(c.cwd(cwd))
        }
        fn host_message(&self, _prompt: &str, id: &str) -> String {
            // O script devolve este id em `command_lifecycle.command_uuid`.
            id.to_string()
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            if let Some(s) = l.trim().strip_prefix("SESSION:") {
                return vec![AgentEvent::Session(s.to_string())];
            }
            if l.contains("\"result\"") {
                vec![AgentEvent::Result {
                    ok: true,
                    summary: "ok".into(),
                    cost: None,
                }]
            } else {
                vec![]
            }
        }
        fn host_turn_ended(&self, l: &str) -> bool {
            l.contains("\"result\"")
        }
    }

    /// Host de teste com resposta escrita pelo próprio teste. Recebe o id do
    /// turno como linha simples e devolve o que o script imprimir.
    struct HostScript(PathBuf);
    impl AgentProvider for HostScript {
        fn id(&self) -> &str {
            "hostscript"
        }
        fn display_name(&self) -> &str {
            "Host Script"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn task_command(
            &self,
            prompt: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            CommandSpec::new(if cfg!(windows) { "cmd" } else { "sh" })
                .stdin(prompt)
                .cwd(cwd)
        }
        fn host_command(
            &self,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> Option<CommandSpec> {
            let script = self.0.to_string_lossy().into_owned();
            let c = if cfg!(windows) {
                CommandSpec::new("cmd").arg("/c").arg(script)
            } else {
                CommandSpec::new("sh").arg(script)
            };
            Some(c.cwd(cwd))
        }
        fn host_message(&self, _prompt: &str, id: &str) -> String {
            id.to_string()
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            if let Some(s) = l.trim().strip_prefix("SESSION:") {
                return vec![AgentEvent::Session(s.to_string())];
            }
            if l.contains("\"result\"") {
                vec![AgentEvent::Result {
                    ok: true,
                    summary: "ok".into(),
                    cost: None,
                }]
            } else {
                vec![]
            }
        }
        fn host_turn_ended(&self, l: &str) -> bool {
            l.contains("\"result\"")
        }
    }

    /// Host que passa do limite de contexto no meio do turno. Registra o que
    /// recebe para o teste conferir a ordem.
    #[cfg(unix)]
    struct HostCompact(PathBuf);
    #[cfg(unix)]
    impl AgentProvider for HostCompact {
        fn id(&self) -> &str {
            "hostcompact"
        }
        fn display_name(&self) -> &str {
            "Host Compact"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("sh")
        }
        fn task_command(&self, prompt: &str, cwd: &Path, _s: Option<&str>, _o: &TurnOptions) -> CommandSpec {
            CommandSpec::new("sh").stdin(prompt).cwd(cwd)
        }
        fn host_command(&self, cwd: &Path, _s: Option<&str>, _o: &TurnOptions) -> Option<CommandSpec> {
            Some(CommandSpec::new("sh").arg(self.0.to_string_lossy().into_owned()).cwd(cwd))
        }
        fn host_message(&self, prompt: &str, id: &str) -> String {
            format!("{id} {}", prompt.split_whitespace().next().unwrap_or(""))
        }
        fn host_interrupt_message(&self, _request_id: &str) -> Option<String> {
            Some("0 INTERRUPT".into())
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            match l.trim() {
                "SESSION" => vec![AgentEvent::Session("s1".into())],
                "TOOL" => vec![AgentEvent::ToolUse {
                    name: "Bash".into(),
                    input: serde_json::json!({}),
                }],
                "CONTEXT" => vec![AgentEvent::Context(crate::agents::context::ContextUsage {
                    input_tokens: AUTOCOMPACT_DEFAULT,
                    ..Default::default()
                })],
                "TOOLRESULT" => vec![AgentEvent::ToolResult {
                    ok: true,
                    output: String::new(),
                }],
                l if l.contains("\"result\"") => vec![AgentEvent::Result {
                    ok: true,
                    summary: "ok".into(),
                    cost: None,
                }],
                _ => vec![],
            }
        }
        fn host_turn_ended(&self, l: &str) -> bool {
            l.contains("\"result\"")
        }
    }

    /// Contexto acima do limite no meio do turno: interrompe depois da
    /// ferramenta, compacta e retoma o pedido, no mesmo host.
    #[cfg(unix)]
    #[tokio::test]
    async fn host_compacts_in_the_middle_of_the_turn() {
        let dir = tempfile::tempdir().unwrap();
        let recebido = dir.path().join("recebido.txt");
        let script = dir.path().join("compacta.sh");
        let r = recebido.to_string_lossy();
        let body = format!(
            r#"fim() {{ printf '{{"type":"result","user_message_uuids":["%s"]}}\n' "$1"; }}
read id texto; echo "$texto" >> '{r}'
printf 'SESSION\nTOOL\nCONTEXT\nTOOLRESULT\n'
read x sinal; echo "$sinal" >> '{r}'
fim "$id"
read id texto; echo "$texto" >> '{r}'
fim "$id"
read id texto; echo "$texto" >> '{r}'
fim "$id"
read resto
"#
        );
        std::fs::write(&script, body).unwrap();
        let o = Orchestrator::new(vec![Arc::new(HostCompact(script))]);
        let id = o.submit(dir.path(), "hostcompact", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let raw = std::fs::read_to_string(&recebido).unwrap();
        assert_eq!(
            raw.lines().collect::<Vec<_>>(),
            ["um", "INTERRUPT", "/compact", "Continue"],
            "{raw}"
        );
        o.discard_host(id);
    }

    /// Provider que imprime a fixture real do claude (via `type`/`cat`) e usa o parser real.
    struct Replay(PathBuf, crate::agents::claude::ClaudeProvider);
    impl AgentProvider for Replay {
        fn id(&self) -> &str {
            "replay"
        }
        fn display_name(&self) -> &str {
            "Replay"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn task_command(
            &self,
            _p: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            let f = self.0.to_string_lossy().into_owned();
            let c = if cfg!(windows) {
                CommandSpec::new("cmd")
                    .arg("/c")
                    .arg("type")
                    .arg(f.replace('/', "\\"))
            } else {
                CommandSpec::new("cat").arg(f)
            };
            c.cwd(cwd)
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            self.1.parse_line(l)
        }
    }

    /// O ciclo do Enxame no fluxo real: o papel do elenco vira `Brief` quando o
    /// subagente nasce e some quando ele termina. Usa a mesma gravação de um
    /// turno de verdade do claude, cujo `subagent_type` é `general-purpose`.
    #[tokio::test]
    async fn o_papel_do_elenco_vira_brief_e_sai_no_fim() {
        use crate::agents::elenco::Papel;
        const SUB: &str = "toolu_01CsNFNQqgKLL88nwZezfZRE";
        let dir = tempfile::tempdir().unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("claude_subagent.jsonl");
        let prov: Arc<dyn AgentProvider> = Arc::new(Replay(fixture, Default::default()));
        let o = Orchestrator::new(vec![prov]);
        let id = o
            .submit(dir.path(), "replay", "liste com um subagente")
            .unwrap();
        o.set_elenco(
            id,
            vec![Papel {
                nome: "general-purpose".into(),
                descricao: "varre".into(),
                arquivos: vec!["src/varredura/**".into()],
                criterio: "a lista sai completa".into(),
            }],
        )
        .unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);

        let quem = crate::mural::Quem::sub(id as i64, SUB);
        // Terminou: o brief saiu junto. Enquanto rodava ele existiu — é o que o
        // `dono` abaixo prova não valer mais.
        assert!(
            crate::mural::global().briefs().iter().all(|b| b.de != quem),
            "brief de subagente encerrado não pode segurar terreno"
        );
        assert_ne!(
            crate::mural::global().dono("src/varredura/a.rs"),
            Some(quem)
        );
    }

    /// Conversa sem elenco não muda de comportamento: nenhum brief aparece.
    #[tokio::test]
    async fn conversa_sem_elenco_nao_declara_nada() {
        let antes = crate::mural::global().briefs().len();
        let dir = tempfile::tempdir().unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("claude_subagent.jsonl");
        let prov: Arc<dyn AgentProvider> = Arc::new(Replay(fixture, Default::default()));
        let o = Orchestrator::new(vec![prov]);
        let id = o
            .submit(dir.path(), "replay", "liste com um subagente")
            .unwrap();
        assert!(o.elenco(id).is_empty());
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert_eq!(
            crate::mural::global().briefs().len(),
            antes,
            "sem elenco, nada é declarado"
        );
    }

    #[tokio::test]
    async fn subagent_events_are_persisted_and_read_back() {
        const SUB: &str = "toolu_01CsNFNQqgKLL88nwZezfZRE";
        let dir = tempfile::tempdir().unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("claude_subagent.jsonl");
        let dbp = dir.path().join("h.db");
        let mk = || {
            let prov: Arc<dyn AgentProvider> =
                Arc::new(Replay(fixture.clone(), Default::default()));
            Orchestrator::with_db(vec![prov], Some(Db::open(&dbp).unwrap()))
        };
        let o = mk();
        let mut rx = o.subscribe();
        let id = o
            .submit(dir.path(), "replay", "liste com um subagente")
            .unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);

        // Ao vivo: início, evento interno marcado e fim chegam pelo broadcast.
        let mut live = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let OrchestratorEvent::Agent { event, .. } = ev {
                live.push(event);
            }
        }
        assert!(
            live.iter().any(
                |e| matches!(e, AgentEvent::SubagentStart { id, parent: None, .. } if id == SUB)
            ),
            "{live:?}"
        );
        assert!(live
            .iter()
            .any(|e| matches!(e, AgentEvent::Scoped { subagent, .. } if subagent == SUB)));
        assert!(live
            .iter()
            .any(|e| matches!(e, AgentEvent::SubagentEnd { id, ok: true, .. } if id == SUB)));

        // A ocupação de contexto foi ao vivo, mas não para o histórico.
        assert!(live.iter().any(|e| matches!(e, AgentEvent::Context(_))));
        drop(o);

        // Do disco, noutra instância.
        let o = mk();
        // Último pedido do agente principal (o do subagente não conta), com a
        // janela informada pelo `result`; sobrevive ao reinício.
        let c = o.task(id).unwrap().context.expect("contexto salvo");
        assert_eq!((c.total(), c.window), (40538, Some(1_000_000)));
        // Os hooks da fixture também vão ao histórico; aqui interessa o resto.
        let kinds: Vec<&str> = o
            .history(id)
            .iter()
            .map(|e| e.kind())
            .filter(|k| *k != "Hook")
            .collect();
        assert_eq!(
            kinds,
            [
                "User",
                "Session",
                "ToolUse",
                "SubagentStart",
                "ToolUse",
                "ToolResult",
                "SubagentStats",
                "SubagentEnd",
                "Text",
                "Usage",
                "Result"
            ]
        );
        let subs = o.subagents(id);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].id, SUB);
        assert_eq!(subs[0].description, "Listar arquivos da pasta");
        assert_eq!(subs[0].result.as_deref(), Some("- alfa.txt\n- beta.md"));
        let h = o.subagent_history(id, SUB);
        assert_eq!(h.len(), 5, "{h:?}");
        assert!(matches!(&h[0], AgentEvent::SubagentStart { .. }));
        assert!(matches!(&h[1], AgentEvent::ToolUse { name, .. } if name == "Glob"));
        assert!(matches!(&h[2], AgentEvent::ToolResult { ok: true, .. }));
        assert!(matches!(
            &h[3],
            AgentEvent::SubagentStats {
                tokens: Some(29039),
                ..
            }
        ));
        assert!(matches!(&h[4], AgentEvent::SubagentEnd { ok: true, .. }));
        assert!(o.subagent_history(id, "nao-existe").is_empty());
        // A coluna do banco separa principal e subagente.
        let recs = o.db().unwrap().list_events(id as i64).unwrap();
        assert_eq!(
            recs.iter()
                .filter(|r| r.subagent.as_deref() == Some(SUB))
                .count(),
            5
        );
        assert_eq!(
            recs.iter()
                .filter(|r| r.subagent.is_none() && r.kind != "Hook")
                .count(),
            6
        );
    }

    fn stdin_echo_args() -> Vec<String> {
        if cfg!(windows) {
            vec!["/c".into(), "more".into()]
        } else {
            vec!["-c".into(), "cat".into()]
        }
    }

    fn script_args(lines: &[&str]) -> Vec<String> {
        if cfg!(windows) {
            vec![
                "/c".into(),
                lines
                    .iter()
                    .map(|l| format!("echo {l}"))
                    .collect::<Vec<_>>()
                    .join("& "),
            ]
        } else {
            vec![
                "-c".into(),
                lines
                    .iter()
                    .map(|l| format!("echo {l}"))
                    .collect::<Vec<_>>()
                    .join("; "),
            ]
        }
    }

    fn echo_args(text: &str) -> Vec<String> {
        if cfg!(windows) {
            vec!["/c".into(), format!("echo {text}")]
        } else {
            vec!["-c".into(), format!("echo {text}")]
        }
    }
    fn sleep_args() -> Vec<String> {
        if cfg!(windows) {
            vec!["/c".into(), "ping -n 30 127.0.0.1 >NUL".into()]
        } else {
            vec!["-c".into(), "sleep 30".into()]
        }
    }

    async fn wait_final(o: &Orchestrator, id: TaskId) -> TaskState {
        for _ in 0..300 {
            let s = o.task(id).unwrap().state;
            if !matches!(s, TaskState::Queued | TaskState::Running) {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("timeout")
    }

    async fn wait_host_turns(count: &Path, n: usize) {
        for _ in 0..200 {
            if std::fs::read_to_string(count)
                .map(|s| s.matches("turno ").count())
                .unwrap_or(0)
                >= n
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("timeout esperando {n} turnos no host");
    }

    #[tokio::test]
    async fn host_is_reused_between_turns() {
        let dir = tempfile::tempdir().unwrap();
        let fake = HostFake::new(dir.path());
        let count = fake.1.clone();
        let o = Orchestrator::new(vec![Arc::new(fake)]);
        let id = o.submit(dir.path(), "hostfake", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.reply(id, "dois").unwrap();
        wait_host_turns(&count, 2).await;
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let raw = std::fs::read_to_string(&count).unwrap();
        let hosts: Vec<&str> = raw.lines().filter(|l| l.starts_with("host ")).collect();
        let turns: Vec<&str> = raw.lines().filter(|l| l.starts_with("turno ")).collect();
        assert_eq!(hosts.len(), 1, "um host por conversa: {raw}");
        assert_eq!(turns.len(), 2, "dois turnos no mesmo host: {raw}");
        let hid = hosts[0].trim_start_matches("host ");
        assert!(
            turns.iter().all(|t| t.trim_start_matches("turno ") == hid),
            "{raw}"
        );
        o.discard_host(id);
    }

    /// O relato original do bug: o claude em host persistente manda
    /// `Result { ok: false }` e mantém o processo vivo. Chegar do `result` não
    /// pode virar "Concluída"; o sucesso continua igual.
    #[tokio::test]
    async fn host_result_com_erro_e_saida_zero_e_falha() {
        let dir = tempfile::tempdir().unwrap();
        let dbp = dir.path().join("f.db");
        let o = Orchestrator::with_db(
            vec![Arc::new(HostResult::new(dir.path(), true))],
            Some(Db::open(&dbp).unwrap()),
        );
        let id = o.submit(dir.path(), "hostresult", "oi").unwrap();
        match wait_final(&o, id).await {
            TaskState::Failed(msg) => assert!(msg.contains("agente informou falha"), "{msg}"),
            other => panic!("esperado Failed, veio {other:?}"),
        }
        assert!(o
            .history(id)
            .iter()
            .any(|e| matches!(e, AgentEvent::Result { ok: false, .. })));
        o.discard_host(id);

        let dbp = dir.path().join("ok.db");
        let o = Orchestrator::with_db(
            vec![Arc::new(HostResult::new(dir.path(), false))],
            Some(Db::open(&dbp).unwrap()),
        );
        let id = o.submit(dir.path(), "hostresult", "oi").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.discard_host(id);
    }

    /// Host que, depois do primeiro turno, acorda sozinho (como o claude com o
    /// fim de um comando em segundo plano): `init`, um texto e um `result` sem
    /// correlação com nenhum pedido. Só `sh`: o caso é o mesmo em qualquer
    /// sistema, e o laço do vigia não depende de plataforma.
    /// Host que só responde depois de receber uma segunda mensagem no meio do
    /// turno, como o claude com steering: um `result` só, com os dois uuids.
    #[cfg(unix)]
    struct HostSteer(PathBuf);
    #[cfg(unix)]
    impl AgentProvider for HostSteer {
        fn id(&self) -> &str {
            "hoststeer"
        }
        fn display_name(&self) -> &str {
            "Host Steer"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("sh")
        }
        fn task_command(
            &self,
            prompt: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            CommandSpec::new("sh").stdin(prompt).cwd(cwd)
        }
        fn host_command(
            &self,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> Option<CommandSpec> {
            Some(
                CommandSpec::new("sh")
                    .arg(self.0.to_string_lossy().into_owned())
                    .cwd(cwd),
            )
        }
        fn host_message(&self, prompt: &str, id: &str) -> String {
            format!("{id}|{prompt}")
        }
        fn host_steer(&self) -> bool {
            true
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            if let Some(s) = l.trim().strip_prefix("SESSION:") {
                return vec![AgentEvent::Session(s.to_string())];
            }
            if let Some(t) = l.trim().strip_prefix("TEXT:") {
                return vec![AgentEvent::Text(t.to_string())];
            }
            if l.contains("\"result\"") {
                vec![AgentEvent::Result {
                    ok: true,
                    summary: "ok".into(),
                    cost: None,
                }]
            } else {
                vec![]
            }
        }
        fn host_turn_ended(&self, l: &str) -> bool {
            l.contains("\"result\"")
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn steer_entrega_mensagem_ao_turno_em_andamento() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("steer.sh");
        std::fs::write(
            &script,
            "read a; echo SESSION:s-1; read b; printf 'TEXT:%s\\n' \"${b#*|}\"; \
             printf '{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"%s\",\"%s\"]}\\n' \"${a%%|*}\" \"${b%%|*}\"; \
             while read l; do :; done\n",
        )
        .unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(HostSteer(script))],
            Some(Db::open(dir.path().join("t.db")).unwrap()),
        );
        let id = o.submit(dir.path(), "hoststeer", "um").unwrap();
        let mut entregue = false;
        for _ in 0..100 {
            if o.steer(id, "mudança de planos").await.unwrap() {
                entregue = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(entregue, "o turno em andamento não aceitou a mensagem");
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let h = o.history(id);
        assert!(
            h.iter()
                .any(|e| matches!(e.inner(), AgentEvent::User(t) if t == "mudança de planos")),
            "{h:?}"
        );
        assert!(
            h.iter()
                .any(|e| matches!(e.inner(), AgentEvent::Text(t) if t == "mudança de planos")),
            "{h:?}"
        );
        // Turno encerrado: não há o que guiar, quem chama põe na fila.
        assert!(!o.steer(id, "depois").await.unwrap());
        o.discard_host(id);
    }

    #[cfg(unix)]
    struct HostWake(PathBuf);
    #[cfg(unix)]
    impl HostWake {
        fn new(dir: &Path) -> Self {
            let script = dir.join("wake.sh");
            let body = "echo SESSION:host-1; n=0; while read l; do n=$((n+1)); \
                printf '{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"%s\"]}\\n' \"$l\"; \
                if [ $n -eq 1 ]; then sleep 0.5; echo '{\"type\":\"system\",\"subtype\":\"init\"}'; \
                echo 'TEXT:acordei sozinho'; echo '{\"type\":\"result\",\"subtype\":\"success\"}'; fi; done\n";
            std::fs::write(&script, body).unwrap();
            Self(script)
        }
    }
    #[cfg(unix)]
    impl AgentProvider for HostWake {
        fn id(&self) -> &str {
            "hostwake"
        }
        fn display_name(&self) -> &str {
            "Host Wake"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("sh")
        }
        fn task_command(
            &self,
            prompt: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            CommandSpec::new("sh").stdin(prompt).cwd(cwd)
        }
        fn host_command(
            &self,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> Option<CommandSpec> {
            Some(
                CommandSpec::new("sh")
                    .arg(self.0.to_string_lossy().into_owned())
                    .cwd(cwd),
            )
        }
        fn host_message(&self, _prompt: &str, id: &str) -> String {
            id.to_string()
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            if let Some(s) = l.trim().strip_prefix("SESSION:") {
                return vec![AgentEvent::Session(s.to_string())];
            }
            if let Some(t) = l.trim().strip_prefix("TEXT:") {
                return vec![AgentEvent::Text(t.to_string())];
            }
            if l.contains("\"result\"") {
                vec![AgentEvent::Result {
                    ok: true,
                    summary: "ok".into(),
                    cost: None,
                }]
            } else {
                vec![]
            }
        }
        fn host_turn_ended(&self, l: &str) -> bool {
            l.contains("\"result\"")
        }
        fn host_turn_started(&self, l: &str) -> bool {
            l.contains("\"init\"") || l.starts_with("TEXT:")
        }
    }

    /// O bug da conversa 64: a CLI acordou sozinha com a conversa parada, fez o
    /// trabalho e respondeu, e nada apareceu até o usuário mandar outra
    /// mensagem. Agora o turno de segundo plano aparece na hora — estado
    /// "trabalhando", o texto e o fim — e o pedido seguinte ainda usa o host.
    #[cfg(unix)]
    #[tokio::test]
    async fn turno_que_a_cli_abre_sozinha_aparece_sem_novo_pedido() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::new(vec![Arc::new(HostWake::new(dir.path()))]);
        let mut rx = o.subscribe();
        let id = o.submit(dir.path(), "hostwake", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);

        // Sem `reply`: só o que a CLI faz sozinha.
        let mut viu_running = false;
        let mut viu_texto = false;
        let mut fechou = false;
        let limite = tokio::time::Instant::now() + Duration::from_secs(10);
        while !fechou {
            let ev = tokio::time::timeout_at(limite, rx.recv())
                .await
                .expect("o turno de segundo plano não apareceu sem um novo pedido")
                .unwrap();
            match ev {
                OrchestratorEvent::Agent {
                    task,
                    event: AgentEvent::Text(t),
                } if task == id && t == "acordei sozinho" => {
                    assert!(
                        viu_running,
                        "o texto chegou sem a conversa estar trabalhando"
                    );
                    viu_texto = true;
                }
                OrchestratorEvent::StateChanged {
                    task,
                    state: TaskState::Running,
                } if task == id && !viu_texto => {
                    viu_running = true;
                }
                OrchestratorEvent::StateChanged {
                    task,
                    state: TaskState::Completed,
                } if task == id && viu_texto => {
                    fechou = true;
                }
                _ => {}
            }
        }
        assert_eq!(o.task(id).unwrap().state, TaskState::Completed);

        // O vigia devolve o leitor: o pedido seguinte roda no mesmo host e
        // termina com o result dele, não com um resto do turno sozinho.
        o.reply(id, "dois").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.discard_host(id);
    }

    /// O turno acaba, o subagente solto continua. Era o caso que o `TaskState`
    /// sozinho não sabia contar: `Completed` na conversa e trabalho vivo dentro
    /// dela, com o processo ainda de pé para o próximo pedido.
    #[tokio::test]
    async fn painel_separa_o_fim_do_turno_do_fim_do_subagente() {
        use super::super::segundo_plano::{BackgroundTaskState, SessionHostState, TurnState};
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::new(vec![Arc::new(HostFake::new(dir.path()))]);
        let id = o.submit(dir.path(), "hostfake", "um").unwrap();
        let t = o.task(id).unwrap();
        o.record(
            id,
            &t,
            1,
            AgentEvent::SubagentStart {
                id: "tA".into(),
                parent: None,
                description: "varrer".into(),
                subagent_type: "general-purpose".into(),
                prompt: "varra".into(),
            },
        );
        o.record(id, &t, 1, AgentEvent::SubagentDetached { id: "tA".into() });
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);

        let c = o.painel_da(id).expect("painel da conversa");
        assert_eq!(c.turno, TurnState::Completed);
        assert_eq!(c.tarefa("tA").unwrap().status, BackgroundTaskState::Running);
        assert_eq!(c.ativas().len(), 1);
        // Turno terminado bem mantém o host: o próximo pedido reaproveita.
        assert_eq!(c.host, SessionHostState::Idle);

        // Descartar o host é decisão do Argus, e aí o que estava vivo fica
        // desconhecido — nunca concluído, porque não devolveu nada.
        o.discard_host(id);
        let c = o.painel_da(id).unwrap();
        assert_eq!(c.host, SessionHostState::Stopped);
        assert_eq!(c.tarefa("tA").unwrap().status, BackgroundTaskState::Unknown);
        assert_eq!(
            c.turno,
            TurnState::Completed,
            "o turno já tinha terminado bem"
        );
    }

    /// Reiniciar o Argus não transforma tarefa concluída em tarefa em execução,
    /// nem tarefa em execução em tarefa concluída (4.5 e regra 10 do 4.7).
    #[tokio::test]
    async fn reiniciar_reconcilia_o_trabalho_em_segundo_plano() {
        use super::super::segundo_plano::BackgroundTaskState as S;
        let dir = tempfile::tempdir().unwrap();
        let dbp = dir.path().join("t.db");
        let id = {
            let o = Orchestrator::with_db(
                vec![Arc::new(HostFake::new(dir.path()))],
                Some(Db::open(&dbp).unwrap()),
            );
            let id = o.submit(dir.path(), "hostfake", "um").unwrap();
            let t = o.task(id).unwrap();
            for ev in [
                AgentEvent::SubagentStart {
                    id: "feito".into(),
                    parent: None,
                    description: "terminou".into(),
                    subagent_type: "general-purpose".into(),
                    prompt: "p".into(),
                },
                AgentEvent::SubagentEnd {
                    id: "feito".into(),
                    ok: true,
                    result: "r".into(),
                },
                AgentEvent::SubagentStart {
                    id: "solto".into(),
                    parent: None,
                    description: "continuava".into(),
                    subagent_type: "general-purpose".into(),
                    prompt: "p".into(),
                },
                AgentEvent::SubagentDetached { id: "solto".into() },
            ] {
                o.record(id, &t, 1, ev);
            }
            assert_eq!(wait_final(&o, id).await, TaskState::Completed);
            o.discard_host(id);
            id
        };

        // App fechado e reaberto sobre o mesmo banco.
        let o = Orchestrator::with_db(vec![], Some(Db::open(&dbp).unwrap()));
        let c = o.painel_da(id).expect("o painel volta do banco");
        assert_eq!(
            c.tarefa("feito").unwrap().status,
            S::Succeeded,
            "o que terminou continua terminado"
        );
        assert_eq!(c.tarefa("feito").unwrap().summary, "terminou");
        let solto = c.tarefa("solto").unwrap();
        assert_eq!(
            solto.status,
            S::Unknown,
            "o que estava vivo não volta vivo nem vira sucesso"
        );
        assert!(!solto.motivo.is_empty(), "e a causa fica registrada");
        assert!(
            c.ativas().is_empty(),
            "nada volta como trabalho em andamento"
        );
    }

    /// A contagem do trabalho em segundo plano soma a lista corrente da CLI e os
    /// subagentes soltos, e o `SubagentEnd` de um subagente comum não desconta um
    /// solto. Ao descartar o host, o que morre vira aviso no chat.
    #[tokio::test]
    async fn conta_trabalho_em_segundo_plano_e_avisa_ao_descartar() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::new(vec![Arc::new(HostFake::new(dir.path()))]);
        let id = o.submit(dir.path(), "hostfake", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let t = o.task(id).unwrap();

        o.record(id, &t, 1, AgentEvent::BackgroundTasks { live: 2 });
        o.record(
            id,
            &t,
            1,
            AgentEvent::SubagentDetached { id: "solto".into() },
        );
        assert_eq!(o.background_live(id), 3);

        // Subagente comum terminando: não mexe no solto.
        o.record(
            id,
            &t,
            1,
            AgentEvent::SubagentEnd {
                id: "outro".into(),
                ok: true,
                result: String::new(),
            },
        );
        assert_eq!(o.background_live(id), 3);
        o.record(
            id,
            &t,
            1,
            AgentEvent::SubagentEnd {
                id: "solto".into(),
                ok: true,
                result: String::new(),
            },
        );
        assert_eq!(o.background_live(id), 2);

        // A lista é o valor corrente, não um acumulado.
        o.record(id, &t, 1, AgentEvent::BackgroundTasks { live: 1 });
        assert_eq!(o.background_live(id), 1);

        let mut rx = o.subscribe();
        o.discard_host(id);
        let aviso = loop {
            match rx.try_recv() {
                Ok(OrchestratorEvent::Agent {
                    event: AgentEvent::Notice { text, .. },
                    ..
                }) => break Some(text),
                Ok(_) => continue,
                Err(_) => break None,
            }
        };
        assert_eq!(
            aviso.as_deref(),
            Some("1 tarefa encerrada em segundo plano junto com o processo do agente")
        );
        assert_eq!(o.background_live(id), 0, "o descarte zera a contagem");

        // Sem trabalho de pé, o descarte é mudo: aviso só quando morreu algo.
        let mut rx = o.subscribe();
        o.discard_host(id);
        assert!(
            !matches!(
                rx.try_recv(),
                Ok(OrchestratorEvent::Agent {
                    event: AgentEvent::Notice { .. },
                    ..
                })
            ),
            "descarte sem trabalho vivo não avisa nada"
        );
    }

    /// Espera o fim de um turno que fala com a CLI de verdade (minutos, não
    /// segundos como o `wait_final` dos falsos).
    async fn wait_final_real(o: &Orchestrator, id: TaskId) -> TaskState {
        for _ in 0..600 {
            let s = o.task(id).unwrap().state;
            if !matches!(s, TaskState::Queued | TaskState::Running) {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        panic!("timeout esperando o turno real terminar")
    }

    fn pid_vivo(pid: u32) -> bool {
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .expect("tasklist");
        String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
    }

    fn pids_do_host(o: &Orchestrator, id: TaskId) -> Vec<u32> {
        o.inner
            .host_pids
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .unwrap_or_default()
    }

    /// O turno que responde não pode encerrar a CLI: o mesmo processo atende o
    /// turno seguinte. Usa a CLI instalada e gasta tokens de verdade, por isso
    /// só roda sob demanda (`cargo test -- --ignored host_real`).
    #[tokio::test]
    #[ignore = "fala com a CLI claude de verdade"]
    async fn host_real_do_claude_sobrevive_entre_turnos() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::new(vec![Arc::new(super::super::claude::ClaudeProvider::new())]);
        let id = o
            .submit_with(
                dir.path(),
                "claude",
                "Responda apenas: um",
                SubmitOptions {
                    model: Some("claude-haiku-4-5-20251001".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            wait_final_real(&o, id).await,
            TaskState::Completed,
            "turno 1 nao completou"
        );
        let pids = pids_do_host(&o, id);
        assert_eq!(pids.len(), 1, "turno 1 devia abrir um host: {pids:?}");
        assert!(
            pid_vivo(pids[0]),
            "a CLI morreu depois de responder o turno 1 (pid {})",
            pids[0]
        );

        o.reply(id, "Responda apenas: dois").unwrap();
        assert_eq!(
            wait_final_real(&o, id).await,
            TaskState::Completed,
            "turno 2 nao completou"
        );
        let depois = pids_do_host(&o, id);
        assert_eq!(
            depois, pids,
            "turno 2 abriu outra CLI em vez de reaproveitar: {depois:?}"
        );
        assert!(
            pid_vivo(depois[0]),
            "a CLI morreu depois do turno 2 (pid {})",
            depois[0]
        );

        o.discard_host(id);
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(
            !pid_vivo(depois[0]),
            "o host ficou vivo depois do descarte (pid {})",
            depois[0]
        );
    }

    #[tokio::test]
    async fn changing_model_discards_host() {
        let dir = tempfile::tempdir().unwrap();
        let fake = HostFake::new(dir.path());
        let count = fake.1.clone();
        let o = Orchestrator::new(vec![Arc::new(fake)]);
        let id = o.submit(dir.path(), "hostfake", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.set_model(id, Some("sonnet")).unwrap();
        o.reply(id, "dois").unwrap();
        wait_host_turns(&count, 2).await;
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let raw = std::fs::read_to_string(&count).unwrap();
        let hosts: Vec<&str> = raw.lines().filter(|l| l.starts_with("host ")).collect();
        assert_eq!(hosts.len(), 2, "modelo novo abre outro host: {raw}");
        assert_ne!(hosts[0], hosts[1], "{raw}");
        o.discard_host(id);
    }

    /// O host solta um result de outro prompt antes do result deste turno.
    /// Com `user_message_uuids`, o primeiro é descartado e o host continua.
    #[tokio::test]
    async fn stale_result_does_not_end_turn() {
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("contagem.txt");
        let script = dir.path().join(if cfg!(windows) {
            "stale.cmd"
        } else {
            "stale.sh"
        });
        let c = count.to_string_lossy().replace('\\', "/");
        let body = if cfg!(windows) {
            format!(
                "@echo off\r\nfor /f %%n in ('%SystemRoot%\\System32\\find.exe /c /v \"\" ^< \"{}\"') do set hid=%%n\r\necho SESSION:host-%hid%\r\necho host %hid% >> \"{}\"\r\n:loop\r\nset /p linha=\r\nif errorlevel 1 exit /b\r\necho turno %hid% >> \"{}\"\r\necho {{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"alheio\"]}}\r\necho {{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"%linha%\"]}}\r\ngoto loop\r\n",
                c, c, c
            )
        } else {
            format!(
                "hid=$(wc -l < '{}'); echo SESSION:host-$hid; echo host $hid >> '{}'; while read l; do echo turno $hid >> '{}'; echo '{{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"alheio\"]}}'; printf '{{\"type\":\"result\",\"subtype\":\"success\",\"user_message_uuids\":[\"%s\"]}}\\n' \"$l\"; done\n",
                c, c, c
            )
        };
        std::fs::write(&script, body).unwrap();
        std::fs::write(&count, "").unwrap();
        let o = Orchestrator::new(vec![Arc::new(HostScript(script))]);
        let id = o.submit(dir.path(), "hostscript", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.reply(id, "dois").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let raw = std::fs::read_to_string(&count).unwrap();
        assert_eq!(
            raw.lines().filter(|l| l.starts_with("host ")).count(),
            1,
            "{raw}"
        );
        assert_eq!(
            raw.lines().filter(|l| l.starts_with("turno ")).count(),
            2,
            "{raw}"
        );
        o.discard_host(id);
    }

    /// Sem `user_message_uuids`, um result de background poderia fechar o
    /// próximo turno. O host é descartado: cada turno abre o seu.
    #[tokio::test]
    async fn host_without_correlation_is_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("contagem.txt");
        let script = dir.path().join(if cfg!(windows) {
            "sem correlacao.cmd"
        } else {
            "sem-correlacao.sh"
        });
        let c = count.to_string_lossy().replace('\\', "/");
        let body = if cfg!(windows) {
            format!(
                "@echo off\r\nfor /f %%n in ('%SystemRoot%\\System32\\find.exe /c /v \"\" ^< \"{}\"') do set hid=%%n\r\necho SESSION:host-%hid%\r\necho host %hid% >> \"{}\"\r\n:loop\r\nset /p linha=\r\nif errorlevel 1 exit /b\r\necho turno %hid% >> \"{}\"\r\necho {{\"type\":\"result\",\"subtype\":\"success\"}}\r\necho {{\"type\":\"result\",\"subtype\":\"success\"}}\r\ngoto loop\r\n",
                c, c, c
            )
        } else {
            format!(
                "hid=$(wc -l < '{}'); echo SESSION:host-$hid; echo host $hid >> '{}'; while read l; do echo turno $hid >> '{}'; echo '{{\"type\":\"result\",\"subtype\":\"success\"}}'; echo '{{\"type\":\"result\",\"subtype\":\"success\"}}'; done\n",
                c, c, c
            )
        };
        std::fs::write(&script, body).unwrap();
        std::fs::write(&count, "").unwrap();
        let o = Orchestrator::new(vec![Arc::new(HostScript(script))]);
        let id = o.submit(dir.path(), "hostscript", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.reply(id, "dois").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let raw = std::fs::read_to_string(&count).unwrap();
        assert_eq!(
            raw.lines().filter(|l| l.starts_with("host ")).count(),
            2,
            "{raw}"
        );
        assert_eq!(
            raw.lines().filter(|l| l.starts_with("turno ")).count(),
            2,
            "{raw}"
        );
        o.discard_host(id);
    }

    /// O claude 2.1.220 não devolve `user_message_uuids`, mas confirma o uuid
    /// no `command_lifecycle`. Isso basta para manter um host por sessão.
    #[tokio::test]
    async fn lifecycle_ack_keeps_host_between_turns() {
        let dir = tempfile::tempdir().unwrap();
        let fake = HostAck::new(dir.path(), false);
        let count = dir.path().join("contagem.txt");
        let o = Orchestrator::new(vec![Arc::new(fake)]);
        let id = o.submit(dir.path(), "hostack", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.reply(id, "dois").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let raw = std::fs::read_to_string(&count).unwrap();
        assert_eq!(
            raw.lines().filter(|l| l.starts_with("host ")).count(),
            1,
            "um host por conversa: {raw}"
        );
        assert_eq!(
            raw.lines().filter(|l| l.starts_with("turno ")).count(),
            2,
            "dois turnos no mesmo host: {raw}"
        );
        o.discard_host(id);
    }

    /// Result sem confirmação do comando atual é de segundo plano: não fecha
    /// o turno, mesmo quando a CLI já mandou lifecycle antes.
    #[tokio::test]
    async fn result_without_current_ack_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let fake = HostAck::new(dir.path(), true);
        let count = dir.path().join("contagem.txt");
        let o = Orchestrator::new(vec![Arc::new(fake)]);
        let id = o.submit(dir.path(), "hostack", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.reply(id, "dois").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let raw = std::fs::read_to_string(&count).unwrap();
        assert_eq!(
            raw.lines().filter(|l| l.starts_with("host ")).count(),
            1,
            "{raw}"
        );
        assert_eq!(
            raw.lines().filter(|l| l.starts_with("turno ")).count(),
            2,
            "{raw}"
        );
        o.discard_host(id);
    }

    #[tokio::test]
    async fn runs_fake_and_broadcasts() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::new(vec![Arc::new(Fake(echo_args("ola")))]);
        let mut rx = o.subscribe();
        let id = o.submit(dir.path(), "fake", "x").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let mut got = false;
        while let Ok(ev) = rx.try_recv() {
            if let OrchestratorEvent::Agent {
                event: AgentEvent::Text(t),
                ..
            } = ev
            {
                got |= t == "ola";
            }
        }
        assert!(got);
        assert!(o.submit(dir.path(), "nope", "x").is_err());
    }

    /// Enquanto um "!comando" roda, nem pedido nem outro "!" entram na conversa;
    /// quando ele acaba, a conversa volta a aceitar os dois.
    #[cfg(unix)]
    #[tokio::test]
    async fn shell_do_usuario_segura_a_conversa_enquanto_roda() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::new(vec![Arc::new(Fake(echo_args("ola")))]);
        let id = o.submit(dir.path(), "fake", "x").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let o2 = o.clone();
        let longo = tokio::spawn(async move { o2.shell_do_usuario(id, "sleep 0.5").await });
        while !o.inner.shell_voo.lock().unwrap().contains(&id) {
            tokio::task::yield_now().await;
        }
        assert!(matches!(o.reply(id, "y"), Err(OrchestratorError::Busy)));
        assert!(matches!(
            o.shell_do_usuario(id, "echo b").await,
            Err(OrchestratorError::Busy)
        ));
        assert!(longo.await.unwrap().unwrap());
        assert!(o.shell_do_usuario(id, "echo b").await.unwrap());
        let r = o.reply(id, "y");
        assert!(!matches!(r, Err(OrchestratorError::Busy)), "{r:?}");
    }

    #[tokio::test]
    async fn cancel_kills() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::new(vec![Arc::new(Fake(sleep_args()))]);
        let id = o.submit(dir.path(), "fake", "x").unwrap();
        // Sem limite de concorrência: as duas rodam juntas e as duas são canceladas.
        let id2 = o.submit(dir.path(), "fake", "x").unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(o.task(id2).unwrap().state, TaskState::Running);
        o.cancel(id2).unwrap();
        o.cancel(id).unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Cancelled);
        assert_eq!(wait_final(&o, id2).await, TaskState::Cancelled);
    }

    #[test]
    fn aviso_de_retrato_parcial_em_pt_br() {
        let mut p = crate::checkpoints::Pulados {
            arquivos: 12345,
            bytes: 2_254_857_830,
            ..Default::default()
        };
        for d in ["a/b/", "c/d/", "e/f/", "g/h/"] {
            p.prefixos.insert(d.to_string());
        }
        let t = aviso_retrato_parcial(&p);
        assert!(
            t.contains("12.345 arquivos novos ficaram de fora (2150,4 MB)"),
            "{t}"
        );
        assert!(t.contains("em a/b/, c/d/, e/f/ e mais 1"), "{t}");
        assert_eq!(int_pt(999), "999");
        assert_eq!(int_pt(1000), "1.000");
    }

    /// Conversa 64: um comando liberado com a conversa aberta nunca chegava à
    /// CLI, porque o host reaproveitado tinha nascido com a lista antiga.
    #[test]
    fn comando_liberado_troca_o_host_mas_resume_e_add_dir_nao() {
        let linha = |extra: &[&str]| -> Vec<String> {
            let mut v: Vec<String> = [
                "-p",
                "--input-format",
                "stream-json",
                "--allowedTools",
                "Bash(git status:*)",
                "Edit",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect();
            v.extend(extra.iter().map(|s| s.to_string()));
            v.extend(
                [
                    "--disallowedTools",
                    "Bash(git push --force:*)",
                    "--permission-mode",
                    "auto",
                ]
                .iter()
                .map(|s| s.to_string()),
            );
            v
        };
        let chave = |args: Vec<String>, session: Option<&str>| HostKey {
            provider: "claude".into(),
            workdir: PathBuf::from("/p"),
            session: session.map(str::to_string),
            opts: TurnOptions::default(),
            perms: permission_args(&args),
        };
        assert_eq!(
            permission_args(&linha(&[])),
            [
                "--allowedTools",
                "Bash(git status:*)",
                "Edit",
                "--disallowedTools",
                "Bash(git push --force:*)",
                "--permission-mode",
                "auto"
            ]
        );
        let aberto = chave(linha(&[]), None);
        // Turno seguinte: `--resume` e um anexo novo não trocam o processo.
        let mut seguinte = linha(&[]);
        seguinte.extend(
            ["--resume", "s1", "--add-dir", "/anexos/64"]
                .iter()
                .map(|s| s.to_string()),
        );
        assert!(aberto.matches(&chave(seguinte, Some("s1"))));
        // Um comando liberado entra no meio da lista: o processo é trocado.
        assert!(!aberto.matches(&chave(linha(&["Bash(pacman -Q:*)"]), Some("s1"))));
    }

    #[test]
    fn cancel_preserves_host_only_with_cli_ack() {
        // lifecycle `cancelled` do comando atual: o host volta no próximo turno.
        assert!(host_survives_cancel(true, false, false, false));
        // `result` correlacionado também prova que o turno parou sem sair da CLI.
        assert!(host_survives_cancel(false, true, true, false));
        // Sem ack, ou com result de outro comando, o host não é confiável.
        assert!(!host_survives_cancel(false, false, false, false));
        assert!(!host_survives_cancel(false, true, false, false));
        // Processo que saiu nunca é reaproveitado, mesmo com ack.
        assert!(!host_survives_cancel(true, false, false, true));
    }

    #[tokio::test]
    async fn git_index_safe_waits_for_a_transient_lock() {
        if which::which("git").is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]).await.unwrap();
        let target = dir.path().to_path_buf();
        std::fs::write(target.join(".git/index.lock"), "").unwrap();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(180)).await;
            let _ = std::fs::remove_file(target.join(".git/index.lock"));
        });
        let out = git_index_safe(dir.path(), &["status", "-s"]).await.unwrap();
        assert_eq!(out, "");
    }

    #[tokio::test]
    async fn worktree_diff_and_discard() {
        if which::which("git").is_err() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let proj = root.path().join("proj");
        std::fs::create_dir(&proj).unwrap();
        std::fs::write(proj.join("a.txt"), "a\n").unwrap();
        for a in [
            vec!["init", "-q"],
            vec!["-c", "user.email=t@t", "-c", "user.name=t", "add", "."],
            vec![
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        ] {
            git(&proj, &a).await.unwrap();
        }
        let write = if cfg!(windows) {
            "echo novo> b.txt"
        } else {
            "echo novo > b.txt"
        };
        let args = if cfg!(windows) {
            vec!["/c".into(), write.into()]
        } else {
            vec!["-c".into(), write.into()]
        };
        let o = Orchestrator::new(vec![Arc::new(Fake(args))]);
        let id = o.submit(&proj, "fake", "x").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        // Repositório git sem preferência gravada: o padrão é a cópia isolada.
        assert_eq!(o.task(id).unwrap().mode, WorkMode::Isolated);
        let wt = o.task(id).unwrap().workdir.unwrap();
        assert_eq!(wt, worktree_path(&proj, id));
        let d = o.diff(id).await.unwrap();
        assert!(d.contains("b.txt"), "{d}");
        o.discard(id).await.unwrap();
        assert!(!wt.exists());
        assert_eq!(o.task(id).unwrap().state, TaskState::Discarded);
    }

    /// Excluir: cancela o turno, remove worktree e branch (isolado), não toca na
    /// pasta (direto), apaga do banco mantendo o consumo e não reaproveita o id.
    #[tokio::test]
    async fn delete_removes_task_worktree_and_keeps_usage() {
        if which::which("git").is_err() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let proj = root.path().join("proj");
        std::fs::create_dir(&proj).unwrap();
        git_repo(&proj).await;
        let dbp = root.path().join("h.db");
        let mk = |args: Vec<String>| {
            Orchestrator::with_db(vec![Arc::new(Fake(args))], Some(Db::open(&dbp).unwrap()))
        };

        let o = mk(script_args(&["SESSION:s1", "USAGE"]));
        let mut rx = o.subscribe();
        // Isolado, com worktree e branch.
        let iso = o.submit(&proj, "fake", "isolado").unwrap();
        assert_eq!(wait_final(&o, iso).await, TaskState::Completed);
        let wt = o.task(iso).unwrap().workdir.unwrap();
        assert!(wt.exists());
        std::fs::write(wt.join("nao-aplicado.txt"), "x").unwrap();
        // Direto: a pasta do projeto fica como está.
        let direct = o
            .submit_with(
                &proj,
                "fake",
                "direto",
                SubmitOptions {
                    model: None,
                    mode: Some(WorkMode::Direct),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(wait_final(&o, direct).await, TaskState::Completed);
        std::fs::write(proj.join("local.txt"), "meu").unwrap();

        o.delete(iso).await.unwrap();
        assert!(o.task(iso).is_none());
        assert!(!wt.exists(), "o worktree sai");
        let branches = git(&proj, &["branch", "--list", &branch_name(iso)])
            .await
            .unwrap();
        assert!(branches.trim().is_empty(), "a branch sai: {branches}");
        o.delete(direct).await.unwrap();
        assert!(
            proj.join("local.txt").exists() && proj.join("a.txt").exists(),
            "modo direto não toca na pasta"
        );
        assert!(matches!(
            o.delete(direct).await,
            Err(OrchestratorError::UnknownTask(_))
        ));
        let mut removed = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let OrchestratorEvent::Removed { task } = ev {
                removed.push(task);
            }
        }
        assert_eq!(removed, vec![iso, direct]);
        let db = o.db().unwrap();
        assert!(db.list_tasks().unwrap().is_empty());
        assert!(db.list_events(iso as i64).unwrap().is_empty());
        assert_eq!(
            db.usage_rows(crate::db::TimeRange::all()).unwrap().len(),
            2,
            "o consumo continua nas métricas"
        );
        drop(o);

        // Recarregada do disco: nada volta e o id não é reaproveitado.
        let o = mk(sleep_args());
        assert!(o.tasks().is_empty());
        // Turno rodando: é cancelado antes da exclusão.
        let busy = o
            .submit_with(
                &proj,
                "fake",
                "longo",
                SubmitOptions {
                    model: None,
                    mode: Some(WorkMode::Direct),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(busy > direct);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(o.task(busy).unwrap().state.is_active());
        o.delete(busy).await.unwrap();
        assert!(o.task(busy).is_none());
        assert!(o.db().unwrap().get_task(busy as i64).unwrap().is_none());
    }

    /// "Excluir encerradas" só leva as aplicadas/descartadas do projeto.
    #[tokio::test]
    async fn delete_closed_only_takes_closed_of_the_project() {
        if which::which("git").is_err() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let proj = root.path().join("proj");
        std::fs::create_dir(&proj).unwrap();
        git_repo(&proj).await;
        let o = Orchestrator::new(vec![Arc::new(Fake(echo_args("ok")))]);
        let a = o.submit(&proj, "fake", "a").unwrap();
        let b = o.submit(&proj, "fake", "b").unwrap();
        let other = o.submit(root.path(), "fake", "c").unwrap();
        for id in [a, b, other] {
            wait_final(&o, id).await;
        }
        o.discard(a).await.unwrap();
        let gone = o.delete_closed(&proj).await.unwrap();
        assert_eq!(gone, vec![a]);
        assert!(o.task(a).is_none() && o.task(b).is_some() && o.task(other).is_some());
        assert!(o.delete_closed(&proj).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn prompt_goes_through_stdin() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::new(vec![Arc::new(Fake(stdin_echo_args()))]);
        let mut rx = o.subscribe();
        let prompt = "aspas \"x\" 100% %PATH% & | > fim";
        let id = o.submit(dir.path(), "fake", prompt).unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let mut got = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let OrchestratorEvent::Agent {
                event: AgentEvent::Text(t),
                ..
            } = ev
            {
                got.push(t);
            }
        }
        assert!(got.iter().any(|t| t == prompt), "{got:?}");
        assert!(
            o.inner.cancels.lock().unwrap().is_empty(),
            "mapa de cancelamento não foi limpo"
        );
    }

    /// Resposta vinda de um cartão: o agente recebe o mesmo texto de um `reply`
    /// comum, mas o histórico guarda `AskAnswered` com as escolhas — e nenhum
    /// `User`. É o que tira o balão de fala da conversa sem perder a resposta:
    /// o cartão se remonta a partir daqui depois de recarregar.
    #[tokio::test]
    async fn resposta_de_cartao_nao_vira_fala_do_usuario() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(Fake(script_args(&["SESSION:abc", "ok"])))],
            Some(Db::open(&dir.path().join("h.db")).unwrap()),
        );
        let id = o.submit(dir.path(), "fake", "primeiro").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);

        o.reply_answering(
            id,
            "Escopo: Publicar",
            vec![vec!["Publicar".into()]],
            vec![String::new()],
        )
        .unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);

        let hist = o.history(id);
        // Só o pedido inicial é fala do usuário; a resposta do cartão não.
        let falas: Vec<&str> = hist
            .iter()
            .filter_map(|e| match e {
                AgentEvent::User(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(falas, ["primeiro"], "{hist:#?}");
        let resposta = hist.iter().find_map(|e| match e {
            AgentEvent::AskAnswered {
                text,
                picked,
                extra,
            } => Some((text.clone(), picked.clone(), extra.clone())),
            _ => None,
        });
        assert_eq!(
            resposta,
            Some((
                "Escopo: Publicar".into(),
                vec![vec!["Publicar".to_string()]],
                vec![String::new()]
            ))
        );
    }

    #[tokio::test]
    async fn reply_resumes_session_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let mk = |db| {
            Orchestrator::with_db(
                vec![Arc::new(Fake(script_args(&[
                    "SESSION:abc",
                    "ola",
                    "USAGE",
                ])))],
                db,
            )
        };
        let dbp = dir.path().join("h.db");
        let o = mk(Some(Db::open(&dbp).unwrap()));
        assert!(matches!(
            o.reply(99, "x"),
            Err(OrchestratorError::UnknownTask(99))
        ));
        let id = o.submit(dir.path(), "fake", "primeiro").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert_eq!(o.task(id).unwrap().session_id.as_deref(), Some("abc"));

        o.reply(id, "segunda mensagem").unwrap();
        assert!(matches!(o.reply(id, "x"), Err(OrchestratorError::Busy)));
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        // A resposta veio sem consumo (como um comando de barra que a própria CLI
        // resolve): não conta como turno nem grava linha de uso.
        assert_eq!(o.task(id).unwrap().turns, 1);
        assert_eq!(
            o.db()
                .unwrap()
                .usage_rows(crate::db::TimeRange::all())
                .unwrap()
                .len(),
            1
        );
        // Com consumo, conta: o provedor falso ecoa "USAGE", que vira um evento de uso.
        o.reply(id, "USAGE").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert_eq!(o.task(id).unwrap().turns, 2);
        let rows = o
            .db()
            .unwrap()
            .usage_rows(crate::db::TimeRange::all())
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.turn.is_some()));
        assert_ne!(rows[0].turn, rows[1].turn);
        assert_eq!(
            crate::metrics::by_project(&rows, &crate::metrics::Pricing::default())[0].turns,
            2
        );

        let h = o.history(id);
        assert_eq!(h.first(), Some(&AgentEvent::User("primeiro".into())));
        assert!(h.contains(&AgentEvent::Session("abc".into())));
        assert!(h.contains(&AgentEvent::User("segunda mensagem".into())));
        // Segundo turno ecoa o prompt (stdin) no mesmo diretório.
        assert!(
            h.contains(&AgentEvent::Text("segunda mensagem".into())),
            "{h:?}"
        );
        let usage = o
            .db()
            .unwrap()
            .usage_by_project(crate::db::TimeRange::all())
            .unwrap();
        assert_eq!(usage.len(), 1);
        assert_eq!(usage[0].input_tokens, 20);
        drop(o);

        // Recarrega do disco: histórico, sessão e próximo id.
        let o2 = mk(Some(Db::open(&dbp).unwrap()));
        let t = o2.task(id).unwrap();
        assert_eq!(t.state, TaskState::Completed);
        assert_eq!(t.session_id.as_deref(), Some("abc"));
        let id2 = o2.submit(dir.path(), "fake", "outra").unwrap();
        assert!(id2 > id);
        wait_final(&o2, id2).await;
    }

    #[tokio::test]
    async fn fork_outside_claude_is_created_by_argus() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(Fake(script_args(&["SESSION:abc", "ola"])))],
            Some(Db::open(dir.path().join("f.db")).unwrap()),
        );
        assert!(matches!(
            o.fork(42),
            Err(OrchestratorError::UnknownTask(42))
        ));
        let id = o.submit(dir.path(), "fake", "primeiro").unwrap();
        wait_final(&o, id).await;
        let fork_id = o.fork(id).unwrap();
        let fork = o.task(fork_id).unwrap();
        assert_eq!(fork.fork_of, Some(id));
        // Sem fork na CLI: sessão nova e resumo do histórico no primeiro turno.
        assert_eq!(fork.session_id, None);
        assert!(fork.handoff);
        assert!(fork.prompt.contains(&format!("ramo de #{id}")));
        assert!(o
            .history(fork_id)
            .contains(&AgentEvent::User("primeiro".into())));
        let db = o.db().unwrap();
        assert!(db
            .get_setting(&crate::agents::todos::fork_key(fork_id))
            .unwrap()
            .is_none());
        assert!(db.get_task(fork_id as i64).unwrap().unwrap().handoff);
        let reloaded = Orchestrator::with_db(
            vec![Arc::new(Fake(echo_args("ola")))],
            Some(Db::open(dir.path().join("f.db")).unwrap()),
        );
        let t = reloaded.task(fork_id).unwrap();
        assert_eq!(t.fork_of, Some(id));
        assert!(t.handoff);
    }

    #[tokio::test]
    async fn acp_session_new_error_ends_the_turn_once() {
        let dir = tempfile::tempdir().unwrap();
        let init = r#"{"jsonrpc":"2.0","id":"argus-acp-1","result":{}}"#;
        let err = r#"{"jsonrpc":"2.0","id":"argus-acp-2","error":{"code":-32603,"message":"sessao recusada"}}"#;
        // Espera as duas linhas que o Argus escreve (`initialize` e
        // `session/new`) antes de responder. Com `sleep` puro, num runner
        // carregado o processo podia sair antes do `write_line` e o teste via
        // "broken pipe" no lugar do erro da sessão.
        let script = if cfg!(windows) {
            format!("@echo off\r\nset /p ini=\r\nset /p abertura=\r\necho {init}\r\necho {err}\r\nping -n 2 127.0.0.1 >NUL\r\n")
        } else {
            format!("#!/bin/sh\nread ini\nread abertura\necho '{init}'\necho '{err}'\nsleep 1\n")
        };
        let path = dir
            .path()
            .join(if cfg!(windows) { "acp.cmd" } else { "acp.sh" });
        std::fs::write(&path, script).unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(FakeAcp(path))],
            Some(Db::open(dir.path().join("f.db")).unwrap()),
        );
        let id = o.submit(dir.path(), "fake-acp", "oi").unwrap();
        let st = wait_final(&o, id).await;
        match st {
            TaskState::Failed(msg) => assert!(msg.contains("sessao recusada"), "{msg}"),
            other => panic!("esperado Failed, veio {other:?}"),
        }
        let erros = o
            .history(id)
            .iter()
            .filter(|e| matches!(e, AgentEvent::Result { ok: false, .. }))
            .count();
        assert_eq!(
            erros,
            1,
            "o erro da abertura não pode virar dois resultados: {:?}",
            o.history(id)
        );
    }

    /// Conversa ACP cujo processo morreu (app reiniciado, por exemplo). O turno
    /// seguinte abre outro `opencode acp`, que não conhece a sessão gravada: o
    /// `session/load` volta "session not found". Antes disso o prompt ia direto
    /// para a sessão morta e a conversa ficava inutilizável para sempre.
    #[tokio::test]
    async fn acp_sessao_perdida_abre_outra_em_vez_de_travar() {
        let dir = tempfile::tempdir().unwrap();
        let marca = dir.path().join("rodou-uma-vez");
        let init = r#"{"jsonrpc":"2.0","id":"argus-acp-1","result":{}}"#;
        // Primeira execução: sessão nova e turno normal.
        let s1 = r#"{"jsonrpc":"2.0","id":"argus-acp-2","result":{"sessionId":"ses_1"}}"#;
        let p1 = r#"{"jsonrpc":"2.0","id":"argus-acp-3","result":{"stopReason":"end_turn"}}"#;
        // Segunda: o load falha, a sessão nova vem no id seguinte.
        let perdida = r#"{"jsonrpc":"2.0","id":"argus-acp-2","error":{"code":-32602,"message":"Invalid params: session not found: ses_1"}}"#;
        let s2 = r#"{"jsonrpc":"2.0","id":"argus-acp-3","result":{"sessionId":"ses_2"}}"#;
        let p2 = r#"{"jsonrpc":"2.0","id":"argus-acp-4","result":{"stopReason":"end_turn"}}"#;
        let m = marca.to_string_lossy().into_owned();
        let script = if cfg!(windows) {
            format!(
                // O `ping` no fim segura o processo vivo: saindo na hora, a
                // escrita do prompt pelo Argus pegaria o pipe já fechado.
                "@echo off\r\nif exist \"{m}\" goto dois\r\necho pronto> \"{m}\"\r\necho {init}\r\necho {s1}\r\necho {p1}\r\ngoto fim\r\n:dois\r\necho {init}\r\necho {perdida}\r\necho {s2}\r\necho {p2}\r\n:fim\r\nping -n 6 127.0.0.1 >NUL\r\n"
            )
        } else {
            format!(
                "#!/bin/sh\nif [ -f \"{m}\" ]; then\n echo '{init}'\n echo '{perdida}'\n echo '{s2}'\n echo '{p2}'\nelse\n touch \"{m}\"\n echo '{init}'\n echo '{s1}'\n echo '{p1}'\nfi\nsleep 5\n"
            )
        };
        let path = dir
            .path()
            .join(if cfg!(windows) { "acp.cmd" } else { "acp.sh" });
        std::fs::write(&path, script).unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(FakeAcp(path))],
            Some(Db::open(dir.path().join("f.db")).unwrap()),
        );
        let id = o.submit(dir.path(), "fake-acp", "um").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert_eq!(o.task(id).unwrap().session_id.as_deref(), Some("ses_1"));

        // O processo morre, a sessão gravada continua: é o estado depois de
        // fechar e reabrir o Argus.
        o.discard_acp_host(id);
        o.reply(id, "dois").unwrap();
        assert_eq!(
            wait_final(&o, id).await,
            TaskState::Completed,
            "a sessão perdida nao pode derrubar o turno"
        );
        assert_eq!(
            o.task(id).unwrap().session_id.as_deref(),
            Some("ses_2"),
            "a conversa segue na sessão nova"
        );
        let h = o.history(id);
        assert!(
            !h.iter()
                .any(|e| matches!(e, AgentEvent::Result { ok: false, .. })),
            "retomar numa sessão nova não é falha: {h:?}"
        );
        o.discard_acp_host(id);
    }

    /// O mesmo caso do teste acima, mas com o `opencode acp` instalado: o
    /// segundo turno abre outro processo, que não conhece a sessão do primeiro.
    /// Foi assim que o bug apareceu na janela de dev. Gasta token de verdade:
    ///
    ///     cargo test -p argus-core --lib acp_real -- --ignored
    #[tokio::test]
    #[ignore = "fala com a CLI opencode de verdade"]
    async fn acp_real_sobrevive_a_perda_da_sessao() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(super::super::acp::AcpProvider::new())],
            Some(Db::open(dir.path().join("f.db")).unwrap()),
        );
        let id = o
            .submit(dir.path(), "opencode-acp", "Responda apenas: um")
            .unwrap();
        assert_eq!(
            wait_final_real(&o, id).await,
            TaskState::Completed,
            "turno 1 nao completou"
        );
        let primeira = o.task(id).unwrap().session_id;
        assert!(primeira.is_some(), "turno 1 nao abriu sessao");

        // Mata o processo mantendo o session_id: é o estado de quem fechou e
        // reabriu o Argus no meio de uma conversa.
        o.discard_acp_host(id);
        tokio::time::sleep(Duration::from_millis(1500)).await;

        o.reply(id, "Responda apenas: dois").unwrap();
        assert_eq!(
            wait_final_real(&o, id).await,
            TaskState::Completed,
            "a sessao perdida derrubou o turno: e o bug que travava a conversa"
        );
        let h = o.history(id);
        assert!(
            !h.iter()
                .any(|e| matches!(e, AgentEvent::Result { ok: false, .. })),
            "o turno de recuperacao nao pode virar erro na conversa: {h:?}"
        );
        o.discard_acp_host(id);
    }

    #[tokio::test]
    async fn acp_cancel_confirmado_nao_vira_erro_na_conversa() {
        let dir = tempfile::tempdir().unwrap();
        let init = r#"{"jsonrpc":"2.0","id":"argus-acp-1","result":{}}"#;
        let session = r#"{"jsonrpc":"2.0","id":"argus-acp-2","result":{"sessionId":"ses_1"}}"#;
        let stop = r#"{"jsonrpc":"2.0","id":"argus-acp-3","result":{"stopReason":"cancelled","usage":{}}}"#;
        let script = if cfg!(windows) {
            format!("@echo off\r\necho {init}\r\necho {session}\r\nping -n 3 127.0.0.1 >NUL\r\necho {stop}\r\n")
        } else {
            format!("#!/bin/sh\necho '{init}'\necho '{session}'\nsleep 2\necho '{stop}'\n")
        };
        let path = dir
            .path()
            .join(if cfg!(windows) { "acp.cmd" } else { "acp.sh" });
        std::fs::write(&path, script).unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(FakeAcp(path))],
            Some(Db::open(dir.path().join("f.db")).unwrap()),
        );
        let id = o.submit(dir.path(), "fake-acp", "oi").unwrap();
        // Cancela depois da sessão aberta, antes da resposta com stopReason.
        for _ in 0..200 {
            if o.history(id)
                .iter()
                .any(|e| matches!(e, AgentEvent::Session(_)))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        o.cancel(id).unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Cancelled);
        let h = o.history(id);
        assert!(
            !h.iter()
                .any(|e| matches!(e, AgentEvent::Result { ok: false, .. })),
            "cancelamento confirmado não é falha: {h:?}"
        );
    }

    /// ACP também pode fechar a sessão com `stopReason: cancelled` sem o
    /// usuário ter pedido para parar. Isso vira `Result { ok: false }` e não
    /// pode ser tratado como turno concluído só porque a sessão terminou.
    #[tokio::test]
    async fn acp_result_com_erro_nao_vira_concluido() {
        let dir = tempfile::tempdir().unwrap();
        let run = |stop: &str, db: &str| {
            let init = r#"{"jsonrpc":"2.0","id":"argus-acp-1","result":{}}"#;
            let session = r#"{"jsonrpc":"2.0","id":"argus-acp-2","result":{"sessionId":"ses_1"}}"#;
            let prompt = format!(
                r#"{{"jsonrpc":"2.0","id":"argus-acp-3","result":{{"stopReason":"{stop}","usage":{{}}}}}}"#
            );
            let script = if cfg!(windows) {
                format!("@echo off\r\nset /p ini=\r\necho {init}\r\nset /p abertura=\r\necho {session}\r\nset /p pedido=\r\necho {prompt}\r\nping -n 2 127.0.0.1 >NUL\r\n")
            } else {
                format!("#!/bin/sh\nread ini\necho '{init}'\nread abertura\necho '{session}'\nread pedido\necho '{prompt}'\nsleep 1\n")
            };
            let path = dir.path().join(format!(
                "acp-{db}.{}",
                if cfg!(windows) { "cmd" } else { "sh" }
            ));
            std::fs::write(&path, script).unwrap();
            let o = Orchestrator::with_db(
                vec![Arc::new(FakeAcp(path))],
                Some(Db::open(dir.path().join(db)).unwrap()),
            );
            let id = o.submit(dir.path(), "fake-acp", "oi").unwrap();
            (o, id)
        };

        let (o, id) = run("cancelled", "erro.db");
        match wait_final(&o, id).await {
            TaskState::Failed(msg) => assert!(msg.contains("agente informou falha"), "{msg}"),
            other => panic!("esperado Failed, veio {other:?}"),
        }
        assert!(o
            .history(id)
            .iter()
            .any(|e| matches!(e, AgentEvent::Result { ok: false, .. })));
        o.discard_acp_host(id);

        let (o, id) = run("end_turn", "ok.db");
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert!(!o
            .history(id)
            .iter()
            .any(|e| matches!(e, AgentEvent::Result { ok: false, .. })));
        o.discard_acp_host(id);
    }

    #[tokio::test]
    async fn reply_without_session_fails() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::new(vec![Arc::new(Fake(echo_args("ola")))]);
        let id = o.submit(dir.path(), "fake", "x").unwrap();
        wait_final(&o, id).await;
        assert!(matches!(
            o.reply(id, "y"),
            Err(OrchestratorError::NoSession)
        ));
    }

    /// Provedor que registra o comando de cada turno (modelo, aviso de ambiente,
    /// sessão, pasta e o texto recebido) e responde com uma sessão própria.
    struct Spy {
        id: &'static str,
        default_model: Option<&'static str>,
        seen: Arc<Mutex<Vec<Seen>>>,
    }
    #[derive(Debug, Clone)]
    struct Seen {
        provider: &'static str,
        prompt: String,
        cwd: PathBuf,
        session: Option<String>,
        opts: TurnOptions,
    }
    impl AgentProvider for Spy {
        fn id(&self) -> &str {
            self.id
        }
        fn display_name(&self) -> &str {
            if self.id == "um" {
                "Agente Um"
            } else {
                "Agente Dois"
            }
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn default_model(&self) -> Option<String> {
            self.default_model.map(str::to_string)
        }
        fn task_command(
            &self,
            p: &str,
            cwd: &Path,
            session: Option<&str>,
            o: &TurnOptions,
        ) -> CommandSpec {
            self.seen.lock().unwrap().push(Seen {
                provider: self.id,
                prompt: p.to_string(),
                cwd: cwd.to_path_buf(),
                session: session.map(str::to_string),
                opts: o.clone(),
            });
            let mut c = CommandSpec::new(if cfg!(windows) { "cmd" } else { "sh" }).cwd(cwd);
            c.args = script_args(&[
                &format!("SESSION:ses-{}", self.id),
                &format!("resposta do {}", self.id),
                "USAGE",
            ]);
            c
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            let l = l.trim();
            if let Some(s) = l.strip_prefix("SESSION:") {
                return vec![AgentEvent::Session(s.to_string())];
            }
            if l == "USAGE" {
                // Sem modelo, como o opencode: o orquestrador preenche com o da tarefa.
                return vec![AgentEvent::Usage(crate::agents::provider::TokenUsage {
                    input_tokens: 10,
                    ..Default::default()
                })];
            }
            if l.is_empty() {
                vec![]
            } else {
                vec![AgentEvent::Text(l.to_string())]
            }
        }
    }

    fn spies() -> (Vec<Arc<dyn AgentProvider>>, Arc<Mutex<Vec<Seen>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let a: Arc<dyn AgentProvider> = Arc::new(Spy {
            id: "um",
            default_model: None,
            seen: seen.clone(),
        });
        let b: Arc<dyn AgentProvider> = Arc::new(Spy {
            id: "dois",
            default_model: Some("x/padrao"),
            seen: seen.clone(),
        });
        (vec![a, b], seen)
    }

    async fn git_repo(dir: &Path) {
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        for a in [
            vec!["init", "-q"],
            vec!["-c", "user.email=t@t", "-c", "user.name=t", "add", "."],
            vec![
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        ] {
            git(dir, &a).await.unwrap();
        }
    }

    /// Rejeitar por arquivo e por trecho, nos dois modos (isolado usa `add -N`).
    #[tokio::test]
    async fn revert_file_and_hunk() {
        for isolated in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let dir = d.path();
            git_repo(dir).await;
            let base: String = (1..=30).map(|i| format!("l{i}\n")).collect();
            std::fs::write(dir.join("b.txt"), &base).unwrap();
            git(
                dir,
                &["-c", "user.email=t@t", "-c", "user.name=t", "add", "."],
            )
            .await
            .unwrap();
            git(
                dir,
                &[
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "user.name=t",
                    "commit",
                    "-q",
                    "-m",
                    "b",
                ],
            )
            .await
            .unwrap();
            // Dois trechos longe um do outro em b.txt, a.txt alterado e um arquivo novo.
            let changed = base
                .replace("l2\n", "l2 mudou\n")
                .replace("l28\n", "l28 mudou\n");
            std::fs::write(dir.join("b.txt"), &changed).unwrap();
            std::fs::write(dir.join("a.txt"), "outro\n").unwrap();
            std::fs::write(dir.join("novo.txt"), "n\n").unwrap();
            if isolated {
                git(dir, &["add", "-A", "-N"]).await.unwrap();
            }
            let diff = git(dir, &["diff", "HEAD", "--", "b.txt"]).await.unwrap();
            let hunks: Vec<&str> = diff.lines().filter(|l| l.starts_with("@@")).collect();
            assert_eq!(hunks.len(), 2, "{diff}");
            // Só o segundo trecho volta; o primeiro continua.
            revert_hunk_in(dir, "b.txt", hunks[1], isolated)
                .await
                .unwrap();
            let now = std::fs::read_to_string(dir.join("b.txt")).unwrap();
            assert!(
                now.contains("l2 mudou") && !now.contains("l28 mudou"),
                "{now}"
            );
            assert!(matches!(
                revert_hunk_in(dir, "b.txt", "@@ -90,1 +90,1 @@", isolated).await,
                Err(OrchestratorError::Git(_))
            ));
            revert_file_in(dir, "a.txt", isolated).await.unwrap();
            assert_eq!(
                std::fs::read_to_string(dir.join("a.txt"))
                    .unwrap()
                    .replace('\r', ""),
                "a\n"
            );
            revert_file_in(dir, "novo.txt", isolated).await.unwrap();
            assert!(!dir.join("novo.txt").exists());
            // `diff` compara o conteúdo (o `status` pode acusar só a data do arquivo).
            let st = git(dir, &["diff", "HEAD", "--name-only"]).await.unwrap();
            assert_eq!(st.trim(), "b.txt", "isolado={isolated}");
            assert!(git(dir, &["ls-files", "--others", "--exclude-standard"])
                .await
                .unwrap()
                .trim()
                .is_empty());
            for bad in ["../x", "/etc/passwd", "C:/x", "-x", "a//b", ""] {
                assert!(revert_file_in(dir, bad, isolated).await.is_err(), "{bad}");
            }
        }
    }

    #[test]
    fn hunk_patch_keeps_header_and_one_hunk() {
        let d = "diff --git a/f b/f\r\nindex 1..2 100644\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@ fn x\n-a\n+b\n c\n@@ -9,1 +9,1 @@\n-y\n+z\n";
        let p = hunk_patch(d, "@@ -9,1 +9,1 @@").unwrap();
        assert_eq!(
            p,
            "diff --git a/f b/f\r\nindex 1..2 100644\n--- a/f\n+++ b/f\n@@ -9,1 +9,1 @@\n-y\n+z\n"
        );
        let p = hunk_patch(d, "@@ -1,2 +1,2 @@ fn x").unwrap();
        assert!(p.ends_with("@@ -1,2 +1,2 @@ fn x\n-a\n+b\n c\n"));
        assert_eq!(hunk_patch(d, "@@ -5,1 +5,1 @@"), None);
    }

    fn plain_other(root: &tempfile::TempDir) -> PathBuf {
        root.path().join("outro-projeto")
    }

    /// O modelo é da tarefa: vai em todo turno, pode ser trocado entre turnos, fica
    /// no banco e marca as linhas de uso de quem não informa o modelo.
    #[tokio::test]
    async fn model_is_per_task_and_changes_between_turns() {
        let dir = tempfile::tempdir().unwrap();
        let dbp = dir.path().join("h.db");
        let (provs, seen) = spies();
        let o = Orchestrator::with_db(provs, Some(Db::open(&dbp).unwrap()));
        assert!(matches!(
            o.submit_with(
                dir.path(),
                "um",
                "x",
                SubmitOptions {
                    model: Some("--perigo".into()),
                    mode: None,
                    ..Default::default()
                }
            ),
            Err(OrchestratorError::InvalidModel(_))
        ));
        let id = o
            .submit_with(
                dir.path(),
                "um",
                "primeiro",
                SubmitOptions {
                    model: Some("rapido".into()),
                    mode: None,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert!(matches!(
            o.set_model(id, Some("a b")),
            Err(OrchestratorError::InvalidModel(_))
        ));
        o.set_model(id, Some("forte[1m]")).unwrap();
        o.reply(id, "segundo").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.set_model(id, None).unwrap();
        o.reply(id, "terceiro").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let models: Vec<Option<String>> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.opts.model.clone())
            .collect();
        assert_eq!(
            models,
            [
                Some("rapido".to_string()),
                Some("forte[1m]".to_string()),
                None
            ]
        );
        assert_eq!(
            seen.lock().unwrap()[1].session.as_deref(),
            Some("ses-um"),
            "o modelo novo acompanha a retomada da sessão"
        );
        let rows = o
            .db()
            .unwrap()
            .usage_rows(crate::db::TimeRange::all())
            .unwrap();
        let used: Vec<Option<&str>> = rows.iter().map(|r| r.usage.model.as_deref()).collect();
        assert_eq!(used, [Some("rapido"), Some("forte[1m]"), None]);
        // `submit` simples usa o modelo inicial do provedor.
        let id2 = o.submit(dir.path(), "dois", "outro").unwrap();
        assert_eq!(o.task(id2).unwrap().model.as_deref(), Some("x/padrao"));
        wait_final(&o, id2).await;
        o.set_model(id, Some("gravado")).unwrap();
        drop(o);
        let (provs, _) = spies();
        let o = Orchestrator::with_db(provs, Some(Db::open(&dbp).unwrap()));
        assert_eq!(o.task(id).unwrap().model.as_deref(), Some("gravado"));
        assert_eq!(o.task(id2).unwrap().model.as_deref(), Some("x/padrao"));
    }

    /// Modo de acesso por conversa: começa normal, vai no turno seguinte, fica no
    /// banco e não vaza para outras tarefas.
    #[tokio::test]
    async fn access_mode_is_per_task_and_persisted() {
        use crate::permissions::AccessMode;
        let dir = tempfile::tempdir().unwrap();
        let dbp = dir.path().join("h.db");
        let (provs, seen) = spies();
        let o = Orchestrator::with_db(provs, Some(Db::open(&dbp).unwrap()));
        let id = o.submit(dir.path(), "um", "primeiro").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        o.set_access(id, AccessMode::Bypass).unwrap();
        o.reply(id, "segundo").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let id2 = o.submit(dir.path(), "um", "outra").unwrap();
        assert_eq!(wait_final(&o, id2).await, TaskState::Completed);
        let acc: Vec<AccessMode> = seen.lock().unwrap().iter().map(|s| s.opts.access).collect();
        assert_eq!(
            acc,
            [AccessMode::Normal, AccessMode::Bypass, AccessMode::Normal]
        );
        drop(o);
        let (provs, _) = spies();
        let o = Orchestrator::with_db(provs, Some(Db::open(&dbp).unwrap()));
        assert_eq!(o.task(id).unwrap().access, AccessMode::Bypass);
        assert_eq!(o.task(id2).unwrap().access, AccessMode::Normal);
    }

    /// Troca de provedor: mesma tarefa e mesma pasta, sessão antiga guardada, sessão
    /// nova no provedor novo recebendo o resumo, divisória no histórico, uso por provedor.
    #[tokio::test]
    async fn provider_switch_hands_over_the_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let dbp = dir.path().join("h.db");
        let (provs, seen) = spies();
        let o = Orchestrator::with_db(provs, Some(Db::open(&dbp).unwrap()));
        let id = o
            .submit_with(
                dir.path(),
                "um",
                "crie o módulo",
                SubmitOptions {
                    model: Some("m-um".into()),
                    mode: None,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let workdir = o.task(id).unwrap().workdir.unwrap();
        assert!(matches!(
            o.set_provider(id, "nenhum"),
            Err(OrchestratorError::UnknownProvider(_))
        ));

        o.set_provider(id, "dois").unwrap();
        let t = o.task(id).unwrap();
        assert_eq!(
            (t.provider.as_str(), t.session_id.clone(), t.handoff),
            ("dois", None, true)
        );
        assert_eq!(
            t.model.as_deref(),
            Some("x/padrao"),
            "modelo inicial do provedor novo"
        );
        assert_eq!(
            t.others["um"],
            ProviderState {
                session: Some("ses-um".into()),
                model: Some("m-um".into())
            }
        );
        assert_eq!(t.workdir.as_deref(), Some(workdir.as_path()));

        // Sem sessão no provedor novo, a resposta abre uma (não é mais "sem sessão").
        o.reply(id, "continue daqui").unwrap();
        assert!(
            matches!(o.set_provider(id, "um"), Err(OrchestratorError::Busy)),
            "troca só com o turno parado"
        );
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let turn = seen.lock().unwrap().last().unwrap().clone();
        assert_eq!(
            (turn.provider, turn.session.clone(), turn.cwd.as_path()),
            ("dois", None, workdir.as_path())
        );
        assert!(
            turn.prompt.contains("Usuário: crie o módulo"),
            "{}",
            turn.prompt
        );
        assert!(turn.prompt.contains("Agente: resposta do um"));
        assert!(turn.prompt.contains("outro agente (Agente Um)"));
        assert!(
            turn.prompt
                .ends_with("[Fim do contexto. Pedido atual do usuário:]\n\ncontinue daqui"),
            "{}",
            turn.prompt
        );
        let t = o.task(id).unwrap();
        assert_eq!(
            (t.session_id.as_deref(), t.handoff),
            (Some("ses-dois"), false)
        );

        // O usuário não vê o bloco de contexto: o histórico tem a mensagem dele e a divisória.
        let h = o.history(id);
        assert!(h.contains(&AgentEvent::ProviderSwitch {
            from: "um".into(),
            to: "dois".into()
        }));
        assert!(h.contains(&AgentEvent::User("continue daqui".into())));
        assert!(!h
            .iter()
            .any(|e| matches!(e, AgentEvent::User(u) if u.contains("Contexto montado"))));
        // Turno seguinte no mesmo provedor: sessão retomada, sem resumo.
        o.reply(id, "mais uma").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let turn = seen.lock().unwrap().last().unwrap().clone();
        assert_eq!(turn.session.as_deref(), Some("ses-dois"));
        // O mural pode colar um aviso na frente do pedido; o que este turno não
        // pode receber é o resumo de troca de provedor.
        assert!(turn.prompt.ends_with("mais uma"), "{}", turn.prompt);
        assert!(
            !turn
                .prompt
                .contains("[Fim do contexto. Pedido atual do usuário:]"),
            "{}",
            turn.prompt
        );

        // Uso somado na mesma tarefa, separado por provedor e modelo.
        let rows = o
            .db()
            .unwrap()
            .usage_rows(crate::db::TimeRange::all())
            .unwrap();
        let by: Vec<(i64, &str, Option<&str>)> = rows
            .iter()
            .map(|r| (r.task_id, r.provider.as_str(), r.usage.model.as_deref()))
            .collect();
        let idi = id as i64;
        assert_eq!(
            by,
            [
                (idi, "um", Some("m-um")),
                (idi, "dois", Some("x/padrao")),
                (idi, "dois", Some("x/padrao"))
            ]
        );
        drop(o);

        // Depois de reabrir, volta ao primeiro provedor: retoma a sessão guardada dele
        // e só recebe o que perdeu.
        let (provs, seen) = spies();
        let o = Orchestrator::with_db(provs, Some(Db::open(&dbp).unwrap()));
        assert_eq!(
            o.task(id).unwrap().others["um"].session.as_deref(),
            Some("ses-um")
        );
        o.set_provider(id, "um").unwrap();
        let t = o.task(id).unwrap();
        assert_eq!(
            (t.session_id.as_deref(), t.model.as_deref(), t.handoff),
            (Some("ses-um"), Some("m-um"), true)
        );
        assert_eq!(t.others["dois"].session.as_deref(), Some("ses-dois"));
        o.reply(id, "voltei").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let turn = seen.lock().unwrap().last().unwrap().clone();
        assert_eq!(
            (turn.provider, turn.session.as_deref()),
            ("um", Some("ses-um"))
        );
        assert!(
            turn.prompt.contains("Enquanto você esteve fora")
                && turn.prompt.contains("Usuário: continue daqui")
        );
        assert!(
            !turn.prompt.contains("crie o módulo"),
            "o que ele já viu não volta: {}",
            turn.prompt
        );
        assert!(!o.task(id).unwrap().handoff);
        // Tarefa encerrada não troca de provedor.
        let o2 = Orchestrator::new(spies().0);
        assert!(matches!(
            o2.set_provider(99, "um"),
            Err(OrchestratorError::UnknownTask(99))
        ));
    }

    /// A memória entra entre o aviso de isolamento e o de perguntas, sem aspas nem
    /// quebras, e o texto é o mesmo a cada turno.
    #[test]
    fn compact_by_size() {
        // Sem contexto conhecido não compacta; no limite, sim; 0 desliga.
        assert_eq!(
            compact_reason(None, AUTOCOMPACT_DEFAULT, Some(99_999)),
            None
        );
        assert_eq!(
            compact_reason(Some(99_999), AUTOCOMPACT_DEFAULT, Some(10)),
            None
        );
        assert_eq!(
            compact_reason(Some(100_000), AUTOCOMPACT_DEFAULT, None),
            Some(CompactReason::Size)
        );
        assert_eq!(compact_reason(Some(1_000_000), 0, Some(99_999)), None);
        assert_eq!(AUTOCOMPACT_DEFAULT, 100_000);
        // O motivo vai para a tela no `Compacting`: nomes fixos.
        assert_eq!(CompactReason::Size.id(), "size");
        assert_eq!(CompactReason::Idle.id(), "idle");
    }

    #[test]
    fn compact_after_cache_expired() {
        let l = AUTOCOMPACT_DEFAULT;
        // Parada além da vida do cache com contexto grande: compacta.
        assert_eq!(
            compact_reason(Some(80_000), l, Some(CACHE_TTL_SECS + 1)),
            Some(CompactReason::Idle)
        );
        // Cache ainda vivo, contexto pequeno, ou pausa desconhecida: não.
        assert_eq!(compact_reason(Some(80_000), l, Some(CACHE_TTL_SECS)), None);
        assert_eq!(
            compact_reason(Some(59_999), l, Some(CACHE_TTL_SECS * 5)),
            None
        );
        assert_eq!(compact_reason(Some(80_000), l, None), None);
    }

    /// A regra que protege o trabalho em segundo plano da compactação. É o
    /// gatilho `Idle` que importa: o caso real é deixar um job longo rodando e
    /// voltar no dia seguinte, quando a pausa passou da vida do cache.
    #[test]
    fn compact_adia_com_trabalho_em_segundo_plano() {
        use CompactReason::{Idle, Size};
        // Sem trabalho de pé, compacta pelos dois motivos.
        assert_eq!(
            decide_compactar(Some(Idle), "claude", 0, 0),
            Compactar::Agora(Idle)
        );
        assert_eq!(
            decide_compactar(Some(Size), "claude", 0, 0),
            Compactar::Agora(Size)
        );
        // Uma tarefa viva já adia, e o motivo sobrevive para o log.
        assert_eq!(
            decide_compactar(Some(Idle), "claude", 1, 0),
            Compactar::Adiar {
                motivo: Idle,
                tarefas: 1,
                em_voo: 0
            }
        );
        assert_eq!(
            decide_compactar(Some(Size), "claude", 4, 0),
            Compactar::Adiar {
                motivo: Size,
                tarefas: 4,
                em_voo: 0
            }
        );
        // Uma chamada do turno principal sem resultado adia sozinha: é o caso
        // dos logs de 01/12/2026, que o contador de segundo plano não via.
        assert_eq!(
            decide_compactar(Some(Idle), "claude", 0, 1),
            Compactar::Adiar {
                motivo: Idle,
                tarefas: 0,
                em_voo: 1
            }
        );
        assert_eq!(
            decide_compactar(Some(Size), "claude", 2, 3),
            Compactar::Adiar {
                motivo: Size,
                tarefas: 2,
                em_voo: 3
            }
        );
        let shell_em_segundo_plano = BackgroundWork {
            listed: 2,
            detached: Default::default(),
        };
        assert_eq!(
            decide_compactar_com_trabalho(Some(Size), "claude", &shell_em_segundo_plano, 0),
            Compactar::Agora(Size),
            "shell listado não adia; a compactação não encerra o servidor"
        );
        // Sem motivo não há o que adiar: trabalho vivo sozinho não decide nada.
        assert_eq!(decide_compactar(None, "claude", 3, 2), Compactar::Nao);
        // Fora do claude não existe `/compact` no `-p`: nem compacta nem adia,
        // senão o log anunciaria um adiamento que nunca ia acontecer.
        assert_eq!(
            decide_compactar(Some(Idle), "opencode", 0, 0),
            Compactar::Nao
        );
        assert_eq!(
            decide_compactar(Some(Idle), "opencode", 2, 5),
            Compactar::Nao
        );
    }

    /// O evento sem `utilization` (turno normal, abaixo de 90%) não pode apagar
    /// o último percentual do ciclo — era o que esvaziava a bolinha.
    #[test]
    fn evento_sem_percentual_nao_apaga_o_do_ciclo() {
        let bom = r#"{"window":"five_hour","utilization":0.94,"resets_at":1796140200,"status":"allowed_warning"}"#;
        // Mesmo ciclo, evento sem número: o 0.94 fica.
        assert_eq!(
            manter_utilization(None, Some(1796140200), Some(bom)),
            Some(0.94)
        );
        // Número novo sempre manda, inclusive para baixo.
        assert_eq!(
            manter_utilization(Some(0.97), Some(1796140200), Some(bom)),
            Some(0.97)
        );
        // Ciclo virou: começa do zero, sem herdar o consumo do anterior.
        assert_eq!(manter_utilization(None, Some(1796158200), Some(bom)), None);
        // Formato antigo, com o invólucro do evento, também é lido.
        let velho = r#"{"RateLimit":{"window":"five_hour","utilization":0.5,"resets_at":1796140200,"status":"allowed"}}"#;
        assert_eq!(
            manter_utilization(None, Some(1796140200), Some(velho)),
            Some(0.5)
        );
        // Sem nada guardado, ou com lixo, não inventa número.
        assert_eq!(manter_utilization(None, Some(1796140200), None), None);
        assert_eq!(
            manter_utilization(None, Some(1796140200), Some("nao e json")),
            None
        );
    }

    /// O que o popover de limites recebe: só janela informada e ciclo vivo, no
    /// formato de conteúdo (sem o invólucro do evento).
    #[test]
    fn live_rate_limits_drops_what_cannot_be_shown() {
        assert_eq!(
            rate_limit_key("claude", "five_hour"),
            "ratelimit.claude.five_hour"
        );
        let row = |k: &str, v: serde_json::Value| (k.to_string(), v.to_string());
        let rows = vec![
            // Formato atual.
            row(
                "ratelimit.claude.five_hour",
                serde_json::json!({ "window": "five_hour", "utilization": 0.4, "resets_at": 2_000, "status": "allowed" }),
            ),
            // Formato antigo: o evento inteiro.
            row(
                "ratelimit.opencode.seven_day",
                serde_json::json!({ "RateLimit": { "window": "seven_day", "utilization": 0.1, "resets_at": null, "status": "allowed" } }),
            ),
            // Ciclo já virado: o número é de um período vencido.
            row(
                "ratelimit.claude.seven_day",
                serde_json::json!({ "window": "seven_day", "utilization": 0.9, "resets_at": 500, "status": "allowed" }),
            ),
            // Sem janela e ilegível: não dá para mostrar.
            row(
                "ratelimit.claude.vazio",
                serde_json::json!({ "utilization": 0.5 }),
            ),
            ("ratelimit.claude.lixo".into(), "{nao e json".into()),
        ];
        let out = live_rate_limits(rows, 1_000);
        let janelas: Vec<&str> = out.iter().filter_map(|v| v["window"].as_str()).collect();
        assert_eq!(janelas, ["five_hour", "seven_day"]);
        // Desembrulhado: a interface lê `window` direto, não `RateLimit.window`.
        assert!(out.iter().all(|v| v.get("RateLimit").is_none()));
        assert_eq!(out[1]["utilization"], 0.1);
    }

    /// Quem some da lista estimada: só provedor com janela viva de verdade. A
    /// janela de ciclo vencido do claude não conta, mas a de 5h dele conta — e
    /// o provedor sai da chave, não de um nome fixo.
    #[test]
    fn providers_com_cota_da_conta() {
        let row = |k: &str, v: serde_json::Value| (k.to_string(), v.to_string());
        let rows = vec![
            row(
                "ratelimit.claude.five_hour",
                serde_json::json!({ "window": "five_hour", "utilization": 0.4, "resets_at": 2_000, "status": "allowed" }),
            ),
            row(
                "ratelimit.claude.seven_day",
                serde_json::json!({ "window": "seven_day", "utilization": 0.9, "resets_at": 500, "status": "allowed" }),
            ),
            row(
                "ratelimit.opencode.seven_day",
                serde_json::json!({ "window": "seven_day", "utilization": 0.1, "resets_at": null, "status": "allowed" }),
            ),
            // Sem janela legível: não prova que o provedor informa cota.
            row(
                "ratelimit.gemini.vazio",
                serde_json::json!({ "utilization": 0.5 }),
            ),
            // Janela viva, mas sem fração: a interface não mostraria essa linha,
            // então a estimativa do codex precisa continuar aparecendo.
            row(
                "ratelimit.codex.five_hour",
                serde_json::json!({ "window": "five_hour", "utilization": null, "resets_at": 2_000, "status": "allowed" }),
            ),
        ];
        let p = providers_with_live_limits(rows, 1_000);
        assert!(p.contains("claude"));
        assert!(p.contains("opencode"));
        assert!(!p.contains("gemini"));
        assert!(
            !p.contains("codex"),
            "janela sem utilization nao substitui a estimativa"
        );
    }

    /// A pausa é medida pelo último evento gravado, e um `Compacted` troca o
    /// contexto guardado pelo tamanho do resumo.
    #[tokio::test]
    async fn idle_and_compacted_update_context() {
        let dir = tempfile::tempdir().unwrap();
        let o = Orchestrator::with_db(
            vec![Arc::new(Fake(echo_args("ola")))],
            Some(Db::open(&dir.path().join("a.db")).unwrap()),
        );
        let id = o.submit(dir.path(), "fake", "oi").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert!(o.idle_secs(id).is_some_and(|s| (0..5).contains(&s)));
        assert_eq!(o.idle_secs(9999), None);
        let t = o.task(id).unwrap();
        o.record(
            id,
            &t,
            0,
            AgentEvent::Context(crate::agents::context::ContextUsage {
                cache_read: 400_000,
                ..Default::default()
            }),
        );
        assert_eq!(o.needs_compact(id, None), Some(CompactReason::Size));
        o.record(
            id,
            &t,
            0,
            AgentEvent::Compacted {
                pre_tokens: 400_000,
                post_tokens: 9_000,
                trigger: "manual".into(),
            },
        );
        assert_eq!(o.task(id).unwrap().context.map(|c| c.total()), Some(9_000));
        assert_eq!(o.needs_compact(id, Some(CACHE_TTL_SECS * 2)), None);
    }

    #[test]
    fn note_includes_memory() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let proj = root.join("proj");
        crate::memory::ensure(root).unwrap();
        let mem = crate::memory::note(root, &proj).unwrap();
        let iso = compose_note(WorkMode::Isolated, &proj, Some(&mem), false);
        assert!(
            iso.starts_with(&isolation_note(&proj))
                && iso.ends_with(DESIGN_NOTE)
                && iso.contains(&mem),
            "{iso}"
        );
        let direct = compose_note(WorkMode::Direct, &proj, Some(&mem), false);
        assert_eq!(
            direct,
            format!("{mem} {ASK_NOTE} {SUDO_NOTE} {SHELL_NOTE} {AUTO_NOTE} {DESIGN_NOTE}")
        );
        assert!(direct.contains("Preferencias.md") && direct.contains("Memoria.md"));
        assert!(!iso.contains('\n') && !iso.contains('"'));
        assert_eq!(
            compose_note(WorkMode::Isolated, &proj, Some(&mem), false),
            iso,
            "estável entre turnos"
        );
        assert_eq!(
            compose_note(WorkMode::Direct, &proj, None, false),
            format!("{ASK_NOTE} {SUDO_NOTE} {SHELL_NOTE} {AUTO_NOTE} {DESIGN_NOTE}")
        );
        // "Resumir a resposta" entra no fim e nao mexe no resto: o aviso e texto
        // fixo entre turnos, e alteracao no meio regravaria o cache.
        let curto = compose_note(WorkMode::Direct, &proj, None, true);
        assert_eq!(
            curto,
            format!("{ASK_NOTE} {SUDO_NOTE} {SHELL_NOTE} {AUTO_NOTE} {DESIGN_NOTE} {BRIEF_NOTE}")
        );
        assert!(!curto.contains('\n') && !curto.contains('"'));
        // Orientação de economia de contexto (texto fixo: o aviso é o mesmo a cada turno).
        assert!(SHELL_NOTE.contains("git status -s") && SHELL_NOTE.contains("offset e limit"));
    }

    /// O modo de trabalho é da tarefa: no mesmo orquestrador, uma roda no worktree
    /// (e é avisada disso) e outra direto na pasta (sem aplicar nem descartar).
    #[tokio::test]
    async fn work_mode_is_per_task() {
        if which::which("git").is_err() {
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let proj = root.path().join("proj");
        std::fs::create_dir(&proj).unwrap();
        git_repo(&proj).await;
        std::fs::create_dir(proj.join("comite")).unwrap();
        std::fs::write(proj.join("comite").join("ata.md"), "fora do git\n").unwrap();
        let dbp = root.path().join("h.db");
        let (provs, seen) = spies();
        let o = Orchestrator::with_db(provs, Some(Db::open(&dbp).unwrap()));

        let iso = o
            .submit_with(
                &proj,
                "um",
                "isolada",
                SubmitOptions {
                    model: None,
                    mode: Some(WorkMode::Isolated),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(wait_final(&o, iso).await, TaskState::Completed);
        let direct = o
            .submit_with(
                &proj,
                "um",
                "direta",
                SubmitOptions {
                    model: None,
                    mode: Some(WorkMode::Direct),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(wait_final(&o, direct).await, TaskState::Completed);

        let t = o.task(iso).unwrap();
        assert_eq!(
            (t.mode, t.workdir.clone()),
            (WorkMode::Isolated, Some(worktree_path(&proj, iso)))
        );
        assert!(
            !worktree_path(&proj, iso).join("comite").exists(),
            "o worktree só tem o que está versionado"
        );
        let t = o.task(direct).unwrap();
        assert_eq!(
            (t.mode, t.workdir.as_deref()),
            (WorkMode::Direct, Some(proj.as_path()))
        );
        assert!(
            !worktree_path(&proj, direct).exists(),
            "modo direto não cria worktree"
        );

        // O agente isolado é avisado de onde está; o direto, não. Os dois recebem
        // o aviso de perguntas com opções (bloco argus-ask).
        let seen = seen.lock().unwrap().clone();
        let note = seen[0].opts.system_note.clone().unwrap();
        assert!(
            note.contains("git worktree")
                && note.contains("proj")
                && note.contains(&proj.display().to_string()),
            "{note}"
        );
        assert!(note.contains("argus-ask"));
        // Vai como argumento (no Windows, pelo cmd): sem quebra de linha nem aspas.
        assert!(!note.contains('\n') && !note.contains('"'));
        let direct_note = seen[1].opts.system_note.clone().unwrap();
        assert!(!direct_note.contains("git worktree") && direct_note.contains("argus-ask"));
        assert!(!direct_note.contains('\n') && !direct_note.contains('"'));
        assert_eq!(seen[1].cwd, proj);

        // Direto: o diff é o da pasta em relação ao último commit, com os arquivos novos,
        // e não há o que aplicar nem descartar.
        std::fs::write(proj.join("a.txt"), "a\nmudou\n").unwrap();
        let d = o.diff(direct).await.unwrap();
        assert!(d.contains("a.txt") && d.contains("+mudou"), "{d}");
        assert!(
            d.contains("comite/ata.md") && d.contains("+fora do git"),
            "{d}"
        );
        assert_eq!(
            git(&proj, &["diff", "--cached", "--name-only"])
                .await
                .unwrap()
                .trim(),
            "",
            "o índice do usuário não é tocado"
        );
        assert!(matches!(
            o.apply(direct).await,
            Err(OrchestratorError::NoWorktree)
        ));
        assert!(matches!(
            o.discard(direct).await,
            Err(OrchestratorError::NoWorktree)
        ));
        assert_eq!(o.task(direct).unwrap().state, TaskState::Completed);
        // Resposta no modo direto continua na pasta do projeto.
        o.reply(direct, "de novo").unwrap();
        assert_eq!(wait_final(&o, direct).await, TaskState::Completed);

        // Níveis de git: o padrão segue o modo; a preferência do projeto vale sobre a geral.
        use crate::permissions::GitLevels;
        assert_eq!(
            o.git_levels(&proj, WorkMode::Isolated),
            GitLevels {
                local: true,
                remote: false,
                build: true
            }
        );
        assert_eq!(
            o.git_levels(&proj, WorkMode::Direct),
            GitLevels {
                local: false,
                remote: false,
                build: true
            }
        );
        {
            use crate::permissions::PermissionMode as P;
            assert_eq!(o.permission_mode(&proj), P::Auto);
            o.set_permission_mode_setting(None, Some(P::Restricted))
                .unwrap();
            assert_eq!(o.permission_mode(&proj), P::Restricted);
            o.set_permission_mode_setting(Some(&proj), Some(P::Auto))
                .unwrap();
            assert_eq!(o.permission_mode(&proj), P::Auto);
            assert_eq!(o.permission_mode(&plain_other(&root)), P::Restricted);
            o.set_permission_mode_setting(None, None).unwrap();
            o.set_permission_mode_setting(Some(&proj), None).unwrap();
        }
        o.set_git_setting(None, "remote", Some(true)).unwrap();
        o.set_git_setting(Some(&proj), "local", Some(false))
            .unwrap();
        assert_eq!(
            o.git_levels(&proj, WorkMode::Isolated),
            GitLevels {
                local: false,
                remote: true,
                build: true
            }
        );
        o.set_git_setting(Some(&proj), "remote", Some(false))
            .unwrap();
        assert_eq!(
            o.git_levels(&proj, WorkMode::Direct),
            GitLevels {
                local: false,
                remote: false,
                build: true
            }
        );
        assert_eq!(
            o.git_levels(&plain_other(&root), WorkMode::Direct),
            GitLevels {
                local: false,
                remote: true,
                build: true
            }
        );
        for level in ["local", "remote"] {
            o.set_git_setting(None, level, None).unwrap();
            o.set_git_setting(Some(&proj), level, None).unwrap();
        }
        assert_eq!(
            o.git_levels(&proj, WorkMode::Isolated),
            GitLevels {
                local: true,
                remote: false,
                build: true
            }
        );

        // Preferências: geral e por projeto; pasta sem git só aceita o modo direto.
        assert_eq!(o.default_mode(&proj), WorkMode::Isolated);
        o.set_work_mode_setting(None, Some(WorkMode::Direct))
            .unwrap();
        assert_eq!(o.default_mode(&proj), WorkMode::Direct);
        o.set_work_mode_setting(Some(&proj), Some(WorkMode::Isolated))
            .unwrap();
        assert_eq!(o.default_mode(&proj), WorkMode::Isolated);
        o.set_work_mode_setting(Some(&proj), None).unwrap();
        assert_eq!(o.default_mode(&proj), WorkMode::Direct);
        let id3 = o.submit(&proj, "um", "pelo padrão").unwrap();
        assert_eq!(o.task(id3).unwrap().mode, WorkMode::Direct);
        wait_final(&o, id3).await;
        let plain = root.path().join("sem-git");
        std::fs::create_dir(&plain).unwrap();
        let id4 = o
            .submit_with(
                &plain,
                "um",
                "x",
                SubmitOptions {
                    model: None,
                    mode: Some(WorkMode::Isolated),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(o.task(id4).unwrap().mode, WorkMode::Direct);
        wait_final(&o, id4).await;
        assert!(
            o.diff(id4).await.is_err(),
            "sem git não há commit para comparar"
        );

        o.discard(iso).await.unwrap();
        drop(o);
        // O modo fica gravado na tarefa.
        let o = Orchestrator::with_db(spies().0, Some(Db::open(&dbp).unwrap()));
        assert_eq!(o.task(iso).unwrap().mode, WorkMode::Isolated);
        assert_eq!(o.task(direct).unwrap().mode, WorkMode::Direct);
    }

    /// O processo filho recebe `PWD` igual ao diretório de trabalho (nunca o herdado).
    #[test]
    fn child_gets_pwd_of_its_workdir() {
        let dir = tempfile::tempdir().unwrap();
        let pwd = |cmd: &tokio::process::Command| {
            cmd.as_std()
                .get_envs()
                .find(|(k, _)| *k == "PWD")
                .and_then(|(_, v)| v.map(PathBuf::from))
        };
        let cmd = build_command(&CommandSpec::new("git"), Some(dir.path()));
        assert_eq!(pwd(&cmd).as_deref(), Some(dir.path()));
        assert_eq!(cmd.as_std().get_current_dir(), Some(dir.path()));
        // O diretório do próprio comando vale sobre o padrão.
        let own = dir.path().join("sub");
        let cmd = build_command(&CommandSpec::new("git").cwd(&own), Some(dir.path()));
        assert_eq!(pwd(&cmd), Some(own));
        // Sem diretório, nada é imposto.
        assert_eq!(pwd(&build_command(&CommandSpec::new("git"), None)), None);
    }

    #[test]
    fn state_db_roundtrip() {
        for s in [
            TaskState::Completed,
            TaskState::Failed("x y".into()),
            TaskState::Running,
        ] {
            assert_eq!(TaskState::from_db(&s.to_db()), s);
        }
        assert_eq!(TaskState::from_db("Completed"), TaskState::Completed);
    }

    /// O que o script faz depois de imprimir as linhas do arquivo.
    #[derive(Clone, Copy, PartialEq)]
    enum Cauda {
        /// Sai na hora.
        Sai,
        /// Fica vivo: o processo não termina sozinho.
        Preso,
        /// Um filho em segundo plano herda a saída e segura o cano aberto.
        Herdeiro,
    }

    /// Imprime um arquivo de linhas reais e, conforme a `Cauda`, fica esperando
    /// (para o cancelamento) ou deixa um filho segurando a saída. O parser e o
    /// acompanhante são os do provedor real.
    struct Lines(PathBuf, Cauda, Arc<dyn AgentProvider>);
    impl AgentProvider for Lines {
        fn id(&self) -> &str {
            "lines"
        }
        fn display_name(&self) -> &str {
            "Lines"
        }
        fn detect(&self) -> Option<PathBuf> {
            None
        }
        fn login_status(&self) -> LoginStatus {
            LoginStatus::Unknown
        }
        fn login_command(&self) -> CommandSpec {
            CommandSpec::new("cmd")
        }
        fn task_command(
            &self,
            _p: &str,
            cwd: &Path,
            _s: Option<&str>,
            _o: &TurnOptions,
        ) -> CommandSpec {
            let f = self.0.to_string_lossy().into_owned();
            let c = if cfg!(windows) {
                let tail = match self.1 {
                    Cauda::Sai => "",
                    Cauda::Preso => " & ping -n 30 127.0.0.1 >NUL",
                    Cauda::Herdeiro => " & start /b ping -n 10 127.0.0.1",
                };
                CommandSpec::new("cmd")
                    .arg("/c")
                    .arg(format!("type {}{tail}", f.replace('/', "\\")))
            } else {
                let tail = match self.1 {
                    Cauda::Sai => "",
                    Cauda::Preso => "; sleep 30",
                    Cauda::Herdeiro => "; sleep 10 &",
                };
                CommandSpec::new("sh")
                    .arg("-c")
                    .arg(format!("cat '{f}'{tail}"))
            };
            c.cwd(cwd)
        }
        fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
            self.2.parse_line(l)
        }
        fn turn_tracker(&self) -> Box<dyn crate::agents::provider::TurnTracker> {
            self.2.turn_tracker()
        }
        fn turn_ends_on_result(&self) -> bool {
            self.2.turn_ends_on_result()
        }
    }

    #[tokio::test]
    async fn cancelled_claude_turn_records_partial_usage() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("parcial.jsonl");
        std::fs::write(
            &f,
            [
                r#"{"type":"system","subtype":"init","cwd":"x","session_id":"s-cancel","model":"claude-sonnet-4-5"}"#,
                r#"{"type":"assistant","message":{"id":"msg_1","model":"claude-sonnet-4-5","content":[{"type":"text","text":"Vou ler"}],"usage":{"input_tokens":3,"cache_creation_input_tokens":2000,"cache_read_input_tokens":15000,"output_tokens":8}},"parent_tool_use_id":null,"session_id":"s-cancel"}"#,
                r#"{"type":"assistant","message":{"id":"msg_1","model":"claude-sonnet-4-5","content":[{"type":"tool_use","id":"toolu_1","name":"Read","input":{"file_path":"a.txt"}}],"usage":{"input_tokens":3,"cache_creation_input_tokens":2000,"cache_read_input_tokens":15000,"output_tokens":61}},"parent_tool_use_id":null,"session_id":"s-cancel"}"#,
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let dbp = dir.path().join("h.db");
        let prov: Arc<dyn AgentProvider> = Arc::new(Lines(
            f,
            Cauda::Preso,
            Arc::new(crate::agents::claude::ClaudeProvider::new()),
        ));
        let o = Orchestrator::with_db(vec![prov], Some(Db::open(&dbp).unwrap()));
        let id = o.submit(dir.path(), "lines", "leia a.txt").unwrap();
        // Espera as linhas chegarem antes de cancelar.
        for _ in 0..200 {
            if o.history(id)
                .iter()
                .any(|e| matches!(e, AgentEvent::ToolUse { .. }))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        o.cancel(id).unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Cancelled);
        let rows = o
            .db()
            .unwrap()
            .usage_rows(crate::db::TimeRange::all())
            .unwrap();
        assert_eq!(rows.len(), 1, "{rows:?}");
        let u = &rows[0].usage;
        assert_eq!(
            (u.input_tokens, u.output_tokens, u.cache_read, u.cache_write),
            (3, 61, 15000, 2000)
        );
        assert_eq!(u.model.as_deref(), Some("claude-sonnet-4-5"));
        assert!(o
            .history(id)
            .iter()
            .any(|e| matches!(e, AgentEvent::Usage(_))));
        assert!(!o
            .history(id)
            .iter()
            .any(|e| matches!(e, AgentEvent::Result { .. })));
    }

    #[tokio::test]
    async fn opencode_without_last_step_finish_gets_result() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("oc.jsonl");
        std::fs::write(
            &f,
            [
                r#"{"type":"step_start","timestamp":1,"sessionID":"ses_abc","part":{"id":"prt_1","sessionID":"ses_abc","messageID":"msg_1","type":"step-start"}}"#,
                r#"{"type":"tool_use","timestamp":2,"sessionID":"ses_abc","part":{"type":"tool","id":"call_3","tool":"read","state":{"status":"completed","input":{"filePath":"a.txt"},"output":"a"}}}"#,
                r#"{"type":"step_finish","timestamp":3,"sessionID":"ses_abc","part":{"type":"step-finish","reason":"tool-calls","cost":0,"tokens":{"input":10959,"output":36,"reasoning":114,"cache":{"read":0,"write":0}}}}"#,
                r#"{"type":"step_start","timestamp":4,"sessionID":"ses_abc","part":{"id":"prt_2","sessionID":"ses_abc","messageID":"msg_2","type":"step-start"}}"#,
                r#"{"type":"text","timestamp":5,"sessionID":"ses_abc","part":{"type":"text","text":"pronto","time":{"start":1,"end":2}}}"#,
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let dbp = dir.path().join("h.db");
        let prov: Arc<dyn AgentProvider> = Arc::new(Lines(
            f,
            Cauda::Sai,
            Arc::new(crate::agents::opencode::OpencodeProvider::new()),
        ));
        let o = Orchestrator::with_db(vec![prov], Some(Db::open(&dbp).unwrap()));
        let id = o.submit(dir.path(), "lines", "leia").unwrap();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        let h = o.history(id);
        assert!(
            matches!(
                h.last(),
                Some(AgentEvent::Result {
                    ok: true,
                    cost: None,
                    ..
                })
            ),
            "{h:?}"
        );
        let rows = o
            .db()
            .unwrap()
            .usage_rows(crate::db::TimeRange::all())
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].usage.input_tokens, 10959);
    }

    /// Linhas do OpenCode com um passo final completo.
    const OC_FIM: &[&str] = &[
        r#"{"type":"step_start","timestamp":1,"sessionID":"ses_abc","part":{"id":"prt_1","sessionID":"ses_abc","messageID":"msg_1","type":"step-start"}}"#,
        r#"{"type":"text","timestamp":2,"sessionID":"ses_abc","part":{"type":"text","text":"pronto","time":{"start":1,"end":2}}}"#,
        r#"{"type":"step_finish","timestamp":3,"sessionID":"ses_abc","part":{"type":"step-finish","reason":"stop","cost":0,"tokens":{"input":10,"output":2,"reasoning":0,"cache":{"read":0,"write":0}}}}"#,
    ];

    /// O OpenCode anuncia o fim no `step_finish` final. Se a CLI continuar viva
    /// depois dele, o turno tem de acabar do mesmo jeito: senão a conversa fica
    /// "trabalhando" para sempre.
    #[tokio::test]
    async fn result_encerra_o_turno_mesmo_com_a_cli_viva() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("oc.jsonl");
        std::fs::write(&f, OC_FIM.join("\n") + "\n").unwrap();
        let prov: Arc<dyn AgentProvider> = Arc::new(Lines(
            f,
            Cauda::Preso,
            Arc::new(crate::agents::opencode::OpencodeProvider::new()),
        ));
        let o = Orchestrator::with_db(vec![prov], Some(Db::open(dir.path().join("h.db")).unwrap()));
        let id = o.submit(dir.path(), "lines", "leia").unwrap();
        let inicio = std::time::Instant::now();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert!(
            inicio.elapsed() < Duration::from_secs(10),
            "o turno esperou a CLI sair: {:?}",
            inicio.elapsed()
        );
        assert!(
            o.history(id)
                .iter()
                .any(|e| matches!(e, AgentEvent::Result { ok: true, .. })),
            "{:?}",
            o.history(id)
        );
    }

    /// Um filho que herda a saída e sobrevive ao processo não pode segurar o
    /// turno: depois que a CLI morre, a leitura é drenada com prazo.
    #[cfg(unix)]
    #[tokio::test]
    async fn filho_segurando_a_saida_nao_segura_o_turno() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("oc.jsonl");
        std::fs::write(&f, OC_FIM.join("\n") + "\n").unwrap();
        let prov: Arc<dyn AgentProvider> = Arc::new(Lines(
            f,
            Cauda::Herdeiro,
            Arc::new(crate::agents::opencode::OpencodeProvider::new()),
        ));
        let o = Orchestrator::new(vec![prov]);
        let id = o.submit(dir.path(), "lines", "leia").unwrap();
        let inicio = std::time::Instant::now();
        assert_eq!(wait_final(&o, id).await, TaskState::Completed);
        assert!(
            inicio.elapsed() < Duration::from_secs(5),
            "o filho segurou o turno: {:?}",
            inicio.elapsed()
        );
    }

    /// O `Result` sozinho encerra a espera depois da janela curta.
    #[tokio::test]
    async fn result_encerra_a_espera_do_fim_do_turno() {
        let (tx, rx) = mpsc::unbounded_channel();
        let espera = tokio::spawn(espera_fim(rx, Duration::from_millis(50)));
        tx.send(Fim::Resultado).unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            espera.is_finished(),
            "o Result sozinho devia encerrar a espera"
        );
    }

    /// Trabalho em segundo plano anunciado depois do `Result`: o turno não acabou.
    #[tokio::test]
    async fn segundo_plano_anunciado_depois_do_result_segura_o_turno() {
        let (tx, rx) = mpsc::unbounded_channel();
        let espera = tokio::spawn(espera_fim(rx, Duration::from_millis(50)));
        tx.send(Fim::Resultado).unwrap();
        tx.send(Fim::Fundo).unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            !espera.is_finished(),
            "a CLI ainda espera trabalho em segundo plano"
        );
        drop(tx);
        assert!(!espera.is_finished());
        espera.abort();
    }
}
