//! Trilha de auditoria: quem fez o quê, onde, quando, por qual origem, com qual
//! resultado e sob qual autorização.
//!
//! Mora na tabela `audit` do mesmo banco do orquestrador, numa conexão própria
//! guardada aqui. É conexão separada de propósito: o `Db` do orquestrador vive
//! dentro dele e não chega aos comandos de servidores, remoto e configuração,
//! que também precisam registrar. O SQLite está em WAL, então duas conexões no
//! mesmo arquivo não disputam leitura.
//!
//! **Só insere.** Não existe `update` nem `delete` nesta API, e a interface não
//! oferece edição. Isso não é imutabilidade criptográfica: quem tiver o arquivo
//! na mão e refizer a cadeia de hash passa pela verificação. O encadeamento
//! pega alteração feita por fora (um `UPDATE` solto, uma linha arrancada), que é
//! o que a verificação promete — nada além disso.
//!
//! **Nada de segredo em `details`.** [`Event::detail`] é a única porta de
//! entrada e passa por [`redact`]: chave com cara de credencial vira
//! `[removido]`, texto longo é cortado e o JSON inteiro tem teto. Mesmo assim a
//! regra para quem chama continua sendo registrar metadado, não conteúdo.
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// Versão do formato do evento. Sobe quando um campo muda de sentido.
pub const SCHEMA_VERSION: i64 = 1;

/// Hash do evento zero: a cadeia precisa de um começo fixo.
const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Teto de um texto dentro de `details`, em caracteres.
const DETAIL_TEXT_MAX: usize = 512;
/// Teto do `details` inteiro, em bytes do JSON.
const DETAILS_MAX: usize = 4096;
/// Profundidade máxima que a redação percorre.
const DETAIL_DEPTH: usize = 4;
/// Página padrão da listagem.
pub const PAGE_DEFAULT: usize = 100;
/// Teto de uma página, para a exportação não puxar o banco inteiro de uma vez.
pub const PAGE_MAX: usize = 1000;

/// Quem agiu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActorType {
    /// A pessoa, por um clique ou um comando na interface.
    User,
    /// Um agente de IA, principal ou subagente.
    Agent,
    /// O próprio Argus, sem ninguém pedindo (rotina, vigia, limpeza).
    System,
    /// Um aparelho pareado.
    Device,
}

impl ActorType {
    pub fn as_str(self) -> &'static str {
        match self {
            ActorType::User => "user",
            ActorType::Agent => "agent",
            ActorType::System => "system",
            ActorType::Device => "device",
        }
    }
}

/// De onde veio a ação.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// Janela do Argus.
    Desktop,
    /// App ou navegador do celular pela web app.
    Mobile,
    /// CLI de um provedor de agente.
    Cli,
    /// Servidor remoto (Tailscale Funnel, rede local).
    Remote,
    /// Um módulo do próprio Argus (rotinas, auto-work, vigia).
    Module,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::Desktop => "desktop",
            Origin::Mobile => "mobile",
            Origin::Cli => "cli",
            Origin::Remote => "remote",
            Origin::Module => "module",
        }
    }
}

/// O que a política decidiu. `NotApplicable` = a ação não passa por autorização.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allowed,
    Denied,
    NotApplicable,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Allowed => "allowed",
            Decision::Denied => "denied",
            Decision::NotApplicable => "not_applicable",
        }
    }
}

/// Como a ação terminou.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Success,
    Failure,
    Partial,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Success => "success",
            Outcome::Failure => "failure",
            Outcome::Partial => "partial",
        }
    }
}

/// Evento pronto para gravar. Monte com [`Event::new`] e os `with_*`.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub occurred_at: i64,
    pub actor_type: ActorType,
    pub actor_id: Option<String>,
    pub action: String,
    pub resource_type: Option<String>,
    pub resource_id: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<i64>,
    pub origin: Origin,
    pub decision: Decision,
    pub result: Outcome,
    pub correlation_id: Option<String>,
    pub details: serde_json::Map<String, serde_json::Value>,
}

/// Ator de quem não informa um: a pessoa é "eu" (o Argus tem um usuário só) e
/// o sistema é o módulo de onde veio. Agente e aparelho sempre dizem quem são.
/// Sem isto, 91 de 260 eventos da auditoria de 09/12/2026 saíam `user:?` e
/// `system:?`.
fn ator_padrao(t: ActorType, o: Origin) -> Option<&'static str> {
    match t {
        ActorType::User => Some("eu"),
        ActorType::System => Some(match o {
            Origin::Module => "modulo",
            _ => "argus",
        }),
        ActorType::Agent | ActorType::Device => None,
    }
}

impl Event {
    /// Evento mínimo: ator, origem e ação. O resto tem padrão seguro
    /// (`not_applicable` + `success`), que é o caso da maioria das ações.
    pub fn new(actor_type: ActorType, origin: Origin, action: impl Into<String>) -> Self {
        Self {
            occurred_at: crate::db::now(),
            actor_type,
            actor_id: ator_padrao(actor_type, origin).map(str::to_string),
            action: action.into(),
            resource_type: None,
            resource_id: None,
            project_id: None,
            session_id: None,
            task_id: None,
            origin,
            decision: Decision::NotApplicable,
            result: Outcome::Success,
            correlation_id: None,
            details: serde_json::Map::new(),
        }
    }

    pub fn actor(mut self, id: impl Into<String>) -> Self {
        self.actor_id = Some(id.into());
        self
    }

    pub fn resource(mut self, kind: impl Into<String>, id: impl Into<String>) -> Self {
        self.resource_type = Some(kind.into());
        self.resource_id = Some(id.into());
        self
    }

    pub fn project(mut self, p: impl Into<String>) -> Self {
        self.project_id = Some(p.into());
        self
    }

    pub fn session(mut self, s: impl Into<String>) -> Self {
        self.session_id = Some(s.into());
        self
    }

    /// Liga o evento à conversa. O `correlation_id` vira `task:<id>` quando
    /// ninguém pôs um: sem isso os eventos de uma mesma conversa só se achariam
    /// pelo `task_id`, e a busca por correlação do 7.4 não devolveria nada.
    pub fn task(mut self, id: i64) -> Self {
        self.task_id = Some(id);
        if self.correlation_id.is_none() {
            self.correlation_id = Some(format!("task:{id}"));
        }
        self
    }

    pub fn decision(mut self, d: Decision) -> Self {
        self.decision = d;
        self
    }

    pub fn result(mut self, r: Outcome) -> Self {
        self.result = r;
        self
    }

    /// `Ok` → sucesso; `Err` → falha, com a mensagem em `details.erro`.
    pub fn outcome_of<T, E: std::fmt::Display>(self, r: &Result<T, E>) -> Self {
        match r {
            Ok(_) => self.result(Outcome::Success),
            Err(e) => self.result(Outcome::Failure).detail("erro", e.to_string()),
        }
    }

    pub fn correlation(mut self, c: impl Into<String>) -> Self {
        self.correlation_id = Some(c.into());
        self
    }

    /// Metadado do evento. Passa pela redação na gravação, não aqui: assim o
    /// mesmo `Event` montado num teste pode ser conferido antes e depois.
    pub fn detail(mut self, key: &str, value: impl Into<serde_json::Value>) -> Self {
        self.details.insert(key.to_string(), value.into());
        self
    }

    pub fn at(mut self, secs: i64) -> Self {
        self.occurred_at = secs;
        self
    }
}

/// Linha lida de volta. `seq` é o rowid: é por ele que a cadeia e a paginação
/// andam, porque dois eventos podem cair no mesmo segundo.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Record {
    pub seq: i64,
    pub event_id: String,
    pub occurred_at: i64,
    pub actor_type: String,
    pub actor_id: Option<String>,
    pub action: String,
    pub resource_type: Option<String>,
    pub resource_id: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<i64>,
    pub origin: String,
    pub decision: String,
    pub result: String,
    pub correlation_id: Option<String>,
    /// JSON já redigido, como foi gravado.
    pub details: serde_json::Value,
    pub schema_version: i64,
    pub prev_hash: String,
    pub hash: String,
}

/// Filtros do 7.4. Campo vazio = sem filtro.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Filter {
    /// Começo do período (segundos, inclusivo).
    pub from: Option<i64>,
    /// Fim do período (segundos, inclusivo).
    pub to: Option<i64>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<i64>,
    pub actor_type: Option<String>,
    pub origin: Option<String>,
    pub action: Option<String>,
    pub decision: Option<String>,
    pub result: Option<String>,
    pub correlation_id: Option<String>,
    /// Busca livre: id do evento, da correlação, ação, recurso e `details`.
    pub q: Option<String>,
    /// Devolve só o que vier antes deste `seq` (paginação).
    pub before: Option<i64>,
    pub limit: Option<usize>,
}

/// Página de resultados. `next` = `before` da próxima chamada; `None` = acabou.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page {
    pub rows: Vec<Record>,
    pub next: Option<i64>,
    /// Total que casa com o filtro, ignorando `before` e `limit`.
    pub total: i64,
}

/// Resultado da verificação da cadeia.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Integrity {
    /// Quantos eventos foram conferidos.
    pub checked: i64,
    /// `seq` do primeiro evento que não bate; `None` = cadeia inteira íntegra.
    pub broken_at: Option<i64>,
    /// O que não bateu, em português, para a interface mostrar direto.
    pub problem: Option<String>,
}

impl Integrity {
    pub fn ok(&self) -> bool {
        self.broken_at.is_none()
    }
}

/// Valores distintos para montar os filtros sem adivinhar.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Facets {
    pub actions: Vec<String>,
    pub origins: Vec<String>,
    pub actor_types: Vec<String>,
    pub projects: Vec<String>,
}

/// Troca por `[removido]` o valor de chave com cara de credencial.
fn secret_key(k: &str) -> bool {
    let k = k.to_ascii_lowercase();
    [
        "token", "senha", "password", "passwd", "secret", "segredo", "authorization", "auth",
        "cookie", "credential", "credencial", "apikey", "api_key", "bearer", "private_key",
        "chave", "certificate", "certificado", "session_key", "access_key",
    ]
    .iter()
    .any(|n| k.contains(n))
}

fn cut(s: &str) -> serde_json::Value {
    if s.chars().count() <= DETAIL_TEXT_MAX {
        return serde_json::Value::String(s.to_string());
    }
    let keep: String = s.chars().take(DETAIL_TEXT_MAX).collect();
    serde_json::Value::String(format!("{keep}… (+{} caracteres)", s.chars().count() - DETAIL_TEXT_MAX))
}

fn redact_value(v: &serde_json::Value, depth: usize) -> serde_json::Value {
    match v {
        serde_json::Value::String(s) => cut(s),
        serde_json::Value::Array(a) if depth < DETAIL_DEPTH => {
            serde_json::Value::Array(a.iter().map(|x| redact_value(x, depth + 1)).collect())
        }
        serde_json::Value::Object(o) if depth < DETAIL_DEPTH => {
            serde_json::Value::Object(redact_map(o, depth + 1))
        }
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => {
            serde_json::Value::String("[aninhado demais]".into())
        }
        other => other.clone(),
    }
}

fn redact_map(
    m: &serde_json::Map<String, serde_json::Value>,
    depth: usize,
) -> serde_json::Map<String, serde_json::Value> {
    m.iter()
        .map(|(k, v)| {
            let v = if secret_key(k) {
                serde_json::Value::String("[removido]".into())
            } else {
                redact_value(v, depth)
            };
            (k.clone(), v)
        })
        .collect()
}

/// Aplica a redação e o teto de tamanho. Público para o teste e para quem
/// quiser conferir antes de gravar.
pub fn redact(details: &serde_json::Map<String, serde_json::Value>) -> serde_json::Value {
    let mut out = redact_map(details, 0);
    // Teto do JSON inteiro: joga fora as chaves mais pesadas até caber, em
    // ordem estável, e deixa dito que cortou — um `details` mudo seria pior.
    let mut dropped: Vec<String> = Vec::new();
    while serde_json::to_string(&out).map(|s| s.len()).unwrap_or(0) > DETAILS_MAX {
        let heaviest = out
            .iter()
            .filter(|(k, _)| *k != "cortado")
            .max_by_key(|(k, v)| (serde_json::to_string(v).map(|s| s.len()).unwrap_or(0), k.len()))
            .map(|(k, _)| k.clone());
        match heaviest {
            Some(k) => {
                out.remove(&k);
                dropped.push(k);
            }
            None => break,
        }
        out.insert(
            "cortado".into(),
            serde_json::Value::String(format!("campos removidos por tamanho: {}", dropped.join(", "))),
        );
    }
    serde_json::Value::Object(out)
}

/// Id do evento no formato UUID v4 (aleatório). Não há crate de uuid no
/// projeto, e 128 bits de `rand` servem: o id só precisa ser único.
fn new_event_id() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Campo opcional vira string vazia na cadeia. O separador é `\u{1f}` (unit
/// separator) para que nenhum conteúdo consiga imitar a borda de um campo.
fn chain_hash(prev: &str, seq: i64, e: &Record) -> String {
    let mut h = Sha256::new();
    let o = |v: &Option<String>| v.clone().unwrap_or_default();
    let fields = [
        prev.to_string(),
        seq.to_string(),
        e.event_id.clone(),
        e.occurred_at.to_string(),
        e.actor_type.clone(),
        o(&e.actor_id),
        e.action.clone(),
        o(&e.resource_type),
        o(&e.resource_id),
        o(&e.project_id),
        o(&e.session_id),
        e.task_id.map(|v| v.to_string()).unwrap_or_default(),
        e.origin.clone(),
        e.decision.clone(),
        e.result.clone(),
        o(&e.correlation_id),
        serde_json::to_string(&e.details).unwrap_or_default(),
        e.schema_version.to_string(),
    ];
    h.update(fields.join("\u{1f}").as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A trilha. Uma conexão, protegida por Mutex, como o `Db`.
pub struct Trail {
    conn: Mutex<Connection>,
}

impl Trail {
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
             CREATE TABLE IF NOT EXISTS audit(
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                event_id TEXT NOT NULL UNIQUE,
                occurred_at INTEGER NOT NULL,
                actor_type TEXT NOT NULL,
                actor_id TEXT,
                action TEXT NOT NULL,
                resource_type TEXT,
                resource_id TEXT,
                project_id TEXT,
                session_id TEXT,
                task_id INTEGER,
                origin TEXT NOT NULL,
                decision TEXT NOT NULL,
                result TEXT NOT NULL,
                correlation_id TEXT,
                details TEXT NOT NULL,
                schema_version INTEGER NOT NULL,
                prev_hash TEXT NOT NULL,
                hash TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS idx_audit_time ON audit(occurred_at);
             CREATE INDEX IF NOT EXISTS idx_audit_corr ON audit(correlation_id);
             CREATE INDEX IF NOT EXISTS idx_audit_task ON audit(task_id);
             CREATE INDEX IF NOT EXISTS idx_audit_action ON audit(action);
             CREATE TABLE IF NOT EXISTS audit_anchor(
                id INTEGER PRIMARY KEY CHECK (id = 1),
                seq INTEGER NOT NULL,
                prev_hash TEXT NOT NULL,
                cut_at INTEGER NOT NULL,
                removed INTEGER NOT NULL,
                archive TEXT NOT NULL);",
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Grava o evento e devolve a linha como ficou (com `seq`, hash e `details`
    /// já redigido). A transação pega o último hash e insere junto: dois
    /// gravadores concorrentes não podem partir do mesmo elo.
    pub fn record(&self, e: Event) -> rusqlite::Result<Record> {
        let mut c = self.c();
        let tx = c.transaction()?;
        let (last_seq, prev_hash): (i64, String) = tx
            .query_row("SELECT seq, hash FROM audit ORDER BY seq DESC LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?
            // Banco vazio depois de uma retenção: a numeração e a cadeia
            // continuam de onde a âncora parou, não do zero.
            .or(tx
                .query_row("SELECT seq - 1, prev_hash FROM audit_anchor WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?)
            .unwrap_or((0, GENESIS.to_string()));
        let seq = last_seq + 1;
        let mut rec = Record {
            seq,
            event_id: new_event_id(),
            occurred_at: e.occurred_at,
            actor_type: e.actor_type.as_str().into(),
            actor_id: e.actor_id,
            action: e.action,
            resource_type: e.resource_type,
            resource_id: e.resource_id,
            project_id: e.project_id,
            session_id: e.session_id,
            task_id: e.task_id,
            origin: e.origin.as_str().into(),
            decision: e.decision.as_str().into(),
            result: e.result.as_str().into(),
            correlation_id: e.correlation_id,
            details: redact(&e.details),
            schema_version: SCHEMA_VERSION,
            prev_hash: prev_hash.clone(),
            hash: String::new(),
        };
        rec.hash = chain_hash(&prev_hash, seq, &rec);
        tx.execute(
            "INSERT INTO audit(seq, event_id, occurred_at, actor_type, actor_id, action,
                resource_type, resource_id, project_id, session_id, task_id, origin,
                decision, result, correlation_id, details, schema_version, prev_hash, hash)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
            params![
                rec.seq,
                rec.event_id,
                rec.occurred_at,
                rec.actor_type,
                rec.actor_id,
                rec.action,
                rec.resource_type,
                rec.resource_id,
                rec.project_id,
                rec.session_id,
                rec.task_id,
                rec.origin,
                rec.decision,
                rec.result,
                rec.correlation_id,
                serde_json::to_string(&rec.details).unwrap_or_else(|_| "{}".into()),
                rec.schema_version,
                rec.prev_hash,
                rec.hash,
            ],
        )?;
        tx.commit()?;
        Ok(rec)
    }

    /// Lista do mais novo para o mais velho. Devolve `limit` linhas e o cursor.
    pub fn list(&self, f: &Filter) -> rusqlite::Result<Page> {
        let limit = f.limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
        let (mut where_sql, args) = build_where(f);
        let total: i64 = {
            let c = self.c();
            let sql = format!("SELECT COUNT(*) FROM audit{where_sql}");
            c.query_row(&sql, rusqlite::params_from_iter(args.iter()), |r| r.get(0))?
        };
        // O cursor entra depois da contagem: o total é do filtro, não da página.
        let mut args = args;
        if let Some(b) = f.before {
            where_sql = if where_sql.is_empty() {
                " WHERE seq < ?1".to_string()
            } else {
                format!("{where_sql} AND seq < ?{}", args.len() + 1)
            };
            args.push(rusqlite::types::Value::Integer(b));
        }
        let sql = format!(
            "SELECT seq, event_id, occurred_at, actor_type, actor_id, action, resource_type,
                    resource_id, project_id, session_id, task_id, origin, decision, result,
                    correlation_id, details, schema_version, prev_hash, hash
             FROM audit{where_sql} ORDER BY seq DESC LIMIT {}",
            limit + 1
        );
        let c = self.c();
        let mut st = c.prepare(&sql)?;
        let mut rows: Vec<Record> = st
            .query_map(rusqlite::params_from_iter(args.iter()), read_row)?
            .collect::<rusqlite::Result<_>>()?;
        // Puxou uma a mais só para saber se há próxima página.
        let next = if rows.len() > limit {
            rows.truncate(limit);
            rows.last().map(|r| r.seq)
        } else {
            None
        };
        Ok(Page { rows, next, total })
    }

    pub fn get(&self, seq: i64) -> rusqlite::Result<Option<Record>> {
        let c = self.c();
        c.query_row(
            "SELECT seq, event_id, occurred_at, actor_type, actor_id, action, resource_type,
                    resource_id, project_id, session_id, task_id, origin, decision, result,
                    correlation_id, details, schema_version, prev_hash, hash
             FROM audit WHERE seq=?1",
            [seq],
            read_row,
        )
        .optional()
    }

    /// Refaz a cadeia do começo e para no primeiro elo que não bate. Confere
    /// três coisas: o `prev_hash` gravado é o `hash` do anterior, o `hash`
    /// gravado é o dos campos como estão agora, e não falta `seq` no meio.
    pub fn verify(&self) -> rusqlite::Result<Integrity> {
        // Antes de pegar a conexão: `anchor` também a trava.
        let ancora = self.anchor()?;
        let c = self.c();
        let mut st = c.prepare(
            "SELECT seq, event_id, occurred_at, actor_type, actor_id, action, resource_type,
                    resource_id, project_id, session_id, task_id, origin, decision, result,
                    correlation_id, details, schema_version, prev_hash, hash
             FROM audit ORDER BY seq ASC",
        )?;
        // Depois de uma retenção a cadeia recomeça na âncora: o primeiro evento
        // que ficou aponta para o último que saiu (e foi para o arquivo).
        let mut prev = ancora.as_ref().map_or_else(|| GENESIS.to_string(), |a| a.prev_hash.clone());
        let mut expected_seq = ancora.as_ref().map_or(1, |a| a.seq);
        let mut checked = 0i64;
        for row in st.query_map([], read_row)? {
            let r = row?;
            if r.seq != expected_seq {
                return Ok(Integrity {
                    checked,
                    broken_at: Some(r.seq),
                    problem: Some(format!("falta o evento {expected_seq}: a numeração pula para {}", r.seq)),
                });
            }
            if r.prev_hash != prev {
                return Ok(Integrity {
                    checked,
                    broken_at: Some(r.seq),
                    problem: Some(format!("o elo {} não aponta para o evento anterior", r.seq)),
                });
            }
            if chain_hash(&prev, r.seq, &r) != r.hash {
                return Ok(Integrity {
                    checked,
                    broken_at: Some(r.seq),
                    problem: Some(format!("o evento {} foi alterado depois de gravado", r.seq)),
                });
            }
            prev = r.hash.clone();
            expected_seq += 1;
            checked += 1;
        }
        Ok(Integrity { checked, broken_at: None, problem: None })
    }

    /// Valores distintos para os seletores de filtro.
    pub fn facets(&self) -> rusqlite::Result<Facets> {
        let c = self.c();
        let col = |name: &str| -> rusqlite::Result<Vec<String>> {
            let sql = format!("SELECT DISTINCT {name} FROM audit WHERE {name} IS NOT NULL AND {name}<>'' ORDER BY {name}");
            let mut st = c.prepare(&sql)?;
            let v = st.query_map([], |r| r.get::<_, String>(0))?.collect();
            v
        };
        Ok(Facets {
            actions: col("action")?,
            origins: col("origin")?,
            actor_types: col("actor_type")?,
            projects: col("project_id")?,
        })
    }

    /// Âncora da última retenção, se houve alguma.
    pub fn anchor(&self) -> rusqlite::Result<Option<Anchor>> {
        self.c()
            .query_row("SELECT seq, prev_hash, cut_at, removed, archive FROM audit_anchor WHERE id = 1", [], |r| {
                Ok(Anchor { seq: r.get(0)?, prev_hash: r.get(1)?, cut_at: r.get(2)?, removed: r.get(3)?, archive: r.get(4)? })
            })
            .optional()
    }

    /// Retenção do 7.5: o que é anterior a `before` sai do banco, **depois** de
    /// gravado em `pasta` (JSONL, um evento por linha, com os hashes). Nada é
    /// apagado se o arquivo não foi escrito por inteiro.
    ///
    /// O corte é por `seq`, não por data: sai o prefixo da cadeia até o último
    /// evento anterior a `before`. Um relógio que andou para trás no meio não
    /// abre buraco na numeração.
    ///
    /// A cadeia não quebra: a âncora guarda o `seq` do primeiro evento que
    /// ficou e o hash do último que saiu, e `verify` recomeça dali. Quem quiser
    /// conferir o trecho apagado tem o arquivo, que termina nesse mesmo hash.
    pub fn retain(&self, before: i64, pasta: &Path) -> Result<Option<Retained>, String> {
        let c = self.c();
        let corte: Option<i64> = c
            .query_row("SELECT MAX(seq) FROM audit WHERE occurred_at < ?1", [before], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let Some(corte) = corte else { return Ok(None) };
        let linhas: Vec<Record> = {
            let mut st = c
                .prepare(
                    "SELECT seq, event_id, occurred_at, actor_type, actor_id, action, resource_type,
                            resource_id, project_id, session_id, task_id, origin, decision, result,
                            correlation_id, details, schema_version, prev_hash, hash
                     FROM audit WHERE seq <= ?1 ORDER BY seq ASC",
                )
                .map_err(|e| e.to_string())?;
            let v = st.query_map([corte], read_row).map_err(|e| e.to_string())?.collect::<rusqlite::Result<Vec<_>>>();
            v.map_err(|e| e.to_string())?
        };
        let Some(ultimo) = linhas.last() else { return Ok(None) };
        let ultimo_hash = ultimo.hash.clone();

        std::fs::create_dir_all(pasta).map_err(|e| format!("não criei {}: {e}", pasta.display()))?;
        let arquivo = pasta.join(format!("auditoria-{:06}-{:06}-{}.jsonl", linhas[0].seq, corte, crate::db::now()));
        {
            use std::io::Write;
            let mut f = std::fs::File::create(&arquivo).map_err(|e| format!("não criei {}: {e}", arquivo.display()))?;
            for r in &linhas {
                let l = serde_json::to_string(r).map_err(|e| e.to_string())?;
                writeln!(f, "{l}").map_err(|e| format!("não gravei {}: {e}", arquivo.display()))?;
            }
            f.sync_all().map_err(|e| format!("não gravei {}: {e}", arquivo.display()))?;
        }

        let removidos = linhas.len() as i64;
        let acumulado = self_anchor_removed(&c).unwrap_or(0) + removidos;
        let tx = c.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM audit WHERE seq <= ?1", [corte]).map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO audit_anchor(id, seq, prev_hash, cut_at, removed, archive) VALUES (1, ?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET seq=excluded.seq, prev_hash=excluded.prev_hash,
               cut_at=excluded.cut_at, removed=excluded.removed, archive=excluded.archive",
            rusqlite::params![corte + 1, ultimo_hash, crate::db::now(), acumulado, arquivo.to_string_lossy()],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Some(Retained { removed: removidos as usize, archive: arquivo }))
    }
}

fn self_anchor_removed(c: &Connection) -> Option<i64> {
    c.query_row("SELECT removed FROM audit_anchor WHERE id = 1", [], |r| r.get(0)).optional().ok().flatten()
}

/// Onde a cadeia recomeça depois de uma retenção.
#[derive(Debug, Clone, Serialize)]
pub struct Anchor {
    /// Primeiro `seq` que ficou no banco.
    pub seq: i64,
    /// Hash do último evento que saiu: é o `prev_hash` esperado de `seq`.
    pub prev_hash: String,
    pub cut_at: i64,
    /// Total já removido por retenções, somando todas.
    pub removed: i64,
    /// Arquivo da última retenção.
    pub archive: String,
}

/// O que uma retenção tirou do banco e para onde foi.
#[derive(Debug, Clone)]
pub struct Retained {
    pub removed: usize,
    pub archive: std::path::PathBuf,
}

fn read_row(r: &Row<'_>) -> rusqlite::Result<Record> {
    let details: String = r.get(15)?;
    Ok(Record {
        seq: r.get(0)?,
        event_id: r.get(1)?,
        occurred_at: r.get(2)?,
        actor_type: r.get(3)?,
        actor_id: r.get(4)?,
        action: r.get(5)?,
        resource_type: r.get(6)?,
        resource_id: r.get(7)?,
        project_id: r.get(8)?,
        session_id: r.get(9)?,
        task_id: r.get(10)?,
        origin: r.get(11)?,
        decision: r.get(12)?,
        result: r.get(13)?,
        correlation_id: r.get(14)?,
        details: serde_json::from_str(&details).unwrap_or(serde_json::Value::Null),
        schema_version: r.get(16)?,
        prev_hash: r.get(17)?,
        hash: r.get(18)?,
    })
}

/// Monta o `WHERE` e os valores na ordem dos `?N`.
fn build_where(f: &Filter) -> (String, Vec<rusqlite::types::Value>) {
    use rusqlite::types::Value;
    let mut parts: Vec<String> = Vec::new();
    let mut args: Vec<Value> = Vec::new();
    let eq = |col: &str, v: &Option<String>, parts: &mut Vec<String>, args: &mut Vec<Value>| {
        if let Some(s) = v.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            args.push(Value::Text(s.to_string()));
            parts.push(format!("{col}=?{}", args.len()));
        }
    };
    if let Some(t) = f.from {
        args.push(Value::Integer(t));
        parts.push(format!("occurred_at>=?{}", args.len()));
    }
    if let Some(t) = f.to {
        args.push(Value::Integer(t));
        parts.push(format!("occurred_at<=?{}", args.len()));
    }
    eq("project_id", &f.project_id, &mut parts, &mut args);
    eq("session_id", &f.session_id, &mut parts, &mut args);
    eq("actor_type", &f.actor_type, &mut parts, &mut args);
    eq("origin", &f.origin, &mut parts, &mut args);
    eq("action", &f.action, &mut parts, &mut args);
    eq("decision", &f.decision, &mut parts, &mut args);
    eq("result", &f.result, &mut parts, &mut args);
    eq("correlation_id", &f.correlation_id, &mut parts, &mut args);
    if let Some(id) = f.task_id {
        args.push(Value::Integer(id));
        parts.push(format!("task_id=?{}", args.len()));
    }
    if let Some(q) = f.q.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        // `LIKE` com `%` dos dois lados: a busca do 7.4 é por id de tarefa,
        // sessão ou correlação, e um id colado no meio do texto tem de achar.
        args.push(Value::Text(format!("%{q}%")));
        let n = args.len();
        parts.push(format!(
            "(event_id LIKE ?{n} OR correlation_id LIKE ?{n} OR action LIKE ?{n} \
             OR resource_id LIKE ?{n} OR session_id LIKE ?{n} OR details LIKE ?{n})"
        ));
    }
    if parts.is_empty() {
        (String::new(), args)
    } else {
        (format!(" WHERE {}", parts.join(" AND ")), args)
    }
}

/// Uma linha JSONL por evento, na ordem em que vieram.
pub fn to_jsonl(rows: &[Record]) -> String {
    let mut s = String::new();
    for r in rows {
        if let Ok(line) = serde_json::to_string(r) {
            s.push_str(&line);
            s.push('\n');
        }
    }
    s
}

fn csv_cell(s: &str) -> String {
    // Aspas duplicadas e o campo inteiro entre aspas: o `details` tem vírgula,
    // aspas e quebra de linha, e sem isso a planilha abre torta.
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// CSV com cabeçalho, as mesmas colunas do modelo do 7.3 mais `seq` e `hash`.
pub fn to_csv(rows: &[Record]) -> String {
    let mut s = String::from(
        "seq,event_id,occurred_at,actor_type,actor_id,action,resource_type,resource_id,\
         project_id,session_id,task_id,origin,decision,result,correlation_id,details,\
         schema_version,hash\n",
    );
    for r in rows {
        let o = |v: &Option<String>| v.clone().unwrap_or_default();
        let cells = [
            r.seq.to_string(),
            r.event_id.clone(),
            r.occurred_at.to_string(),
            r.actor_type.clone(),
            o(&r.actor_id),
            r.action.clone(),
            o(&r.resource_type),
            o(&r.resource_id),
            o(&r.project_id),
            o(&r.session_id),
            r.task_id.map(|v| v.to_string()).unwrap_or_default(),
            r.origin.clone(),
            r.decision.clone(),
            r.result.clone(),
            o(&r.correlation_id),
            serde_json::to_string(&r.details).unwrap_or_default(),
            r.schema_version.to_string(),
            r.hash.clone(),
        ];
        s.push_str(&cells.iter().map(|c| csv_cell(c)).collect::<Vec<_>>().join(","));
        s.push('\n');
    }
    s
}

/// Configuração do prazo de retenção, em dias. `0` (o padrão) guarda tudo.
pub const RETENCAO_KEY: &str = "audit.retencao_dias";
/// Teto: dez anos. Acima disso, na prática, é guardar tudo.
pub const RETENCAO_MAX: i64 = 3650;

/// Prazo escolhido (dias), já validado. `None` = guardar tudo.
pub fn retencao_dias(db: &crate::db::Db) -> Option<i64> {
    let d = db.get_setting(RETENCAO_KEY).ok().flatten().and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
    (d > 0).then(|| d.min(RETENCAO_MAX))
}

/// Rotina de retenção, rodada na abertura do app: corta o que passou do prazo,
/// depois de gravar em `pasta`, e registra o corte na própria trilha.
pub fn reter(db: &crate::db::Db, pasta: &Path) {
    let (Some(dias), Some(t)) = (retencao_dias(db), global()) else { return };
    match t.retain(crate::db::now() - dias * 86_400, pasta) {
        Ok(Some(r)) => log(
            Event::new(ActorType::System, Origin::Module, "auditoria.retencao")
                .detail("removidos", r.removed as i64)
                .detail("prazo_dias", dias)
                .detail("arquivo", r.archive.to_string_lossy().to_string()),
        ),
        Ok(None) => {}
        Err(e) => {
            eprintln!("retenção da auditoria falhou: {e}");
            log(
                Event::new(ActorType::System, Origin::Module, "auditoria.retencao")
                    .result(Outcome::Failure)
                    .detail("erro", e),
            );
        }
    }
}

static TRILHA: OnceLock<Trail> = OnceLock::new();

/// Abre a trilha global no mesmo arquivo do banco. Chamar uma vez, na subida
/// do app. Devolve `false` se já estava aberta ou se o arquivo não abriu — o
/// app sobe sem auditoria em vez de não subir.
pub fn init_global(path: impl AsRef<Path>) -> bool {
    if TRILHA.get().is_some() {
        return false;
    }
    match Trail::open(path) {
        Ok(t) => TRILHA.set(t).is_ok(),
        Err(e) => {
            eprintln!("auditoria indisponível: {e}");
            false
        }
    }
}

/// Para os testes: trilha global em memória.
pub fn init_global_in_memory() -> bool {
    if TRILHA.get().is_some() {
        return false;
    }
    Trail::open_in_memory().map(|t| TRILHA.set(t).is_ok()).unwrap_or(false)
}

pub fn global() -> Option<&'static Trail> {
    TRILHA.get()
}

/// Registra sem olhar o resultado. É o que os emissores usam: falha de
/// auditoria nunca pode derrubar a ação que estava sendo auditada — mas sai no
/// stderr, porque trilha que some calada é pior que trilha que não existe.
pub fn log(e: Event) {
    let auth = e.action == "remoto.auth_falhou";
    if let Some(t) = global() {
        if let Err(err) = t.record(e) {
            eprintln!("auditoria não gravou: {err}");
            alertar(vigia().lock().unwrap_or_else(|p| p.into_inner()).gravacao_falhou(crate::db::now(), &err.to_string()));
        }
    }
    if auth {
        alertar(vigia().lock().unwrap_or_else(|p| p.into_inner()).auth_falhou(crate::db::now()));
    }
}

/// Confere a trilha global e avisa quando a cadeia não bate. É o que a
/// verificação pedida na tela e a da subida do app usam.
pub fn verificar() -> rusqlite::Result<Integrity> {
    let Some(t) = global() else {
        return Ok(Integrity { checked: 0, broken_at: None, problem: None });
    };
    let r = t.verify()?;
    if !r.ok() {
        alertar(vigia().lock().unwrap_or_else(|p| p.into_inner()).integridade_quebrada(crate::db::now(), &r));
    }
    Ok(r)
}

// ---- Alerta de falhas repetidas (8.6) ----

/// Janela em que as falhas são contadas, em segundos.
pub const ALERTA_JANELA_S: i64 = 10 * 60;
/// Falhas de autenticação do acesso remoto dentro da janela que disparam o alerta.
pub const ALERTA_AUTH_MIN: usize = 5;
/// Falhas ao gravar na trilha dentro da janela que disparam o alerta.
pub const ALERTA_GRAVACAO_MIN: usize = 3;

/// Aviso para a interface. Fica ativo até o usuário dispensar; a mesma causa
/// atualiza o aviso em vez de abrir outro.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Alerta {
    /// "autenticacao" | "gravacao" | "integridade".
    pub tipo: &'static str,
    /// Texto pronto para a tela.
    pub mensagem: String,
    /// Falhas contadas desde que o aviso abriu.
    pub total: usize,
    pub desde: i64,
    pub ultimo: i64,
}

#[derive(Debug, Default)]
pub struct Vigia {
    auth: Vec<i64>,
    gravacao: Vec<i64>,
    ativos: Vec<Alerta>,
}

impl Vigia {
    fn janela(v: &mut Vec<i64>, agora: i64) -> usize {
        v.push(agora);
        v.retain(|t| agora - *t < ALERTA_JANELA_S);
        v.len()
    }

    /// Abre ou atualiza o aviso do tipo. Devolve `Some` só quando o aviso é
    /// novo: é esse que vai para a trilha.
    fn abrir(&mut self, tipo: &'static str, mensagem: String, agora: i64) -> Option<Alerta> {
        if let Some(a) = self.ativos.iter_mut().find(|a| a.tipo == tipo) {
            a.total += 1;
            a.ultimo = agora;
            a.mensagem = mensagem;
            return None;
        }
        let a = Alerta { tipo, mensagem, total: 1, desde: agora, ultimo: agora };
        self.ativos.push(a.clone());
        Some(a)
    }

    pub fn auth_falhou(&mut self, agora: i64) -> Option<Alerta> {
        let n = Self::janela(&mut self.auth, agora);
        let ativo = self.ativos.iter().any(|a| a.tipo == "autenticacao");
        if n < ALERTA_AUTH_MIN && !ativo {
            return None;
        }
        let msg = format!(
            "{n} falhas de autenticação no acesso remoto nos últimos {} minutos. Se não foi você, troque o token em Configurações › Remoto.",
            ALERTA_JANELA_S / 60
        );
        self.abrir("autenticacao", msg, agora)
    }

    pub fn gravacao_falhou(&mut self, agora: i64, erro: &str) -> Option<Alerta> {
        let n = Self::janela(&mut self.gravacao, agora);
        let ativo = self.ativos.iter().any(|a| a.tipo == "gravacao");
        if n < ALERTA_GRAVACAO_MIN && !ativo {
            return None;
        }
        let msg = format!("A auditoria falhou {n} vezes ao gravar nos últimos {} minutos ({erro}).", ALERTA_JANELA_S / 60);
        self.abrir("gravacao", msg, agora)
    }

    /// Cadeia quebrada não espera repetição: uma vez já é grave.
    pub fn integridade_quebrada(&mut self, agora: i64, r: &Integrity) -> Option<Alerta> {
        let msg = format!(
            "A trilha de auditoria não bate a partir do evento {}: {}",
            r.broken_at.unwrap_or_default(),
            r.problem.as_deref().unwrap_or("cadeia alterada")
        );
        self.abrir("integridade", msg, agora)
    }

    pub fn ativos(&self) -> Vec<Alerta> {
        self.ativos.clone()
    }

    /// Dispensa os avisos e zera as contagens: o próximo precisa de falhas novas.
    pub fn dispensar(&mut self) {
        self.ativos.clear();
        self.auth.clear();
        self.gravacao.clear();
    }
}

fn vigia() -> &'static Mutex<Vigia> {
    static V: OnceLock<Mutex<Vigia>> = OnceLock::new();
    V.get_or_init(Default::default)
}

/// Aviso novo vai para a trilha. Gravação falhando não tenta gravar de novo.
fn alertar(novo: Option<Alerta>) {
    let Some(a) = novo else { return };
    eprintln!("auditoria: alerta de {}: {}", a.tipo, a.mensagem);
    if a.tipo == "gravacao" {
        return;
    }
    if let Some(t) = global() {
        let e = Event::new(ActorType::System, Origin::Module, "auditoria.alerta")
            .resource("alerta", a.tipo)
            .result(Outcome::Failure)
            .detail("mensagem", a.mensagem.clone());
        if let Err(err) = t.record(e) {
            eprintln!("auditoria não gravou o alerta: {err}");
        }
    }
}

/// Avisos ativos, do mais antigo para o mais novo.
pub fn alertas() -> Vec<Alerta> {
    vigia().lock().unwrap_or_else(|p| p.into_inner()).ativos()
}

pub fn dispensar_alertas() {
    vigia().lock().unwrap_or_else(|p| p.into_inner()).dispensar();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evento_sem_ator_nao_sai_com_interrogacao() {
        assert_eq!(Event::new(ActorType::User, Origin::Desktop, "x").actor_id.as_deref(), Some("eu"));
        assert_eq!(Event::new(ActorType::System, Origin::Module, "x").actor_id.as_deref(), Some("modulo"));
        assert_eq!(Event::new(ActorType::Agent, Origin::Cli, "x").actor_id, None);
        assert_eq!(Event::new(ActorType::User, Origin::Desktop, "x").actor("outro").actor_id.as_deref(), Some("outro"));
    }

    #[test]
    fn alerta_de_auth_so_a_partir_do_limite_e_dentro_da_janela() {
        let mut v = Vigia::default();
        for i in 0..ALERTA_AUTH_MIN - 1 {
            assert!(v.auth_falhou(1_000 + i as i64).is_none());
        }
        // Falhas antigas saem da janela: não somam.
        assert!(v.auth_falhou(1_000 + ALERTA_JANELA_S + 10).is_none());
        let mut v = Vigia::default();
        for i in 0..ALERTA_AUTH_MIN - 1 {
            v.auth_falhou(1_000 + i as i64);
        }
        let a = v.auth_falhou(1_100).expect("quinta falha abre o aviso");
        assert_eq!(a.tipo, "autenticacao");
        // Repetição atualiza o mesmo aviso, sem abrir outro.
        assert!(v.auth_falhou(1_101).is_none());
        assert_eq!(v.ativos().len(), 1);
        assert_eq!(v.ativos()[0].total, 2);
        assert_eq!(v.ativos()[0].ultimo, 1_101);
        v.dispensar();
        assert!(v.ativos().is_empty());
        assert!(v.auth_falhou(1_102).is_none(), "depois de dispensar, conta do zero");
    }

    #[test]
    fn integridade_quebrada_avisa_na_primeira() {
        let mut v = Vigia::default();
        let r = Integrity { checked: 10, broken_at: Some(4), problem: Some("hash não bate".into()) };
        let a = v.integridade_quebrada(5, &r).unwrap();
        assert!(a.mensagem.contains("evento 4") && a.mensagem.contains("hash não bate"), "{}", a.mensagem);
        assert!(v.integridade_quebrada(6, &r).is_none());
    }

    #[test]
    fn gravacao_avisa_na_terceira_falha() {
        let mut v = Vigia::default();
        assert!(v.gravacao_falhou(1, "disco cheio").is_none());
        assert!(v.gravacao_falhou(2, "disco cheio").is_none());
        assert!(v.gravacao_falhou(3, "disco cheio").is_some());
    }

    fn evento_em(t: &Trail, quando: i64, acao: &str) -> Record {
        let mut e = Event::new(ActorType::System, Origin::Module, acao);
        e.occurred_at = quando;
        t.record(e).unwrap()
    }

    /// A retenção tira o prefixo antigo, grava antes em arquivo e a cadeia
    /// continua verificável — inclusive com eventos novos depois do corte.
    #[test]
    fn retencao_exporta_apaga_e_mantem_a_cadeia() {
        let t = Trail::open_in_memory().unwrap();
        for i in 0..5 {
            evento_em(&t, 1_000 + i, "velho");
        }
        for i in 0..3 {
            evento_em(&t, 9_000 + i, "novo");
        }
        let pasta = std::env::temp_dir().join(format!("argus-retencao-{}", new_event_id()));
        let r = t.retain(5_000, &pasta).unwrap().expect("havia o que cortar");
        assert_eq!(r.removed, 5);
        let texto = std::fs::read_to_string(&r.archive).unwrap();
        assert_eq!(texto.lines().count(), 5);
        assert!(texto.lines().all(|l| l.contains("\"velho\"")));

        let v = t.verify().unwrap();
        assert_eq!((v.checked, v.broken_at), (3, None), "{:?}", v.problem);
        evento_em(&t, 9_100, "depois");
        assert_eq!(t.verify().unwrap().broken_at, None);
        // Nada mais antigo que o prazo: não corta nem cria arquivo.
        assert!(t.retain(5_000, &pasta).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&pasta);
    }

    /// Cortar tudo e voltar a gravar: a numeração segue da âncora.
    #[test]
    fn retencao_total_continua_a_numeracao() {
        let t = Trail::open_in_memory().unwrap();
        evento_em(&t, 1_000, "a");
        evento_em(&t, 1_001, "b");
        let pasta = std::env::temp_dir().join(format!("argus-retencao-{}", new_event_id()));
        t.retain(2_000, &pasta).unwrap().unwrap();
        let r = evento_em(&t, 3_000, "c");
        assert_eq!(r.seq, 3);
        let v = t.verify().unwrap();
        assert_eq!((v.checked, v.broken_at), (1, None), "{:?}", v.problem);
        assert_eq!(t.anchor().unwrap().unwrap().removed, 2);
        let _ = std::fs::remove_dir_all(&pasta);
    }


    fn ev(action: &str) -> Event {
        Event::new(ActorType::User, Origin::Desktop, action)
    }

    #[test]
    fn cadeia_fecha_e_verificacao_passa() {
        let t = Trail::open_in_memory().unwrap();
        for i in 0..5 {
            t.record(ev("teste.acao").detail("i", i)).unwrap();
        }
        let v = t.verify().unwrap();
        assert!(v.ok(), "cadeia devia estar íntegra: {v:?}");
        assert_eq!(v.checked, 5);
    }

    #[test]
    fn primeiro_elo_parte_do_genesis() {
        let t = Trail::open_in_memory().unwrap();
        let r = t.record(ev("teste.acao")).unwrap();
        assert_eq!(r.prev_hash, GENESIS);
        assert_eq!(r.seq, 1);
    }

    #[test]
    fn alterar_linha_por_fora_quebra_a_verificacao() {
        let t = Trail::open_in_memory().unwrap();
        for _ in 0..3 {
            t.record(ev("teste.acao")).unwrap();
        }
        t.c().execute("UPDATE audit SET action='mexido' WHERE seq=2", []).unwrap();
        let v = t.verify().unwrap();
        assert_eq!(v.broken_at, Some(2), "{v:?}");
        assert!(v.problem.unwrap().contains("alterado"));
    }

    #[test]
    fn arrancar_linha_do_meio_quebra_a_verificacao() {
        let t = Trail::open_in_memory().unwrap();
        for _ in 0..3 {
            t.record(ev("teste.acao")).unwrap();
        }
        t.c().execute("DELETE FROM audit WHERE seq=2", []).unwrap();
        let v = t.verify().unwrap();
        assert_eq!(v.broken_at, Some(3), "{v:?}");
        assert!(v.problem.unwrap().contains("falta o evento 2"));
    }

    #[test]
    fn acao_que_falha_tambem_vira_evento() {
        let t = Trail::open_in_memory().unwrap();
        let r: Result<(), String> = Err("porta ocupada".into());
        let rec = t.record(ev("servidor.iniciar").outcome_of(&r)).unwrap();
        assert_eq!(rec.result, "failure");
        assert_eq!(rec.details["erro"], serde_json::json!("porta ocupada"));
    }

    #[test]
    fn segredo_nao_entra_em_details() {
        let t = Trail::open_in_memory().unwrap();
        let rec = t
            .record(
                ev("remoto.parear")
                    .detail("token", "abc123segredo")
                    .detail("Authorization", "Bearer xyz")
                    .detail("host", "127.0.0.1"),
            )
            .unwrap();
        assert_eq!(rec.details["token"], serde_json::json!("[removido]"));
        assert_eq!(rec.details["Authorization"], serde_json::json!("[removido]"));
        assert_eq!(rec.details["host"], serde_json::json!("127.0.0.1"));
        assert!(!serde_json::to_string(&rec.details).unwrap().contains("abc123segredo"));
    }

    #[test]
    fn segredo_aninhado_tambem_sai() {
        let d = serde_json::json!({ "config": { "senha": "p", "porta": 8080 } });
        let m = d.as_object().unwrap().clone();
        let out = redact(&m);
        assert_eq!(out["config"]["senha"], serde_json::json!("[removido]"));
        assert_eq!(out["config"]["porta"], serde_json::json!(8080));
    }

    #[test]
    fn texto_longo_e_cortado() {
        let t = Trail::open_in_memory().unwrap();
        let rec = t.record(ev("x").detail("saida", "a".repeat(5000))).unwrap();
        let s = rec.details["saida"].as_str().unwrap();
        assert!(s.chars().count() < 600, "cortado: {}", s.chars().count());
        assert!(s.contains("caracteres"));
    }

    #[test]
    fn details_gigante_cabe_no_teto() {
        let t = Trail::open_in_memory().unwrap();
        let mut e = ev("x");
        for i in 0..50 {
            e = e.detail(&format!("campo{i}"), "b".repeat(400));
        }
        let rec = t.record(e).unwrap();
        let len = serde_json::to_string(&rec.details).unwrap().len();
        assert!(len <= DETAILS_MAX, "{len} bytes");
        assert!(rec.details.get("cortado").is_some(), "tinha de dizer que cortou");
    }

    #[test]
    fn correlacao_liga_eventos_da_mesma_tarefa() {
        let t = Trail::open_in_memory().unwrap();
        t.record(ev("tarefa.iniciou").task(7)).unwrap();
        t.record(ev("ferramenta.executou").task(7)).unwrap();
        t.record(ev("tarefa.terminou").task(9)).unwrap();
        let p = t
            .list(&Filter { correlation_id: Some("task:7".into()), ..Default::default() })
            .unwrap();
        assert_eq!(p.total, 2);
        assert_eq!(p.rows.len(), 2);
    }

    #[test]
    fn correlacao_posta_a_mao_nao_e_sobrescrita() {
        let e = ev("x").correlation("op-42").task(7);
        assert_eq!(e.correlation_id.as_deref(), Some("op-42"));
    }

    #[test]
    fn filtro_de_periodo_e_decisao() {
        let t = Trail::open_in_memory().unwrap();
        t.record(ev("a").at(100).decision(Decision::Denied)).unwrap();
        t.record(ev("b").at(200).decision(Decision::Allowed)).unwrap();
        t.record(ev("c").at(300).decision(Decision::Denied)).unwrap();
        let p = t
            .list(&Filter { from: Some(150), decision: Some("denied".into()), ..Default::default() })
            .unwrap();
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].action, "c");
    }

    #[test]
    fn busca_livre_acha_pelo_id_de_sessao() {
        let t = Trail::open_in_memory().unwrap();
        t.record(ev("a").session("sess-abc123")).unwrap();
        t.record(ev("b").session("outra")).unwrap();
        let p = t.list(&Filter { q: Some("abc123".into()), ..Default::default() }).unwrap();
        assert_eq!(p.rows.len(), 1);
        assert_eq!(p.rows[0].action, "a");
    }

    #[test]
    fn paginacao_anda_sem_repetir_nem_pular() {
        let t = Trail::open_in_memory().unwrap();
        for i in 0..25 {
            t.record(ev("x").detail("i", i)).unwrap();
        }
        let mut vistos: Vec<i64> = Vec::new();
        let mut before = None;
        loop {
            let p = t.list(&Filter { limit: Some(10), before, ..Default::default() }).unwrap();
            assert_eq!(p.total, 25, "o total é do filtro, não da página");
            vistos.extend(p.rows.iter().map(|r| r.seq));
            match p.next {
                Some(n) => before = Some(n),
                None => break,
            }
        }
        assert_eq!(vistos.len(), 25);
        vistos.sort_unstable();
        vistos.dedup();
        assert_eq!(vistos.len(), 25, "nenhum evento repetido ou pulado");
    }

    #[test]
    fn exportacao_respeita_o_filtro_e_nao_vaza_segredo() {
        let t = Trail::open_in_memory().unwrap();
        t.record(ev("remoto.ligar").detail("token", "segredo-do-par")).unwrap();
        t.record(ev("servidor.parar")).unwrap();
        let p = t.list(&Filter { action: Some("remoto.ligar".into()), ..Default::default() }).unwrap();
        let jsonl = to_jsonl(&p.rows);
        assert_eq!(jsonl.lines().count(), 1);
        assert!(!jsonl.contains("segredo-do-par"));
        assert!(!jsonl.contains("servidor.parar"));
        let csv = to_csv(&p.rows);
        assert_eq!(csv.lines().count(), 2, "cabeçalho + 1 linha");
        assert!(!csv.contains("segredo-do-par"));
    }

    #[test]
    fn csv_escapa_aspas_e_virgula() {
        let t = Trail::open_in_memory().unwrap();
        t.record(ev("x").detail("cmd", "echo \"a,b\"")).unwrap();
        let p = t.list(&Filter::default()).unwrap();
        let csv = to_csv(&p.rows);
        assert!(csv.contains("\"\""), "aspas do conteúdo têm de vir dobradas: {csv}");
    }

    #[test]
    fn facetas_listam_so_o_que_existe() {
        let t = Trail::open_in_memory().unwrap();
        t.record(Event::new(ActorType::Agent, Origin::Cli, "ferramenta.negada")).unwrap();
        t.record(Event::new(ActorType::User, Origin::Desktop, "servidor.parar")).unwrap();
        let f = t.facets().unwrap();
        assert_eq!(f.actions, vec!["ferramenta.negada", "servidor.parar"]);
        assert_eq!(f.origins, vec!["cli", "desktop"]);
        assert_eq!(f.actor_types, vec!["agent", "user"]);
    }

    #[test]
    fn id_do_evento_e_unico() {
        let t = Trail::open_in_memory().unwrap();
        let mut ids = std::collections::HashSet::new();
        for _ in 0..200 {
            assert!(ids.insert(t.record(ev("x")).unwrap().event_id));
        }
    }
}
