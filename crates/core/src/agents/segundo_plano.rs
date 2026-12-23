//! Três ciclos de vida, três máquinas de estado.
//!
//! O Argus sempre teve um [`TaskState`](super::orchestrator::TaskState) só, e
//! ele responde por coisas diferentes ao mesmo tempo: o turno que o usuário
//! pediu, o trabalho que nasceu dentro dele e o processo da CLI que hospeda a
//! conversa. Quando os três moram num campo, o fim de um apaga o outro — o
//! turno acaba e o subagente que continuava vivo aparece como interrompido, ou
//! pior, como concluído sem nunca ter devolvido nada.
//!
//! Aqui eles são separados: [`TurnState`] para o turno, [`BackgroundTaskState`]
//! para cada trabalho em segundo plano e [`SessionHostState`] para o processo.
//! O [`Painel`] guarda isso por conversa e aplica os eventos do agente.
//!
//! Duas regras valem acima de qualquer evento:
//!
//! - **Estado terminal não volta atrás.** Evento repetido, atrasado ou fora de
//!   ordem não faz uma tarefa concluída voltar a correr.
//! - **Não se infere conclusão.** Sem evento terminal, o estado é
//!   [`BackgroundTaskState::Unknown`], e não "deu certo". Um `tool_result`
//!   sozinho não prova que o subagente acabou: desde a 2.1.332 ele costuma ser
//!   só um ponteiro para o relatório que vem depois.
//!
//! Nem tudo nasce de uma conversa: servidor, rotina, build e sincronização são
//! trabalho do próprio Argus, e vivem no [`Escopo::Avulso`], agrupados pelo
//! projeto. Entra no painel só o que o Argus disparou ou de fato detectou — um
//! processo não é atribuído a ele por parecença de nome.
//!
//! As tarefas são gravadas (o banco é opcional); o turno e o host, não. O
//! estado do host é do processo, que não sobrevive ao fechamento do app, e o
//! fim do turno já está no `state` da tarefa. Ao reabrir, [`Painel::carregar`]
//! traz o que estava guardado e marca como desconhecido o que estava ativo —
//! nunca como concluído.

use super::provider::AgentEvent;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;

/// Ciclo de vida do turno principal: o que o usuário pediu, uma vez.
/// No JSON (a tela) sai o mesmo texto do `as_str` (o do banco).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnState {
    Queued,
    Starting,
    Running,
    WaitingPermission,
    Completed,
    Failed,
    CancelRequested,
    Cancelled,
    Interrupted,
    /// Antes do primeiro evento, e sempre que falta evidência.
    #[default]
    Unknown,
}

impl TurnState {
    /// Acabou de vez: nenhum evento tira o turno daqui.
    pub fn terminal(self) -> bool {
        matches!(
            self,
            TurnState::Completed
                | TurnState::Failed
                | TurnState::Cancelled
                | TurnState::Interrupted
        )
    }
    pub fn as_str(self) -> &'static str {
        match self {
            TurnState::Queued => "queued",
            TurnState::Starting => "starting",
            TurnState::Running => "running",
            TurnState::WaitingPermission => "waiting_permission",
            TurnState::Completed => "completed",
            TurnState::Failed => "failed",
            TurnState::CancelRequested => "cancel_requested",
            TurnState::Cancelled => "cancelled",
            TurnState::Interrupted => "interrupted",
            TurnState::Unknown => "unknown",
        }
    }
}

/// Ciclo de vida de um trabalho em segundo plano (subagente, comando, servidor).
/// No JSON (a tela) sai o mesmo texto do `as_str` (o do banco).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundTaskState {
    Created,
    Starting,
    Running,
    WaitingPermission,
    /// Devolveu, mas deixou um processo filho vivo: o comando de shell que
    /// sobrevive ao turno de quem o chamou.
    WaitingChildProcess,
    /// Terminou e o aviso chegou à sessão, mas o resultado ainda não foi lido
    /// pelo turno de destino.
    CompletionNotified,
    Succeeded,
    Failed,
    CancelRequested,
    Cancelled,
    Interrupted,
    /// Sem evidência. É aqui que para o que o Argus perdeu de vista — nunca em
    /// `Succeeded`.
    Unknown,
}

impl BackgroundTaskState {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            BackgroundTaskState::Succeeded
                | BackgroundTaskState::Failed
                | BackgroundTaskState::Cancelled
                | BackgroundTaskState::Interrupted
        )
    }
    /// Parou de andar, com ou sem veredito. Inclui o `Unknown`: ele não é
    /// terminal (um evento atrasado ainda pode corrigi-lo), mas também não é
    /// trabalho em curso — e é por isso que ele também carimba a hora do fim.
    /// Sem esse carimbo a limpeza do histórico, que corta por `finished_at`,
    /// nunca alcançaria o que o Argus perdeu de vista.
    pub fn repousa(self) -> bool {
        !self.ativa()
    }
    /// Ainda conta como trabalho em andamento (a tela mostra como ativo).
    pub fn ativa(self) -> bool {
        matches!(
            self,
            BackgroundTaskState::Created
                | BackgroundTaskState::Starting
                | BackgroundTaskState::Running
                | BackgroundTaskState::WaitingPermission
                | BackgroundTaskState::WaitingChildProcess
                | BackgroundTaskState::CancelRequested
        )
    }
    pub fn as_str(self) -> &'static str {
        match self {
            BackgroundTaskState::Created => "created",
            BackgroundTaskState::Starting => "starting",
            BackgroundTaskState::Running => "running",
            BackgroundTaskState::WaitingPermission => "waiting_permission",
            BackgroundTaskState::WaitingChildProcess => "waiting_child_process",
            BackgroundTaskState::CompletionNotified => "completion_notified",
            BackgroundTaskState::Succeeded => "succeeded",
            BackgroundTaskState::Failed => "failed",
            BackgroundTaskState::CancelRequested => "cancel_requested",
            BackgroundTaskState::Cancelled => "cancelled",
            BackgroundTaskState::Interrupted => "interrupted",
            BackgroundTaskState::Unknown => "unknown",
        }
    }
    /// O que o banco guardou. Valor que não se reconhece vira `Unknown` — é o
    /// que ele é: o Argus não sabe em que estado aquilo parou.
    pub fn parse(s: &str) -> BackgroundTaskState {
        match s {
            "created" => BackgroundTaskState::Created,
            "starting" => BackgroundTaskState::Starting,
            "running" => BackgroundTaskState::Running,
            "waiting_permission" => BackgroundTaskState::WaitingPermission,
            "waiting_child_process" => BackgroundTaskState::WaitingChildProcess,
            "completion_notified" => BackgroundTaskState::CompletionNotified,
            "succeeded" => BackgroundTaskState::Succeeded,
            "failed" => BackgroundTaskState::Failed,
            "cancel_requested" => BackgroundTaskState::CancelRequested,
            "cancelled" => BackgroundTaskState::Cancelled,
            "interrupted" => BackgroundTaskState::Interrupted,
            _ => BackgroundTaskState::Unknown,
        }
    }
}

/// Ciclo de vida do processo que hospeda a conversa.
///
/// Ele não morre porque um turno acabou: só por decisão do Argus, por
/// encerramento confirmado pela CLI ou por falha real do processo.
/// No JSON (a tela) sai o mesmo texto do `as_str` (o do banco).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionHostState {
    Starting,
    Ready,
    Busy,
    Idle,
    Stopping,
    Stopped,
    Crashed,
    /// Antes do primeiro evento o Argus não sabe nada do processo.
    #[default]
    Unknown,
}

impl SessionHostState {
    pub fn terminal(self) -> bool {
        matches!(self, SessionHostState::Stopped | SessionHostState::Crashed)
    }
    /// Dá para mandar outro turno por ele.
    pub fn reaproveitavel(self) -> bool {
        matches!(
            self,
            SessionHostState::Ready | SessionHostState::Idle | SessionHostState::Busy
        )
    }
    pub fn as_str(self) -> &'static str {
        match self {
            SessionHostState::Starting => "starting",
            SessionHostState::Ready => "ready",
            SessionHostState::Busy => "busy",
            SessionHostState::Idle => "idle",
            SessionHostState::Stopping => "stopping",
            SessionHostState::Stopped => "stopped",
            SessionHostState::Crashed => "crashed",
            SessionHostState::Unknown => "unknown",
        }
    }
}

/// Quem começou o trabalho. `Externo` é o que o Argus só encontrou rodando:
/// não se atribui a ele um processo por parecença de nome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origem {
    #[serde(rename = "argus")]
    Argus,
    #[serde(rename = "agent")]
    Agente,
    #[serde(rename = "autowork")]
    Autowork,
    #[serde(rename = "schedule")]
    Rotina,
    #[serde(rename = "remote")]
    Remoto,
    #[serde(rename = "mobile")]
    Celular,
    #[serde(rename = "external")]
    Externo,
}

impl Origem {
    pub fn as_str(self) -> &'static str {
        match self {
            Origem::Argus => "argus",
            Origem::Agente => "agent",
            Origem::Autowork => "autowork",
            Origem::Rotina => "schedule",
            Origem::Remoto => "remote",
            Origem::Celular => "mobile",
            Origem::Externo => "external",
        }
    }
    pub fn parse(s: &str) -> Origem {
        match s {
            "argus" => Origem::Argus,
            "agent" => Origem::Agente,
            "autowork" => Origem::Autowork,
            "schedule" => Origem::Rotina,
            "remote" => Origem::Remoto,
            "mobile" => Origem::Celular,
            // Não se atribui ao Argus o que não se reconhece.
            _ => Origem::Externo,
        }
    }
}

/// Que tipo de trabalho é. Nem todo PID é tarefa de agente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tipo {
    #[serde(rename = "agent_turn")]
    Turno,
    #[serde(rename = "subagent")]
    Subagente,
    #[serde(rename = "shell")]
    Shell,
    #[serde(rename = "server")]
    Servidor,
    #[serde(rename = "schedule")]
    Rotina,
    #[serde(rename = "sync")]
    Sincronia,
    #[serde(rename = "other")]
    Outro,
}

impl Tipo {
    pub fn as_str(self) -> &'static str {
        match self {
            Tipo::Turno => "agent_turn",
            Tipo::Subagente => "subagent",
            Tipo::Shell => "shell",
            Tipo::Servidor => "server",
            Tipo::Rotina => "schedule",
            Tipo::Sincronia => "sync",
            Tipo::Outro => "other",
        }
    }
    pub fn parse(s: &str) -> Tipo {
        match s {
            "agent_turn" => Tipo::Turno,
            "subagent" => Tipo::Subagente,
            "shell" => Tipo::Shell,
            "server" => Tipo::Servidor,
            "schedule" => Tipo::Rotina,
            "sync" => Tipo::Sincronia,
            _ => Tipo::Outro,
        }
    }
}

/// Um trabalho em segundo plano, com o vínculo de quem o originou.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackgroundTask {
    /// Único e estável dentro da conversa (nos subagentes, o id do `tool_use`).
    pub id: String,
    /// Subagente que o criou. None = nasceu do agente principal.
    pub parent_task_id: Option<String>,
    /// Raiz da árvore: agrupa tudo o que descende de um mesmo pedido.
    pub root_task_id: String,
    pub origin: Origem,
    /// Conversa do orquestrador a que pertence. `None` no trabalho que não
    /// nasceu de uma conversa: servidor, rotina, sincronia — e é por isso que
    /// o `project` existe, porque para esses é o projeto que agrupa.
    pub conversa: Option<u64>,
    /// Projeto relacionado, quando houver.
    #[serde(default)]
    pub project: Option<String>,
    pub session_id: Option<String>,
    pub process_id: Option<u32>,
    pub kind: Tipo,
    pub status: BackgroundTaskState,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub updated_at: u64,
    pub finished_at: Option<u64>,
    /// Uma linha legível: a descrição do subagente, o que ele está fazendo agora.
    pub summary: String,
    /// Por que parou, quando não foi um fim limpo. Vazio no caminho normal.
    #[serde(default)]
    pub motivo: String,
    /// Foi solto em segundo plano: o fim dele pode cair num turno seguinte, e o
    /// turno atual acabar sem ele não é interrupção.
    #[serde(default)]
    pub solto: bool,
    /// Números e dados do tipo (tokens, duração, ferramentas usadas).
    #[serde(default)]
    pub metadata: serde_json::Value,
}

impl BackgroundTask {
    /// Um trabalho novo, ainda em `Created`. `conversa` é `None` no que não
    /// nasceu de uma conversa.
    pub fn nova(
        id: impl Into<String>,
        conversa: Option<u64>,
        kind: Tipo,
        origin: Origem,
        agora: u64,
    ) -> BackgroundTask {
        let id = id.into();
        BackgroundTask {
            root_task_id: id.clone(),
            id,
            parent_task_id: None,
            origin,
            conversa,
            project: None,
            session_id: None,
            process_id: None,
            kind,
            status: BackgroundTaskState::Created,
            created_at: agora,
            started_at: None,
            updated_at: agora,
            finished_at: None,
            summary: String::new(),
            motivo: String::new(),
            solto: false,
            metadata: serde_json::Value::Null,
        }
    }

    /// Projeto a que o trabalho pertence.
    pub fn no_projeto(mut self, p: impl Into<String>) -> BackgroundTask {
        self.project = Some(p.into());
        self
    }
    /// A linha legível que a tela mostra.
    pub fn resumindo(mut self, s: impl Into<String>) -> BackgroundTask {
        self.summary = s.into();
        self
    }
    /// Processo do sistema, quando houver.
    pub fn no_processo(mut self, pid: u32) -> BackgroundTask {
        self.process_id = Some(pid);
        self
    }
    /// Pendura o trabalho sob outro: herda a raiz, que é o que agrupa a árvore.
    pub fn sob(mut self, pai: &BackgroundTask) -> BackgroundTask {
        self.parent_task_id = Some(pai.id.clone());
        self.root_task_id = pai.root_task_id.clone();
        self
    }
    pub fn com_metadata(mut self, v: serde_json::Value) -> BackgroundTask {
        self.metadata = v;
        self
    }

    /// Leva a tarefa a `novo`, se isso for permitido. Devolve se mudou.
    ///
    /// É aqui que mora a idempotência: de um estado terminal não se sai, e
    /// repetir o estado atual não mexe no relógio. Um evento atrasado que
    /// chegasse depois do fim tentaria justamente isso.
    pub fn ir_para(&mut self, novo: BackgroundTaskState, agora: u64) -> bool {
        if self.status == novo || self.status.terminal() {
            return false;
        }
        self.status = novo;
        self.updated_at = agora;
        if self.started_at.is_none() && !matches!(novo, BackgroundTaskState::Created) {
            self.started_at = Some(agora);
        }
        if novo.repousa() {
            self.finished_at = Some(agora);
            self.solto = false;
        }
        true
    }
}

/// O que o Argus sabe de uma conversa: o processo, o turno e a árvore de
/// trabalho em segundo plano.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Conversa {
    /// Antes do primeiro evento o Argus não sabe nada do processo: `Unknown`.
    pub host: SessionHostState,
    pub turno: TurnState,
    /// Na ordem em que nasceram.
    pub tarefas: Vec<BackgroundTask>,
    /// Id do turno em andamento no painel. É a raiz da árvore: o subagente que
    /// nasce do agente principal pendura nele, e é assim que a tela mostra uma
    /// tarefa agrupada em vez de itens sem relação (4.5).
    #[serde(default)]
    pub turno_id: Option<String>,
    /// Quantos trabalhos a própria CLI diz ter em voo (`background_tasks_changed`).
    /// Serve para conferir a contagem, nunca para mudar estado: a CLI dizer zero
    /// não é evento terminal de tarefa nenhuma.
    pub listadas: usize,
}

impl Conversa {
    fn tarefa_mut(&mut self, id: &str) -> Option<&mut BackgroundTask> {
        self.tarefas.iter_mut().find(|t| t.id == id)
    }
    pub fn tarefa(&self, id: &str) -> Option<&BackgroundTask> {
        self.tarefas.iter().find(|t| t.id == id)
    }
    /// As tarefas que ainda contam como trabalho em andamento.
    pub fn ativas(&self) -> Vec<&BackgroundTask> {
        self.tarefas.iter().filter(|t| t.status.ativa()).collect()
    }

    /// Leva o turno a `novo`, respeitando o estado terminal. Devolve se mudou.
    pub fn turno_para(&mut self, novo: TurnState) -> bool {
        if self.turno == novo || self.turno.terminal() {
            return false;
        }
        self.turno = novo;
        true
    }

    /// Leva o host a `novo`. `Crashed` e `Stopped` passam por cima de qualquer
    /// coisa: são fatos do processo, não deduções.
    pub fn host_para(&mut self, novo: SessionHostState) -> bool {
        if self.host == novo || (self.host.terminal() && !novo.terminal()) {
            return false;
        }
        self.host = novo;
        true
    }
}

/// Escopo de um grupo de trabalho no painel.
///
/// Quase tudo nasce dentro de uma conversa, mas servidor, rotina e sincronia
/// não têm nenhuma — e inventar uma para eles faria a tela mostrar trabalho do
/// Argus como se fosse de um agente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Escopo {
    Conversa(u64),
    /// Trabalho do próprio Argus, sem conversa. Quem agrupa é o projeto.
    Avulso,
}

impl Escopo {
    pub fn de(conversa: Option<u64>) -> Escopo {
        match conversa {
            Some(c) => Escopo::Conversa(c),
            None => Escopo::Avulso,
        }
    }
}

/// Quadro de estado por escopo.
///
/// Só as tarefas em segundo plano são gravadas, e de propósito: o estado do
/// host é do processo, que não sobrevive ao fechamento do app, e o fim do turno
/// já está no `state` da tarefa. Guardar os três daria ao banco uma certeza que
/// ele não tem — é exatamente o "o banco diz `running`" que a regra 10 proíbe
/// tomar como prova.
#[derive(Default)]
pub struct Painel {
    conversas: Mutex<HashMap<Escopo, Conversa>>,
    db: Option<std::sync::Arc<crate::db::Db>>,
}

impl std::fmt::Debug for Painel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Painel")
            .field("conversas", &self.conversas)
            .finish_non_exhaustive()
    }
}

impl Painel {
    pub fn new() -> Painel {
        Painel::default()
    }

    /// Painel que grava o que muda. Sem banco ele funciona igual, só não
    /// lembra depois de fechar.
    pub fn com_banco(db: Option<std::sync::Arc<crate::db::Db>>) -> Painel {
        Painel {
            conversas: Mutex::new(HashMap::new()),
            db,
        }
    }

    /// Repõe o que estava guardado, agrupando por conversa. Devolve quantas
    /// tarefas voltaram.
    ///
    /// O que estava ativo não volta ativo: o processo que o executava morreu
    /// com o app. Fica `Unknown`, com a causa — nunca `Succeeded`.
    pub fn carregar(&self, guardadas: Vec<BackgroundTask>, agora: u64) -> usize {
        let mut m = self.conversas.lock().unwrap();
        let mut n = 0;
        for mut t in guardadas {
            if t.status.ativa() {
                t.motivo = "app fechado com o trabalho em andamento".into();
                t.ir_para(BackgroundTaskState::Unknown, agora);
                if let Some(db) = &self.db {
                    let _ = db.save_background_task(&t);
                }
            }
            m.entry(Escopo::de(t.conversa)).or_default().tarefas.push(t);
            n += 1;
        }
        n
    }

    /// Cópia do estado de uma conversa (None se nunca houve evento dela).
    pub fn conversa(&self, conv: u64) -> Option<Conversa> {
        self.conversas
            .lock()
            .unwrap()
            .get(&Escopo::Conversa(conv))
            .cloned()
    }

    /// O trabalho que não nasceu de conversa nenhuma: servidor, rotina,
    /// sincronia e comando que o próprio Argus disparou.
    pub fn avulsas(&self) -> Vec<BackgroundTask> {
        self.conversas
            .lock()
            .unwrap()
            .get(&Escopo::Avulso)
            .map(|c| c.tarefas.clone())
            .unwrap_or_default()
    }

    /// Tudo o que o painel conhece, de todas as conversas e do próprio Argus.
    /// É o que a área "Segundo plano" lista, sem depender de conversa em foco.
    pub fn todas(&self) -> Vec<BackgroundTask> {
        self.conversas
            .lock()
            .unwrap()
            .values()
            .flat_map(|c| c.tarefas.iter().cloned())
            .collect()
    }

    /// Uma tarefa qualquer, esteja ela numa conversa ou solta no Argus.
    pub fn tarefa(&self, conversa: Option<u64>, id: &str) -> Option<BackgroundTask> {
        self.conversas
            .lock()
            .unwrap()
            .get(&Escopo::de(conversa))
            .and_then(|c| c.tarefa(id).cloned())
    }

    /// Esquece a conversa (ela foi apagada).
    pub fn esquecer(&self, conv: u64) {
        self.conversas
            .lock()
            .unwrap()
            .remove(&Escopo::Conversa(conv));
    }

    /// Registra um trabalho que já nasce andando. Devolve `false` se o id já
    /// existia naquele escopo — nada é sobrescrito, porque um começo repetido
    /// faria uma tarefa em curso voltar ao início.
    pub fn registrar(&self, t: BackgroundTask) -> bool {
        let agora = t.created_at;
        let esc = Escopo::de(t.conversa);
        self.com_em(esc, agora, |c| {
            if c.tarefa(&t.id).is_some() {
                return false;
            }
            let mut t = t;
            t.ir_para(BackgroundTaskState::Running, agora);
            c.tarefas.push(t);
            true
        })
    }

    /// Leva uma tarefa a outro estado, com a causa quando não for fim limpo.
    /// Vale para qualquer origem; as regras de terminal continuam as mesmas.
    pub fn mudar(
        &self,
        conversa: Option<u64>,
        id: &str,
        novo: BackgroundTaskState,
        motivo: &str,
        agora: u64,
    ) -> bool {
        self.com_em(Escopo::de(conversa), agora, |c| match c.tarefa_mut(id) {
            Some(t) => {
                if !motivo.is_empty() && !t.status.terminal() {
                    t.motivo = motivo.to_string();
                }
                t.ir_para(novo, agora)
            }
            None => false,
        })
    }

    /// Fecha o trabalho avulso que abriu uma conversa, quando ela termina.
    ///
    /// Rotina e sincronização existem antes da conversa e vivem por ela: o
    /// vínculo está em `metadata.conversa`. Ter um fechador só, aqui, evita o
    /// que seria pior que não fechar — dois donos gravando vereditos diferentes
    /// sobre o mesmo trabalho.
    pub fn conversa_terminou(
        &self,
        conv: u64,
        fim: BackgroundTaskState,
        motivo: &str,
        agora: u64,
    ) -> usize {
        let tocadas: Vec<BackgroundTask> = {
            let mut m = self.conversas.lock().unwrap();
            let Some(c) = m.get_mut(&Escopo::Avulso) else {
                return 0;
            };
            let mut out = Vec::new();
            for t in c.tarefas.iter_mut() {
                if t.status.terminal()
                    || t.metadata.get("conversa").and_then(|v| v.as_u64()) != Some(conv)
                {
                    continue;
                }
                if !motivo.is_empty() {
                    t.motivo = motivo.to_string();
                }
                if t.ir_para(fim, agora) {
                    out.push(t.clone());
                }
            }
            out
        };
        if let Some(db) = &self.db {
            for t in &tocadas {
                if let Err(e) = db.save_background_task(t) {
                    tracing::warn!("trabalho em segundo plano não gravado ({}): {e}", t.id);
                }
            }
        }
        tocadas.len()
    }

    /// Encerra o trabalho ligado a um processo do sistema. Devolve quantos
    /// mudaram — normalmente um, zero se aquele processo não era do Argus.
    ///
    /// Vale para o que tem PID (servidor, comando). O processo é procurado em
    /// todos os escopos: quem derruba um servidor sabe o PID, não a conversa.
    pub fn encerrar_processo(
        &self,
        pid: u32,
        novo: BackgroundTaskState,
        motivo: &str,
        agora: u64,
    ) -> usize {
        let tocadas: Vec<BackgroundTask> = {
            let mut m = self.conversas.lock().unwrap();
            let mut out = Vec::new();
            for c in m.values_mut() {
                for t in c
                    .tarefas
                    .iter_mut()
                    .filter(|t| t.process_id == Some(pid) && !t.status.terminal())
                {
                    if !motivo.is_empty() {
                        t.motivo = motivo.to_string();
                    }
                    if t.ir_para(novo, agora) {
                        out.push(t.clone());
                    }
                }
            }
            out
        };
        if let Some(db) = &self.db {
            for t in &tocadas {
                if let Err(e) = db.save_background_task(t) {
                    tracing::warn!("trabalho em segundo plano não gravado ({}): {e}", t.id);
                }
            }
        }
        tocadas.len()
    }

    fn com<R>(&self, esc: Escopo, f: impl FnOnce(&mut Conversa) -> R) -> R {
        let mut m = self.conversas.lock().unwrap();
        f(m.entry(esc).or_default())
    }

    /// Como [`Painel::com`], mas grava o que foi tocado nesta chamada.
    ///
    /// Toda mutação de tarefa carimba `updated_at` com `agora`, então é por ele
    /// que se sabe o que mudou. Duas chamadas no mesmo segundo regravam uma
    /// tarefa que não mudou — custo de um `UPSERT`, e nenhum erro.
    fn com_em<R>(&self, esc: Escopo, agora: u64, f: impl FnOnce(&mut Conversa) -> R) -> R {
        let (r, tocadas) = {
            let mut m = self.conversas.lock().unwrap();
            let c = m.entry(esc).or_default();
            let r = f(c);
            let tocadas: Vec<BackgroundTask> = if self.db.is_some() {
                c.tarefas
                    .iter()
                    .filter(|t| t.updated_at >= agora)
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            (r, tocadas)
        };
        if let Some(db) = &self.db {
            for t in &tocadas {
                if let Err(e) = db.save_background_task(t) {
                    tracing::warn!("trabalho em segundo plano não gravado ({}): {e}", t.id);
                }
            }
        }
        r
    }

    /// O usuário pediu um turno: o host vai subir (ou já está de pé).
    pub fn turno_pedido(&self, conv: u64) {
        self.com(Escopo::Conversa(conv), |c| {
            // Turno novo: o anterior já terminou, e o estado dele não trava este.
            c.turno = TurnState::Queued;
            if !c.host.reaproveitavel() {
                c.host = SessionHostState::Starting;
            }
        });
    }

    /// O processo subiu e o turno começou a andar.
    ///
    /// O turno também entra como trabalho em segundo plano, e é a raiz da
    /// árvore da conversa — sem ele, cada subagente seria uma raiz solta.
    pub fn turno_comecou(&self, conv: u64, agora: u64) {
        self.com_em(Escopo::Conversa(conv), agora, |c| {
            c.turno = TurnState::Starting;
            c.host_para(SessionHostState::Busy);
            let id = format!("turno:{conv}:{agora}");
            if c.tarefa(&id).is_none() {
                let mut t =
                    BackgroundTask::nova(id.clone(), Some(conv), Tipo::Turno, Origem::Argus, agora);
                t.ir_para(BackgroundTaskState::Running, agora);
                c.tarefas.push(t);
            }
            c.turno_id = Some(id);
        });
    }

    /// O usuário pediu cancelamento. Não cancela as tarefas-filhas: a política
    /// de cascata é de quem chama, por tipo de tarefa.
    pub fn cancelamento_pedido(&self, conv: u64) {
        self.com(Escopo::Conversa(conv), |c| {
            c.turno_para(TurnState::CancelRequested);
        });
    }

    /// Fim do turno principal, com o estado final já decidido por quem observou
    /// o processo.
    ///
    /// Encerra **só** o turno. As tarefas em segundo plano continuam como
    /// estão: um subagente solto segue vivo, e dizer o contrário aqui era
    /// exatamente o "falso interrompido". O host fica ocioso, reaproveitável.
    pub fn turno_terminou(&self, conv: u64, fim: TurnState, agora: u64) {
        self.com_em(Escopo::Conversa(conv), agora, |c| {
            c.turno_para(fim);
            if !c.host.terminal() {
                c.host = SessionHostState::Idle;
            }
            // A linha do turno fecha junto; a dos filhos, não.
            let destino = match fim {
                TurnState::Completed => BackgroundTaskState::Succeeded,
                TurnState::Failed => BackgroundTaskState::Failed,
                TurnState::Cancelled => BackgroundTaskState::Cancelled,
                TurnState::Interrupted => BackgroundTaskState::Interrupted,
                _ => return,
            };
            if let Some(id) = c.turno_id.take() {
                if let Some(t) = c.tarefa_mut(&id) {
                    t.ir_para(destino, agora);
                }
            }
        });
    }

    /// O processo da conversa morreu. O turno em andamento vira `Interrupted`
    /// com a causa — não `Completed`, que seria inventar um fim.
    pub fn host_caiu(&self, conv: u64, motivo: &str, agora: u64) {
        self.com_em(Escopo::Conversa(conv), agora, |c| {
            c.host = SessionHostState::Crashed;
            c.turno_para(TurnState::Interrupted);
            // O que estava correndo dentro dele parou junto, mas não se sabe
            // como: `Unknown`, com a causa registrada.
            for t in c.tarefas.iter_mut().filter(|t| t.status.ativa()) {
                t.motivo = motivo.to_string();
                t.ir_para(BackgroundTaskState::Unknown, agora);
            }
        });
    }

    /// O host foi encerrado de propósito pelo Argus.
    pub fn host_encerrado(&self, conv: u64) {
        self.com(Escopo::Conversa(conv), |c| {
            c.host = SessionHostState::Stopped;
        });
    }

    /// Alguém está esperando resposta a um pedido de permissão.
    ///
    /// `tarefa` identifica o subagente que pediu; None = o agente principal. O
    /// prompt volta à sessão principal mesmo quando nasceu num subagente em
    /// segundo plano, e é por isso que o vínculo é guardado.
    pub fn permissao(&self, conv: u64, tarefa: Option<&str>, pedindo: bool, agora: u64) {
        self.com_em(Escopo::Conversa(conv), agora, |c| match tarefa {
            Some(id) => {
                let destino = if pedindo {
                    BackgroundTaskState::WaitingPermission
                } else {
                    BackgroundTaskState::Running
                };
                if let Some(t) = c.tarefa_mut(id) {
                    t.ir_para(destino, agora);
                }
            }
            None => {
                let destino = if pedindo {
                    TurnState::WaitingPermission
                } else {
                    TurnState::Running
                };
                c.turno_para(destino);
            }
        });
    }

    /// Resultado de uma tarefa que terminou depois do turno que a criou.
    ///
    /// O aviso é anexado à conversa de origem: não vira turno novo do usuário.
    pub fn conclusao_avisada(&self, conv: u64, tarefa: &str, agora: u64) -> bool {
        self.com_em(Escopo::Conversa(conv), agora, |c| {
            match c.tarefa_mut(tarefa) {
                Some(t) => t.ir_para(BackgroundTaskState::CompletionNotified, agora),
                None => false,
            }
        })
    }

    /// Reconciliação do reinício: `vivos` são os ids que o Argus realmente
    /// encontrou rodando.
    ///
    /// O que estava ativo e não está na lista vira `Unknown`, nunca
    /// `Succeeded`: o banco dizer `running` não é prova de processo vivo.
    /// Devolve quantas tarefas mudaram.
    pub fn reconciliar(&self, conv: u64, vivos: &[String], agora: u64) -> usize {
        self.com_em(Escopo::Conversa(conv), agora, |c| {
            let mut n = 0;
            for t in c.tarefas.iter_mut().filter(|t| t.status.ativa()) {
                if !vivos.iter().any(|v| v == &t.id) {
                    t.motivo = "processo não encontrado ao reiniciar".into();
                    if t.ir_para(BackgroundTaskState::Unknown, agora) {
                        n += 1;
                    }
                }
            }
            if c.tarefas.iter().any(|t| t.status.ativa()) {
                c.host = SessionHostState::Unknown;
            } else {
                c.host = SessionHostState::Stopped;
            }
            n
        })
    }

    /// Aplica um evento do agente. Devolve se algo mudou.
    ///
    /// Os eventos que não dizem nada sobre ciclo de vida (texto, uso, limites)
    /// passam direto. `ToolResult` é um deles de propósito: ele não prova fim
    /// de subagente nenhum.
    pub fn aplicar(&self, conv: u64, ev: &AgentEvent, agora: u64) -> bool {
        let sub = ev.subagent_id().map(|s| s.to_string());
        self.com_em(Escopo::Conversa(conv), agora, |c| match ev {
            AgentEvent::Session(s) => {
                let mudou = c.host_para(SessionHostState::Ready);
                for t in c.tarefas.iter_mut() {
                    t.session_id = Some(s.clone());
                }
                mudou
            }
            AgentEvent::SubagentStart {
                id,
                parent,
                description,
                ..
            } => {
                if c.tarefa(id).is_some() {
                    return false; // evento repetido
                }
                let mut t = BackgroundTask::nova(
                    id.clone(),
                    Some(conv),
                    Tipo::Subagente,
                    Origem::Agente,
                    agora,
                );
                t.parent_task_id = parent.clone();
                // Herda a raiz do pai; sem pai, a raiz é ele mesmo.
                // Sem pai, a raiz é o turno em andamento; sem turno conhecido,
                // ele mesmo.
                t.root_task_id = parent
                    .as_deref()
                    .and_then(|p| c.tarefa(p).map(|p| p.root_task_id.clone()))
                    .or_else(|| c.turno_id.clone())
                    .unwrap_or_else(|| id.clone());
                if t.parent_task_id.is_none() {
                    t.parent_task_id = c.turno_id.clone();
                }
                t.summary = description.clone();
                t.session_id = c.tarefas.first().and_then(|f| f.session_id.clone());
                t.ir_para(BackgroundTaskState::Running, agora);
                c.tarefas.push(t);
                c.turno_para(TurnState::Running);
                true
            }
            AgentEvent::SubagentDetached { id } => match c.tarefa_mut(id) {
                Some(t) if !t.status.terminal() => {
                    t.solto = true;
                    t.updated_at = agora;
                    true
                }
                _ => false,
            },
            AgentEvent::SubagentEnd { id, ok, .. } => {
                let fim = if *ok {
                    BackgroundTaskState::Succeeded
                } else {
                    BackgroundTaskState::Failed
                };
                match c.tarefa_mut(id) {
                    Some(t) => t.ir_para(fim, agora),
                    None => false,
                }
            }
            AgentEvent::SubagentStats {
                id,
                model,
                duration_ms,
                tokens,
                tool_uses,
            } => match c.tarefa_mut(id) {
                Some(t) => {
                    t.metadata = serde_json::json!({
                        "model": model,
                        "duration_ms": duration_ms,
                        "tokens": tokens,
                        "tool_uses": tool_uses,
                    });
                    t.updated_at = agora;
                    true
                }
                None => false,
            },
            AgentEvent::SubagentProgress { id, activity, .. } => match c.tarefa_mut(id) {
                Some(t) if !t.status.terminal() => {
                    if !activity.is_empty() {
                        t.summary = activity.clone();
                    }
                    t.updated_at = agora;
                    true
                }
                _ => false,
            },
            // Só a contagem da CLI, para conferência. Zero aqui não encerra nada.
            AgentEvent::BackgroundTasks { live } => {
                let mudou = c.listadas != *live;
                c.listadas = *live;
                mudou
            }
            // Fim do turno principal. Nenhuma tarefa-filha é tocada.
            AgentEvent::Result { ok, .. } => {
                let fim = if *ok {
                    TurnState::Completed
                } else {
                    TurnState::Failed
                };
                let mudou = c.turno_para(fim);
                if !c.host.terminal() {
                    c.host = SessionHostState::Idle;
                }
                mudou
            }
            // Qualquer sinal de trabalho: o turno anda, o host está ocupado.
            // Num evento de subagente isso vale para o subagente também, que
            // pode ter voltado de uma espera.
            _ => {
                let mut mudou = c.host_para(SessionHostState::Busy);
                mudou |= c.turno_para(TurnState::Running);
                if let Some(id) = sub {
                    if let Some(t) = c.tarefa_mut(&id) {
                        if matches!(t.status, BackgroundTaskState::WaitingPermission) {
                            mudou |= t.ir_para(BackgroundTaskState::Running, agora);
                        }
                    }
                }
                mudou
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tela compara com os textos do `as_str` (`ESTADO[t.status]`): com o
    /// nome da variante no JSON ("Succeeded", "Turno"), a área Segundo plano
    /// quebrava ao listar qualquer tarefa.
    #[test]
    fn json_usa_o_mesmo_texto_do_as_str() {
        fn j<T: Serialize>(v: T) -> String {
            serde_json::to_value(v)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        }
        use BackgroundTaskState as B;
        for s in [
            B::Created,
            B::Starting,
            B::Running,
            B::WaitingPermission,
            B::WaitingChildProcess,
            B::CompletionNotified,
            B::Succeeded,
            B::Failed,
            B::CancelRequested,
            B::Cancelled,
            B::Interrupted,
            B::Unknown,
        ] {
            assert_eq!(j(s), s.as_str());
            assert_eq!(
                serde_json::from_value::<B>(serde_json::json!(s.as_str())).unwrap(),
                s
            );
        }
        use TurnState as T;
        for s in [
            T::Queued,
            T::Starting,
            T::Running,
            T::WaitingPermission,
            T::Completed,
            T::Failed,
            T::CancelRequested,
            T::Cancelled,
            T::Interrupted,
            T::Unknown,
        ] {
            assert_eq!(j(s), s.as_str());
        }
        use SessionHostState as H;
        for s in [
            H::Starting,
            H::Ready,
            H::Busy,
            H::Idle,
            H::Stopping,
            H::Stopped,
            H::Crashed,
            H::Unknown,
        ] {
            assert_eq!(j(s), s.as_str());
        }
        for o in [
            Origem::Argus,
            Origem::Agente,
            Origem::Autowork,
            Origem::Rotina,
            Origem::Remoto,
            Origem::Celular,
            Origem::Externo,
        ] {
            assert_eq!(j(o), o.as_str());
        }
        for t in [
            Tipo::Turno,
            Tipo::Subagente,
            Tipo::Shell,
            Tipo::Servidor,
            Tipo::Rotina,
            Tipo::Sincronia,
            Tipo::Outro,
        ] {
            assert_eq!(j(t), t.as_str());
        }
    }

    const T: u64 = 1_700_000_000;

    fn start(id: &str, parent: Option<&str>) -> AgentEvent {
        AgentEvent::SubagentStart {
            id: id.into(),
            parent: parent.map(String::from),
            description: format!("trabalho {id}"),
            subagent_type: "general-purpose".into(),
            prompt: "faça".into(),
        }
    }
    fn fim(id: &str, ok: bool) -> AgentEvent {
        AgentEvent::SubagentEnd {
            id: id.into(),
            ok,
            result: "pronto".into(),
        }
    }

    /// A área "Segundo plano" lista tudo sem conversa em foco: as tarefas de
    /// cada conversa e as do próprio Argus saem juntas.
    #[test]
    fn todas_junta_conversas_e_avulsas() {
        let p = Painel::new();
        p.turno_comecou(1, T);
        p.aplicar(1, &start("tA", None), T);
        p.turno_comecou(2, T);
        p.aplicar(2, &start("tB", None), T);
        assert!(p.registrar(BackgroundTask::nova(
            "srv",
            None,
            Tipo::Servidor,
            Origem::Argus,
            T
        )));

        let ids: std::collections::HashSet<String> = p.todas().into_iter().map(|t| t.id).collect();
        assert!(ids.contains("tA") && ids.contains("tB") && ids.contains("srv"));
        assert_eq!(p.avulsas().len(), 1);
    }

    /// O caso que motivou a separação: o turno acaba e o subagente continua.
    #[test]
    fn turno_termina_com_subagente_vivo() {
        let p = Painel::new();
        p.turno_pedido(1);
        p.turno_comecou(1, T);
        p.aplicar(1, &start("tA", None), T);
        p.aplicar(1, &AgentEvent::SubagentDetached { id: "tA".into() }, T + 1);
        p.aplicar(
            1,
            &AgentEvent::Result {
                ok: true,
                summary: "ok".into(),
                cost: None,
            },
            T + 2,
        );

        let c = p.conversa(1).unwrap();
        assert_eq!(c.turno, TurnState::Completed);
        assert_eq!(c.tarefa("tA").unwrap().status, BackgroundTaskState::Running);
        assert!(c.tarefa("tA").unwrap().solto);
        // O host sobrevive ao turno: dá para mandar o próximo pedido por ele.
        assert_eq!(c.host, SessionHostState::Idle);
        assert!(c.host.reaproveitavel());
    }

    #[test]
    fn subagente_termina_depois_do_turno_e_o_aviso_volta_para_a_conversa() {
        let p = Painel::new();
        p.turno_comecou(1, T);
        p.aplicar(1, &start("tA", None), T);
        p.aplicar(
            1,
            &AgentEvent::Result {
                ok: true,
                summary: "ok".into(),
                cost: None,
            },
            T + 1,
        );
        assert!(p.conclusao_avisada(1, "tA", T + 5));
        p.aplicar(1, &fim("tA", true), T + 6);

        let c = p.conversa(1).unwrap();
        assert_eq!(
            c.tarefa("tA").unwrap().status,
            BackgroundTaskState::Succeeded
        );
        assert_eq!(c.tarefa("tA").unwrap().finished_at, Some(T + 6));
        // O turno de origem não reabriu nem mudou.
        assert_eq!(c.turno, TurnState::Completed);
    }

    #[test]
    fn subagente_falha_depois_do_turno_sem_mexer_no_turno() {
        let p = Painel::new();
        p.turno_comecou(1, T);
        p.aplicar(1, &start("tA", None), T);
        p.aplicar(
            1,
            &AgentEvent::Result {
                ok: true,
                summary: "ok".into(),
                cost: None,
            },
            T + 1,
        );
        p.aplicar(1, &fim("tA", false), T + 2);

        let c = p.conversa(1).unwrap();
        assert_eq!(c.tarefa("tA").unwrap().status, BackgroundTaskState::Failed);
        assert_eq!(c.turno, TurnState::Completed);
    }

    /// Regra 6: um `tool_result` sozinho não encerra subagente nenhum.
    #[test]
    fn tool_result_nao_conclui_subagente() {
        let p = Painel::new();
        p.aplicar(1, &start("tA", None), T);
        let res = AgentEvent::ToolResult {
            ok: true,
            output: "ponteiro para o relatório".into(),
        };
        p.aplicar(1, &res.clone().scoped(Some("tA")), T + 1);
        p.aplicar(1, &res, T + 2);

        let c = p.conversa(1).unwrap();
        assert_eq!(c.tarefa("tA").unwrap().status, BackgroundTaskState::Running);
    }

    /// Regra 8: evento repetido ou atrasado não faz o estado terminal regredir.
    #[test]
    fn evento_atrasado_nao_ressuscita_tarefa() {
        let p = Painel::new();
        p.aplicar(1, &start("tA", None), T);
        p.aplicar(1, &fim("tA", true), T + 1);
        // Chegam fora de ordem, depois do fim.
        p.aplicar(1, &start("tA", None), T + 2);
        p.aplicar(
            1,
            &AgentEvent::SubagentProgress {
                id: "tA".into(),
                activity: "ainda".into(),
                tokens: None,
                tool_uses: None,
                duration_ms: None,
            },
            T + 3,
        );
        p.aplicar(1, &fim("tA", false), T + 4);

        let c = p.conversa(1).unwrap();
        let t = c.tarefa("tA").unwrap();
        assert_eq!(t.status, BackgroundTaskState::Succeeded);
        assert_eq!(t.finished_at, Some(T + 1));
        assert_eq!(c.tarefas.len(), 1);
    }

    #[test]
    fn host_que_cai_interrompe_sem_inventar_conclusao() {
        let p = Painel::new();
        p.turno_comecou(1, T);
        p.aplicar(1, &start("tA", None), T);
        p.host_caiu(1, "processo morreu", T + 1);

        let c = p.conversa(1).unwrap();
        assert_eq!(c.host, SessionHostState::Crashed);
        assert_eq!(c.turno, TurnState::Interrupted);
        let t = c.tarefa("tA").unwrap();
        assert_eq!(t.status, BackgroundTaskState::Unknown);
        assert_eq!(t.motivo, "processo morreu");
    }

    /// Regra 10: o que não foi encontrado vivo fica desconhecido, não concluído.
    #[test]
    fn reconciliar_nao_inventa_sucesso() {
        let p = Painel::new();
        p.aplicar(1, &start("tA", None), T);
        p.aplicar(1, &start("tB", None), T);
        let n = p.reconciliar(1, &["tB".to_string()], T + 100);

        assert_eq!(n, 1);
        let c = p.conversa(1).unwrap();
        assert_eq!(c.tarefa("tA").unwrap().status, BackgroundTaskState::Unknown);
        assert_eq!(c.tarefa("tB").unwrap().status, BackgroundTaskState::Running);
        assert_eq!(c.host, SessionHostState::Unknown);
    }

    #[test]
    fn reconciliar_sem_nada_vivo_para_o_host() {
        let p = Painel::new();
        p.aplicar(1, &start("tA", None), T);
        p.aplicar(1, &fim("tA", true), T + 1);
        assert_eq!(p.reconciliar(1, &[], T + 100), 0);
        assert_eq!(p.conversa(1).unwrap().host, SessionHostState::Stopped);
    }

    /// Regra 1 e 2: cada conversa tem a sua árvore, e um evento não cruza.
    #[test]
    fn duas_conversas_nao_se_misturam() {
        let p = Painel::new();
        p.aplicar(1, &start("tA", None), T);
        p.aplicar(2, &start("tA", None), T);
        p.aplicar(2, &fim("tA", false), T + 1);

        assert_eq!(
            p.conversa(1).unwrap().tarefa("tA").unwrap().status,
            BackgroundTaskState::Running
        );
        assert_eq!(
            p.conversa(2).unwrap().tarefa("tA").unwrap().status,
            BackgroundTaskState::Failed
        );
        assert_eq!(
            p.conversa(1).unwrap().tarefa("tA").unwrap().conversa,
            Some(1)
        );
    }

    #[test]
    fn arvore_herda_a_raiz_do_pai() {
        let p = Painel::new();
        p.aplicar(1, &start("raiz", None), T);
        p.aplicar(1, &start("filho", Some("raiz")), T + 1);
        p.aplicar(1, &start("neto", Some("filho")), T + 2);

        let c = p.conversa(1).unwrap();
        for id in ["raiz", "filho", "neto"] {
            assert_eq!(c.tarefa(id).unwrap().root_task_id, "raiz", "{id}");
        }
        assert_eq!(
            c.tarefa("neto").unwrap().parent_task_id.as_deref(),
            Some("filho")
        );
    }

    /// Regra 1: o fim do pai não encerra os filhos.
    #[test]
    fn fim_do_pai_nao_encerra_os_filhos() {
        let p = Painel::new();
        p.aplicar(1, &start("pai", None), T);
        p.aplicar(1, &start("filho", Some("pai")), T + 1);
        p.aplicar(1, &fim("pai", true), T + 2);

        let c = p.conversa(1).unwrap();
        assert_eq!(
            c.tarefa("filho").unwrap().status,
            BackgroundTaskState::Running
        );
        assert_eq!(c.ativas().len(), 1);
    }

    #[test]
    fn permissao_de_subagente_volta_a_correr() {
        let p = Painel::new();
        p.aplicar(1, &start("tA", None), T);
        p.permissao(1, Some("tA"), true, T + 1);
        assert_eq!(
            p.conversa(1).unwrap().tarefa("tA").unwrap().status,
            BackgroundTaskState::WaitingPermission
        );
        // Qualquer evento do subagente depois da resposta já o tira da espera.
        p.aplicar(
            1,
            &AgentEvent::Text("seguindo".into()).scoped(Some("tA")),
            T + 2,
        );
        assert_eq!(
            p.conversa(1).unwrap().tarefa("tA").unwrap().status,
            BackgroundTaskState::Running
        );
    }

    #[test]
    fn cancelar_turno_nao_cancela_os_subagentes() {
        let p = Painel::new();
        p.turno_comecou(1, T);
        p.aplicar(1, &start("tA", None), T);
        p.cancelamento_pedido(1);
        assert_eq!(p.conversa(1).unwrap().turno, TurnState::CancelRequested);
        p.turno_terminou(1, TurnState::Cancelled, T + 5);

        let c = p.conversa(1).unwrap();
        assert_eq!(c.turno, TurnState::Cancelled);
        // A cascata é decisão de quem chama; aqui o subagente segue vivo.
        assert_eq!(c.tarefa("tA").unwrap().status, BackgroundTaskState::Running);
        // A CLI confirmou a interrupção: o host continua reaproveitável.
        assert!(c.host.reaproveitavel());
    }

    #[test]
    fn contagem_da_cli_nao_encerra_tarefa() {
        let p = Painel::new();
        p.aplicar(1, &start("tA", None), T);
        p.aplicar(1, &AgentEvent::BackgroundTasks { live: 0 }, T + 1);

        let c = p.conversa(1).unwrap();
        assert_eq!(c.listadas, 0);
        assert_eq!(c.tarefa("tA").unwrap().status, BackgroundTaskState::Running);
    }

    #[test]
    fn turno_novo_nao_trava_no_terminal_do_anterior() {
        let p = Painel::new();
        p.turno_comecou(1, T);
        p.aplicar(
            1,
            &AgentEvent::Result {
                ok: true,
                summary: String::new(),
                cost: None,
            },
            T,
        );
        assert_eq!(p.conversa(1).unwrap().turno, TurnState::Completed);
        p.turno_pedido(1);
        assert_eq!(p.conversa(1).unwrap().turno, TurnState::Queued);
        // O host estava ocioso: não precisa subir de novo.
        assert_eq!(p.conversa(1).unwrap().host, SessionHostState::Idle);
    }

    #[test]
    fn sessao_marca_o_host_pronto_e_vincula_as_tarefas() {
        let p = Painel::new();
        p.aplicar(1, &start("tA", None), T);
        p.aplicar(1, &AgentEvent::Session("sess-1".into()), T + 1);
        assert_eq!(
            p.conversa(1)
                .unwrap()
                .tarefa("tA")
                .unwrap()
                .session_id
                .as_deref(),
            Some("sess-1")
        );
    }

    #[test]
    fn esquecer_apaga_a_conversa() {
        let p = Painel::new();
        p.aplicar(1, &start("tA", None), T);
        p.esquecer(1);
        assert!(p.conversa(1).is_none());
    }

    /// O que terminou volta como terminou, com a árvore e os números inteiros.
    #[test]
    fn o_que_terminou_volta_igual_depois_de_reabrir() {
        let db = std::sync::Arc::new(crate::db::Db::open_in_memory().unwrap());
        let p = Painel::com_banco(Some(db.clone()));
        p.aplicar(7, &start("pai", None), T);
        p.aplicar(7, &start("filho", Some("pai")), T + 1);
        p.aplicar(
            7,
            &AgentEvent::SubagentStats {
                id: "filho".into(),
                model: None,
                duration_ms: Some(900),
                tokens: Some(12),
                tool_uses: Some(3),
            },
            T + 2,
        );
        p.aplicar(7, &fim("filho", false), T + 3);
        p.aplicar(7, &fim("pai", true), T + 4);

        // Outro app, outro painel, mesmo banco.
        let p2 = Painel::com_banco(Some(db.clone()));
        assert_eq!(p2.carregar(db.list_background_tasks().unwrap(), T + 100), 2);
        let c = p2.conversa(7).unwrap();
        assert_eq!(
            c.tarefa("pai").unwrap().status,
            BackgroundTaskState::Succeeded
        );
        let f = c.tarefa("filho").unwrap();
        assert_eq!(f.status, BackgroundTaskState::Failed);
        assert_eq!(f.finished_at, Some(T + 3));
        assert_eq!(f.root_task_id, "pai");
        assert_eq!(f.parent_task_id.as_deref(), Some("pai"));
        assert_eq!(f.summary, "trabalho filho");
        assert_eq!(f.metadata["tokens"], 12);
        assert_eq!(f.conversa, Some(7));
    }

    /// Regra 10, agora com banco: o que estava ativo não volta ativo. O
    /// processo morreu com o app, e ninguém viu como.
    #[test]
    fn o_que_estava_vivo_volta_desconhecido_e_nao_concluido() {
        let db = std::sync::Arc::new(crate::db::Db::open_in_memory().unwrap());
        let p = Painel::com_banco(Some(db.clone()));
        p.aplicar(7, &start("tA", None), T);
        p.aplicar(7, &AgentEvent::SubagentDetached { id: "tA".into() }, T + 1);

        let p2 = Painel::com_banco(Some(db.clone()));
        p2.carregar(db.list_background_tasks().unwrap(), T + 100);
        let t = p2.conversa(7).unwrap().tarefa("tA").unwrap().clone();
        assert_eq!(t.status, BackgroundTaskState::Unknown);
        assert!(!t.solto);
        assert_eq!(t.finished_at, Some(T + 100));
        assert!(t.motivo.contains("app fechado"));

        // E a correção foi gravada: reabrir de novo não reabre a dúvida.
        let p3 = Painel::com_banco(Some(db.clone()));
        p3.carregar(db.list_background_tasks().unwrap(), T + 200);
        let t = p3.conversa(7).unwrap().tarefa("tA").unwrap().clone();
        assert_eq!(
            t.finished_at,
            Some(T + 100),
            "a segunda abertura não recarimba"
        );
    }

    /// A janela curta de histórico do 4.6 corta por fim, não por idade: o que
    /// ainda está ativo fica, por mais velho que seja.
    #[test]
    fn limpeza_so_tira_o_que_terminou() {
        let db = std::sync::Arc::new(crate::db::Db::open_in_memory().unwrap());
        let p = Painel::com_banco(Some(db.clone()));
        p.aplicar(7, &start("velho", None), T);
        p.aplicar(7, &fim("velho", true), T + 1);
        p.aplicar(7, &start("vivo", None), T);

        assert_eq!(db.prune_background_tasks(T as i64 + 50).unwrap(), 1);
        let resto = db.list_background_tasks().unwrap();
        assert_eq!(resto.len(), 1);
        assert_eq!(resto[0].id, "vivo");
    }

    fn avulsa(id: &str, kind: Tipo) -> BackgroundTask {
        BackgroundTask::nova(id, None, kind, Origem::Argus, T)
    }

    /// Servidor, rotina e sincronia não têm conversa, e não podem ser
    /// empurrados para dentro de uma: quem os agrupa é o projeto.
    #[test]
    fn trabalho_sem_conversa_vive_no_escopo_avulso() {
        let p = Painel::new();
        assert!(p.registrar(
            avulsa("servidor:1", Tipo::Servidor)
                .no_projeto("D:/p")
                .no_processo(4242)
        ));
        assert!(p.registrar(avulsa("rotina:9:100", Tipo::Rotina)));

        let av = p.avulsas();
        assert_eq!(av.len(), 2);
        assert!(av
            .iter()
            .all(|t| t.conversa.is_none() && t.status == BackgroundTaskState::Running));
        assert_eq!(av[0].project.as_deref(), Some("D:/p"));
        // E não aparecem em conversa nenhuma.
        assert!(p.conversa(1).is_none());
    }

    /// Registrar duas vezes o mesmo id não reinicia o que está andando.
    #[test]
    fn comeco_repetido_nao_reinicia_trabalho_em_curso() {
        let p = Painel::new();
        assert!(p.registrar(avulsa("servidor:1", Tipo::Servidor)));
        p.mudar(
            None,
            "servidor:1",
            BackgroundTaskState::WaitingChildProcess,
            "",
            T + 5,
        );
        assert!(!p.registrar(avulsa("servidor:1", Tipo::Servidor)));
        assert_eq!(
            p.tarefa(None, "servidor:1").unwrap().status,
            BackgroundTaskState::WaitingChildProcess
        );
    }

    /// Derrubar um servidor fecha a linha dele pelo PID, que é o que quem
    /// derruba tem em mãos — e só a dele.
    #[test]
    fn encerrar_por_processo_pega_so_o_dono_do_pid() {
        let p = Painel::new();
        p.registrar(avulsa("servidor:a", Tipo::Servidor).no_processo(10));
        p.registrar(avulsa("servidor:b", Tipo::Servidor).no_processo(20));

        assert_eq!(
            p.encerrar_processo(10, BackgroundTaskState::Cancelled, "derrubado", T + 1),
            1
        );
        assert_eq!(
            p.tarefa(None, "servidor:a").unwrap().status,
            BackgroundTaskState::Cancelled
        );
        assert_eq!(p.tarefa(None, "servidor:a").unwrap().motivo, "derrubado");
        assert_eq!(
            p.tarefa(None, "servidor:b").unwrap().status,
            BackgroundTaskState::Running
        );
        // Processo que não era do Argus: nada a fechar, e nenhum erro.
        assert_eq!(
            p.encerrar_processo(999, BackgroundTaskState::Cancelled, "", T + 2),
            0
        );
    }

    /// Rotina e sincronia vivem pela conversa que abriram, e com o mesmo
    /// veredito dela.
    #[test]
    fn trabalho_que_abriu_conversa_fecha_com_ela() {
        let p = Painel::new();
        p.registrar(
            avulsa("rotina:9:100", Tipo::Rotina).com_metadata(serde_json::json!({ "conversa": 5 })),
        );
        p.registrar(
            avulsa("sincronia:1", Tipo::Sincronia)
                .com_metadata(serde_json::json!({ "conversa": 6 })),
        );
        p.registrar(avulsa("servidor:1", Tipo::Servidor));

        assert_eq!(
            p.conversa_terminou(5, BackgroundTaskState::Failed, "deu ruim", T + 10),
            1
        );
        assert_eq!(
            p.tarefa(None, "rotina:9:100").unwrap().status,
            BackgroundTaskState::Failed
        );
        assert_eq!(p.tarefa(None, "rotina:9:100").unwrap().motivo, "deu ruim");
        // A da outra conversa e a que não tem conversa não são tocadas.
        assert_eq!(
            p.tarefa(None, "sincronia:1").unwrap().status,
            BackgroundTaskState::Running
        );
        assert_eq!(
            p.tarefa(None, "servidor:1").unwrap().status,
            BackgroundTaskState::Running
        );
        // Repetir o fim não mexe mais em nada.
        assert_eq!(
            p.conversa_terminou(5, BackgroundTaskState::Succeeded, "", T + 20),
            0
        );
    }

    /// O trabalho avulso também volta do banco, e também não volta vivo.
    #[test]
    fn trabalho_avulso_atravessa_o_reinicio() {
        let db = std::sync::Arc::new(crate::db::Db::open_in_memory().unwrap());
        let p = Painel::com_banco(Some(db.clone()));
        p.registrar(avulsa("execucao:100:1", Tipo::Shell).no_projeto("D:/p"));
        p.registrar(avulsa("execucao:100:2", Tipo::Shell).no_projeto("D:/p"));
        p.mudar(
            None,
            "execucao:100:1",
            BackgroundTaskState::Succeeded,
            "",
            T + 1,
        );

        let p2 = Painel::com_banco(Some(db.clone()));
        p2.carregar(db.list_background_tasks().unwrap(), T + 100);
        let av = p2.avulsas();
        assert_eq!(av.len(), 2);
        assert_eq!(
            p2.tarefa(None, "execucao:100:1").unwrap().status,
            BackgroundTaskState::Succeeded
        );
        let viva = p2.tarefa(None, "execucao:100:2").unwrap();
        assert_eq!(viva.status, BackgroundTaskState::Unknown);
        assert_eq!(
            viva.project.as_deref(),
            Some("D:/p"),
            "o projeto é quem agrupa o avulso"
        );
        assert!(viva.conversa.is_none());
    }

    /// O turno é a raiz da árvore: o subagente que nasce do agente principal
    /// pendura nele, e é assim que a tela mostra uma tarefa agrupada (4.5).
    #[test]
    fn o_turno_e_a_raiz_da_arvore_da_conversa() {
        let p = Painel::new();
        p.turno_comecou(1, T);
        p.aplicar(1, &start("tA", None), T + 1);
        p.aplicar(1, &start("tB", Some("tA")), T + 2);

        let c = p.conversa(1).unwrap();
        let raiz = c.turno_id.clone().expect("o turno entra como trabalho");
        assert_eq!(c.tarefa(&raiz).unwrap().kind, Tipo::Turno);
        for id in ["tA", "tB"] {
            assert_eq!(c.tarefa(id).unwrap().root_task_id, raiz, "{id}");
        }
        assert_eq!(
            c.tarefa("tA").unwrap().parent_task_id.as_deref(),
            Some(raiz.as_str())
        );
        assert_eq!(
            c.tarefa("tB").unwrap().parent_task_id.as_deref(),
            Some("tA")
        );

        // O turno fecha; o subagente vivo não.
        p.turno_terminou(1, TurnState::Completed, T + 3);
        let c = p.conversa(1).unwrap();
        assert_eq!(
            c.tarefa(&raiz).unwrap().status,
            BackgroundTaskState::Succeeded
        );
        assert_eq!(c.tarefa("tA").unwrap().status, BackgroundTaskState::Running);
    }

    /// Pergunta que segura o turno: ele espera, e volta a correr quando é
    /// respondida. Isto não é falha nem fim.
    #[test]
    fn turno_que_espera_resposta_nao_e_falha() {
        let p = Painel::new();
        p.turno_comecou(1, T);
        p.permissao(1, None, true, T + 1);
        assert_eq!(p.conversa(1).unwrap().turno, TurnState::WaitingPermission);
        assert!(!p.conversa(1).unwrap().turno.terminal());
        p.permissao(1, None, false, T + 2);
        assert_eq!(p.conversa(1).unwrap().turno, TurnState::Running);
    }

    /// Comando que devolve deixando processo vivo fica esperando o filho, e só
    /// depois termina — sem passar por "concluído" no caminho.
    #[test]
    fn comando_com_filho_vivo_espera_antes_de_terminar() {
        let p = Painel::new();
        p.registrar(avulsa("execucao:1:1", Tipo::Shell).no_processo(77));
        p.mudar(
            None,
            "execucao:1:1",
            BackgroundTaskState::WaitingChildProcess,
            "",
            T + 1,
        );

        let t = p.tarefa(None, "execucao:1:1").unwrap();
        assert_eq!(t.status, BackgroundTaskState::WaitingChildProcess);
        assert!(t.status.ativa(), "ainda é trabalho em andamento");
        assert!(t.finished_at.is_none());

        p.mudar(
            None,
            "execucao:1:1",
            BackgroundTaskState::Unknown,
            "o último processo saiu",
            T + 9,
        );
        let t = p.tarefa(None, "execucao:1:1").unwrap();
        assert_eq!(t.status, BackgroundTaskState::Unknown);
        assert_eq!(t.finished_at, Some(T + 9));
    }

    #[test]
    fn nomes_dos_estados_batem_com_a_especificacao() {
        assert_eq!(
            BackgroundTaskState::WaitingChildProcess.as_str(),
            "waiting_child_process"
        );
        assert_eq!(
            BackgroundTaskState::CompletionNotified.as_str(),
            "completion_notified"
        );
        assert_eq!(TurnState::CancelRequested.as_str(), "cancel_requested");
        assert_eq!(SessionHostState::Crashed.as_str(), "crashed");
        assert_eq!(Origem::Celular.as_str(), "mobile");
        assert_eq!(Tipo::Turno.as_str(), "agent_turn");
    }
}
