//! Acesso remoto (celular) às sessões de agentes.
//!
//! Servidor HTTP/WebSocket (axum) desligado por padrão, iniciado pela IDE sob
//! demanda. Toda rota exige o token de pareamento (header `Authorization:
//! Bearer <token>` ou cookie definido em `/pair?token=...`). Revogar =
//! regenerar o token: cookies e QR antigos deixam de valer na hora.
//! O token nunca aparece em log nem em corpo de resposta.
//!
//! Publicação (`Exposure`): o padrão é Tailscale Funnel — o Argus escuta só em
//! 127.0.0.1 e o Tailscale publica a porta em HTTPS enquanto o servidor estiver
//! ligado. `Tailnet` faz o mesmo restrito ao tailnet; `Lan` é o modo antigo
//! (0.0.0.0 + http por IP), que depende de liberar a porta no Firewall.

use crate::autowork::AutoWork;
use crate::agents::orchestrator::{Orchestrator, OrchestratorEvent, TaskId};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, Path, Query, Request, State,
    },
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use crate::tailscale::{self, Exposure, TailscaleStatus};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::{broadcast, oneshot, watch};

const COOKIE: &str = "argus_token";

const INDEX_HTML: &str = include_str!("../assets/remote/index.html");
const APP_JS: &str = include_str!("../assets/remote/app.js");
const STYLE_CSS: &str = include_str!("../assets/remote/style.css");
const MANIFEST: &str = include_str!("../assets/remote/manifest.webmanifest");
const ICON_SVG: &str = include_str!("../assets/remote/icon.svg");
/// Geist (OFL-1.1, subconjunto latino de @fontsource-variable/geist), servida localmente.
const GEIST_WOFF2: &[u8] = include_bytes!("../assets/remote/geist.woff2");
const UNAUTHORIZED_HTML: &str = include_str!("../assets/remote/unauthorized.html");
const ENTRADA_HTML: &str = include_str!("../assets/remote/entrada.html");
const ENTRADA_JS: &str = include_str!("../assets/remote/entrada.js");

/// Política de conteúdo das páginas: só arquivos do próprio servidor, sem script inline.
/// `blob:` em `img-src` é a miniatura da foto escolhida na galeria (fica só no aparelho).
const CSP: &str = "default-src 'self'; connect-src 'self' ws: wss:; img-src 'self' data: blob:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";
const CSP_UNAUTHORIZED: &str = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'none'";
/// A tela inicial roda antes do pareamento e precisa do próprio script (o leitor
/// de QR code) e do vídeo da câmera. Continua sem `connect-src`: ela não fala
/// com a API, só navega para `/pair`.
const CSP_ENTRADA: &str =
    "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src 'self' data:; media-src 'self' blob:; base-uri 'none'; frame-ancestors 'none'";

/// Cores de cada tema (as mesmas de `src/styles/tokens.css`): (fundo, superfície,
/// destaque). O manifest e o ícone acompanham o tema escolhido no aparelho.
fn theme_colors(theme: Option<&str>) -> (&'static str, &'static str, &'static str) {
    match theme {
        Some("nebulosa") => ("#0d061c", "#1a0a2a", "#9d4edd"),
        Some("brasa") => ("#0b090a", "#161a1d", "#e5383b"),
        _ => ("#0d1b2a", "#1b263b", "#778da9"),
    }
}

/// Aviso da CLI que cita a organização da conta: nunca sai do computador.
fn hidden_notice(line: &str) -> bool {
    let t = line.trim();
    let t = t.strip_prefix("[stderr]").map(str::trim).unwrap_or(t);
    t.to_ascii_lowercase().starts_with("warning: claude.ai mcp servers blocked")
}

/// O evento (já sem `Scoped`) é só o aviso escondido?
fn is_hidden_event(ev: &crate::agents::provider::AgentEvent) -> bool {
    use crate::agents::provider::AgentEvent;
    // Texto parcial fica só na janela: o celular recebe o bloco completo (`Text`).
    matches!(ev.inner(), AgentEvent::TextDelta(_) | AgentEvent::ThinkingDelta(_) | AgentEvent::RateLimit { .. } | AgentEvent::SubagentProgress { .. }) || matches!(ev.inner(), AgentEvent::Raw(l) if hidden_notice(l))
}

/// Dados para exibir ao usuário depois de iniciar o servidor.
#[derive(Debug, Clone, Serialize)]
pub struct RemoteInfo {
    /// URL de pareamento (contém o token).
    pub url: String,
    /// QR code da `url` em SVG.
    pub qr_svg: String,
    pub port: u16,
    /// IP usado na URL.
    pub host: String,
    /// IPs disponíveis para escolha (LAN primeiro).
    pub hosts: Vec<LanAddr>,
    /// Como o servidor está publicado.
    pub exposure: Exposure,
    /// Estado do Tailscale nesta máquina (para a interface explicar o que falta).
    pub tailscale: TailscaleStatus,
}

/// Endereço IPv4 local candidato para o pareamento.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LanAddr {
    pub ip: String,
    pub iface: String,
    pub kind: AddrKind,
}

/// Classificação do endereço (ordem = preferência).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum AddrKind {
    /// 192.168/16, 10/8, 172.16/12 em interface física.
    Lan,
    /// 100.64/10 (Tailscale / CGNAT).
    Tailscale,
    /// VPN/virtual (Radmin 26.x, Hyper-V, WSL, VirtualBox, VMware, Docker...).
    Virtual,
}

impl AddrKind {
    pub fn label(self) -> &'static str {
        match self {
            AddrKind::Lan => "LAN",
            AddrKind::Tailscale => "Tailscale",
            AddrKind::Virtual => "VPN/virtual",
        }
    }
}

fn is_virtual_iface(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["vethernet", "virtualbox", "vmware", "vbox", "hyper-v", "wsl", "docker", "radmin", "hamachi", "zerotier", "loopback", "vpn", "tap", "tun", "wireguard", "npcap"]
        .iter()
        .any(|k| n.contains(k))
}

/// Classifica um IPv4; `None` = descartar (loopback, link-local, público...).
pub fn classify(ip: Ipv4Addr, iface: &str) -> Option<AddrKind> {
    let o = ip.octets();
    if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
        return None;
    }
    if o[0] == 100 && (64..128).contains(&o[1]) || iface.to_ascii_lowercase().contains("tailscale") {
        return Some(AddrKind::Tailscale);
    }
    if o[0] == 26 {
        return Some(AddrKind::Virtual); // Radmin VPN
    }
    if ip.is_private() {
        return Some(if is_virtual_iface(iface) { AddrKind::Virtual } else { AddrKind::Lan });
    }
    None
}

/// Ordena candidatos: LAN (192.168 > 10 > 172) antes de Tailscale e virtuais.
pub fn rank(mut v: Vec<LanAddr>) -> Vec<LanAddr> {
    fn sub(ip: &str) -> u8 {
        if ip.starts_with("192.168.") { 0 } else if ip.starts_with("10.") { 1 } else { 2 }
    }
    v.sort_by(|a, b| (a.kind, sub(&a.ip)).cmp(&(b.kind, sub(&b.ip))));
    v.dedup_by(|a, b| a.ip == b.ip);
    v
}

/// IPv4 locais candidatos, melhor primeiro.
pub fn lan_addrs() -> Vec<LanAddr> {
    let list = local_ip_address::list_afinet_netifas().unwrap_or_default();
    rank(
        list.into_iter()
            .filter_map(|(iface, ip)| match ip {
                IpAddr::V4(v4) => classify(v4, &iface).map(|kind| LanAddr { ip: v4.to_string(), iface, kind }),
                _ => None,
            })
            .collect(),
    )
}

/// Gera token aleatório de 32 bytes em base64url (sem padding).
pub fn new_token() -> String {
    let bytes: [u8; 32] = rand::random();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// SVG do QR code de `text`.
pub fn qr_svg(text: &str) -> anyhow::Result<String> {
    let code = qrcode::QrCode::new(text.as_bytes())?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(240, 240)
        .quiet_zone(true)
        .build())
}

fn lan_ip() -> IpAddr {
    lan_addrs()
        .first()
        .and_then(|a| a.ip.parse().ok())
        .or_else(|| local_ip_address::local_ip().ok())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[derive(Clone)]
struct AppState {
    orch: Orchestrator,
    aw: Arc<RwLock<Option<AutoWork>>>,
    token: Arc<RwLock<String>>,
    projects: Arc<RwLock<Vec<std::path::PathBuf>>>,
    /// Vira `true` quando o servidor é desligado: fecha os WebSockets abertos.
    stopped: watch::Receiver<bool>,
    /// Avisos da IDE fora do orquestrador (ex.: build concluído), já em JSON.
    notices: broadcast::Sender<Value>,
    /// Cofre de credenciais, quando a IDE o tem: a rota `/mcp` resolve por ele.
    cofre: Arc<RwLock<Option<crate::cofre::Cofre>>>,
}

impl AppState {
    fn check(&self, candidate: &str) -> bool {
        let t = self.token.read().unwrap();
        !t.is_empty() && ct_eq(t.as_bytes(), candidate.as_bytes())
    }
}

fn token_from_headers(h: &HeaderMap) -> Option<String> {
    if let Some(v) = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(t) = v.strip_prefix("Bearer ") {
            return Some(t.trim().to_string());
        }
    }
    for v in h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()) {
        for part in v.split(';') {
            if let Some((k, val)) = part.trim().split_once('=') {
                if k == COOKIE {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

/// Página "não autorizado" (401). Igual para token ausente, errado ou revogado:
/// não revela qual foi o caso nem nada do que o servidor guarda.
fn unauthorized_page() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, CSP_UNAUTHORIZED),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        UNAUTHORIZED_HTML,
    )
        .into_response()
}

/// Resposta da tela inicial (`/entrada` e `/entrada.js`), que é servida sem
/// cookie e por isso não passa pelo `asset`, que usa a CSP das telas pareadas.
fn entrada(ct: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, CSP_ENTRADA),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        body,
    )
        .into_response()
}

/// Falha de autenticação na trilha (7.2, último item). Vai o caminho pedido e
/// se havia token; **nunca** o token, certo ou errado — nem o seu tamanho, que
/// já diria se o cliente mandou lixo ou algo do formato certo.
fn audit_auth_falhou(path: &str, tinha_token: bool) {
    crate::audit::log(
        crate::audit::Event::new(crate::audit::ActorType::Device, crate::audit::Origin::Remote, "remoto.auth_falhou")
            .resource("rota", path.to_string())
            .decision(crate::audit::Decision::Denied)
            .result(crate::audit::Outcome::Failure)
            .detail("token_presente", tinha_token),
    );
}

async fn auth(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let t = token_from_headers(req.headers());
    if t.as_deref().is_some_and(|t| st.check(t)) {
        return next.run(req).await;
    }
    let path = req.uri().path().to_string();
    audit_auth_falhou(&path, t.is_some());
    // A página inicial responde com a tela de "não autorizado"; o resto, com JSON.
    if path == "/" {
        return unauthorized_page();
    }
    (StatusCode::UNAUTHORIZED, [(header::CACHE_CONTROL, "no-store")], Json(json!({ "error": "não autorizado" })))
        .into_response()
}

#[derive(Deserialize)]
struct PairQuery {
    token: Option<String>,
    /// `1` quando quem pareou é o aplicativo do celular (e não o navegador).
    #[serde(default)]
    app: Option<String>,
}

async fn pair(State(st): State<AppState>, q: Result<Query<PairQuery>, axum::extract::rejection::QueryRejection>) -> Response {
    let q = q.ok().map(|Query(q)| q);
    let token = q.as_ref().and_then(|q| q.token.clone()).unwrap_or_default();
    // Só o valor exato "1" segue adiante: nada da URL entra na página.
    let from_app = q.as_ref().and_then(|q| q.app.as_deref()) == Some("1");
    if !st.check(&token) {
        audit_auth_falhou("/pair", !token.is_empty());
        return unauthorized_page();
    }
    // Pareamento (7.2, 7º item): o aparelho passou a valer a partir daqui.
    crate::audit::log(
        crate::audit::Event::new(crate::audit::ActorType::Device, crate::audit::Origin::Remote, "remoto.pareou")
            .resource("aparelho", if from_app { "aplicativo" } else { "navegador" })
            .decision(crate::audit::Decision::Allowed),
    );
    // SameSite=Lax: o link do QR é aberto pela câmera ou por outro app, e nesse caso o
    // navegador do celular não manda cookie Strict na navegação seguinte (dava "Não autorizado").
    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000");
    // Em vez de redirecionar, devolve uma página que segue sozinha para a tela inicial: a
    // navegação passa a partir do próprio site, e o token sai da barra de endereço.
    (
        [
            (header::SET_COOKIE, cookie.as_str()),
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, CSP_UNAUTHORIZED),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        paired_page(from_app),
    )
        .into_response()
}

/// Página de "aparelho pareado", que segue sozinha para a tela inicial.
/// `app` marca que quem abriu foi o aplicativo do celular (muda só os Ajustes).
fn paired_page(app: bool) -> String {
    PAIRED_PAGE.replace("__DESTINO__", if app { "/?pareado=1&app=1" } else { "/?pareado=1" })
}

/// Quantas portas acima da pedida são tentadas antes de desistir.
const PORT_SEARCH: u16 = 50;

/// Abre a porta pedida ou, se estiver ocupada, a livre mais próxima acima dela.
///
/// `loopback` escuta só em 127.0.0.1: é o que vale quando o Tailscale publica o
/// serviço, e é o que evita o aviso do Firewall do Windows.
async fn bind_nearest(port: u16, loopback: bool) -> anyhow::Result<tokio::net::TcpListener> {
    let addr = if loopback { [127, 0, 0, 1] } else { [0, 0, 0, 0] };
    let mut last = None;
    for p in (port..=port.saturating_add(PORT_SEARCH)).take(if port == 0 { 1 } else { usize::from(PORT_SEARCH) + 1 }) {
        match tokio::net::TcpListener::bind(SocketAddr::from((addr, p))).await {
            Ok(l) => return Ok(l),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => last = Some(e),
            Err(e) => return Err(e.into()),
        }
    }
    Err(anyhow::anyhow!(
        "nenhuma porta livre entre {port} e {}: {}",
        port.saturating_add(PORT_SEARCH),
        last.map(|e| e.to_string()).unwrap_or_default()
    ))
}

const PAIRED_PAGE: &str = r#"<!doctype html>
<html lang="pt-BR"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="refresh" content="0;url=__DESTINO__">
<title>Argus</title></head>
<body style="font-family:system-ui,sans-serif;background:#0d1b2a;color:#e0e1dd;padding:24px">
<p>Aparelho pareado.</p><p><a href="__DESTINO__" style="color:#e0e1dd">Abrir o Argus</a></p>
</body></html>"#;

fn asset(ct: &'static str, body: impl Into<String>) -> Response {
    (
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "no-cache"),
            (header::CONTENT_SECURITY_POLICY, CSP),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        body.into(),
    )
        .into_response()
}

/// A fonte Geist (binária, muda só com o app: cache longo).
fn font_asset() -> Response {
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CACHE_CONTROL, "max-age=604800"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        GEIST_WOFF2,
    )
        .into_response()
}

#[derive(Deserialize)]
struct ThemeQuery {
    tema: Option<String>,
}

/// Manifest do PWA com as cores do tema pedido (`?tema=oceano|nebulosa|brasa`).
async fn manifest(Query(q): Query<ThemeQuery>) -> Response {
    let (bg, _, _) = theme_colors(q.tema.as_deref());
    let tema = match q.tema.as_deref() {
        Some(t @ ("nebulosa" | "brasa")) => t,
        _ => "oceano",
    };
    asset("application/manifest+json", MANIFEST.replace("__BG__", bg).replace("__TEMA__", tema))
}

/// Ícone com as cores do tema pedido.
async fn icon(Query(q): Query<ThemeQuery>) -> Response {
    let (bg, surface, accent) = theme_colors(q.tema.as_deref());
    asset("image/svg+xml", ICON_SVG.replace("#0d1b2a", bg).replace("#1b263b", surface).replace("#778da9", accent))
}

fn err(code: StatusCode, msg: impl ToString) -> Response {
    (code, Json(json!({ "error": msg.to_string() }))).into_response()
}

fn orch_err(e: crate::agents::orchestrator::OrchestratorError) -> Response {
    use crate::agents::orchestrator::OrchestratorError as E;
    let code = match e {
        E::UnknownTask(_) => StatusCode::NOT_FOUND,
        E::UnknownProvider(_) => StatusCode::BAD_REQUEST,
        E::Busy | E::NoSession | E::Closed | E::NoWorktree => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    err(code, e)
}

async fn list_tasks(State(st): State<AppState>) -> Response {
    Json(st.orch.tasks()).into_response()
}

async fn get_task(State(st): State<AppState>, Path(id): Path<TaskId>) -> Response {
    match st.orch.task(id) {
        Some(t) => {
            let events: Vec<_> = st.orch.history(id).into_iter().filter(|e| !is_hidden_event(e)).collect();
            Json(json!({ "task": t, "events": events })).into_response()
        }
        None => err(StatusCode::NOT_FOUND, "tarefa não encontrada"),
    }
}

#[derive(Deserialize)]
struct ReplyBody {
    message: String,
}

async fn reply(State(st): State<AppState>, Path(id): Path<TaskId>, Json(b): Json<ReplyBody>) -> Response {
    if b.message.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "mensagem vazia");
    }
    // Turno rodando: a mensagem entra no turno vivo, como o Enter do desktop
    // (`Orchestrator::steer`). Provedor que não aceita responde 409, e o
    // celular mostra o motivo em vez de enfileirar em silêncio.
    if st.orch.task(id).is_some_and(|t| t.state.is_active()) {
        return match st.orch.steer(id, &b.message).await {
            Ok(true) => StatusCode::ACCEPTED.into_response(),
            Ok(false) => err(
                StatusCode::CONFLICT,
                "o agente desta conversa não recebe mensagem no meio do turno: espere ele terminar ou pare o turno",
            ),
            Err(e) => orch_err(e),
        };
    }
    match st.orch.reply(id, &b.message) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(e) => orch_err(e),
    }
}

async fn cancel(State(st): State<AppState>, Path(id): Path<TaskId>) -> Response {
    match st.orch.cancel(id) {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(e) => orch_err(e),
    }
}

#[derive(Deserialize)]
struct NewTask {
    project: String,
    provider: String,
    prompt: String,
}

async fn create_task(State(st): State<AppState>, Json(b): Json<NewTask>) -> Response {
    if b.prompt.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "pedido vazio");
    }
    // Só projetos que a IDE já conhece: o celular não escolhe pastas do computador.
    // O chat geral é a exceção: a pasta é do próprio Argus, e o orquestrador força
    // o acesso somente leitura nela (`chat_geral::effective_access`).
    let wanted = path_key(std::path::Path::new(&b.project));
    let p = if crate::chat_geral::is(std::path::Path::new(&b.project)) {
        match crate::chat_geral::ensure() {
            Ok(d) => d,
            Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, &format!("não foi possível criar a pasta do chat geral: {e}")),
        }
    } else {
        let Some(p) = known_projects(&st).into_iter().find(|k| path_key(k) == wanted) else {
            return err(StatusCode::BAD_REQUEST, "projeto desconhecido");
        };
        p
    };
    if !p.is_dir() {
        return err(StatusCode::BAD_REQUEST, "projeto inexistente");
    }
    match st.orch.submit(p.clone(), &b.provider, &b.prompt) {
        Ok(id) => {
            // Pedido que não nasceu no computador: fica marcado como remoto, e
            // vive pela conversa que abriu.
            let agora = crate::mural::agora();
            st.orch.painel().registrar(
                crate::agents::segundo_plano::BackgroundTask::nova(
                    format!("remoto:{id}:{agora}"),
                    None,
                    crate::agents::segundo_plano::Tipo::Turno,
                    crate::agents::segundo_plano::Origem::Remoto,
                    agora,
                )
                .no_projeto(p.to_string_lossy())
                .resumindo(b.prompt.lines().next().unwrap_or("").chars().take(80).collect::<String>())
                .com_metadata(json!({ "conversa": id })),
            );
            (StatusCode::CREATED, Json(json!({ "id": id }))).into_response()
        }
        Err(e) => orch_err(e),
    }
}

#[derive(Deserialize)]
struct OutboxLote {
    items: Vec<crate::db::OutboxIncoming>,
}

#[derive(Deserialize)]
struct CursorQuery {
    cursor: Option<String>,
}

/// Recebe pendências escritas no celular sem rede.
///
/// Difere de `POST /api/tasks` no essencial: **não submete nada**. A pendência
/// entra em `awaiting_review` e espera alguém olhar no computador. O celular
/// escreve sem saber qual projeto nem qual agente; decidir isso é revisão, não
/// transporte.
///
/// O ACK é por item, nunca do lote: um título vazio no meio de dez recusa só
/// aquele, e o aparelho não precisa reenviar os nove que entraram.
async fn outbox_receber(State(st): State<AppState>, Json(lote): Json<OutboxLote>) -> Response {
    use crate::outbox;
    let Some(db) = st.orch.db() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, "sem banco");
    };
    if lote.items.len() > outbox::LOTE_MAX {
        return err(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("envie no máximo {} por vez", outbox::LOTE_MAX),
        );
    }
    let agora = crate::db::now();
    let mut results = Vec::with_capacity(lote.items.len());
    for p in &lote.items {
        // O `local_id` volta sempre, mesmo na recusa: é por ele que o aparelho
        // acha a linha na própria caixa de saída.
        let eco = json!({ "local_id": p.local_id, "idempotency_key": p.idempotency_key });
        let mut linha = eco.as_object().unwrap().clone();
        match outbox::conferir(p) {
            // Recusa de conteúdo: reenviar o mesmo texto daria o mesmo não.
            Err(r) => {
                linha.insert("ok".into(), false.into());
                linha.insert("retryable".into(), false.into());
                linha.insert("error".into(), r.motivo().into());
            }
            Ok(()) => match db.outbox_receive(p, agora) {
                Ok(r) => {
                    linha.insert("ok".into(), true.into());
                    linha.insert("id".into(), r.id.into());
                    linha.insert("state".into(), r.state.clone().into());
                    linha.insert("received_at".into(), r.received_at.into());
                }
                // Falha deste lado (banco velho sem a tabela, disco cheio) não é
                // recusa da pendência: o aparelho tem que tentar de novo, senão
                // um tropeço passageiro aqui apaga a anotação de alguém.
                Err(e) => {
                    tracing::warn!("outbox: falha ao gravar pendência do celular: {e}");
                    linha.insert("ok".into(), false.into());
                    linha.insert("retryable".into(), true.into());
                    linha.insert("error".into(), "o computador não conseguiu gravar agora".into());
                }
            },
        }
        results.push(Value::Object(linha));
    }
    (StatusCode::OK, Json(json!({ "results": results }))).into_response()
}

/// O que mudou desde o cursor do aparelho — para ele pintar o estado de cada
/// pendência sem rebaixar tudo de novo.
async fn outbox_novidades(State(st): State<AppState>, Query(q): Query<CursorQuery>) -> Response {
    use crate::outbox;
    let Some(db) = st.orch.db() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, "sem banco");
    };
    match db.outbox_since(outbox::ler_cursor(q.cursor.as_deref()), outbox::LOTE_MAX) {
        Ok(itens) => {
            // Cursor só avança com o que foi entregue: sem item, o antigo vale.
            let cursor = itens
                .last()
                .map(outbox::escrever_cursor)
                .or(q.cursor)
                .unwrap_or_else(|| "0.0".into());
            Json(json!({ "items": itens, "cursor": cursor })).into_response()
        }
        Err(e) => {
            tracing::warn!("outbox: falha ao ler novidades: {e}");
            err(StatusCode::INTERNAL_SERVER_ERROR, "falha ao ler")
        }
    }
}

#[derive(Deserialize)]
struct AllowDenied {
    project: String,
    tool: String,
    command: String,
}

/// "Liberar este comando neste projeto", pelo celular: acrescenta o comando
/// negado à lista "Comandos permitidos ao agente" do projeto, como no
/// computador. Só projetos que a IDE já conhece, e só comandos de shell de uma
/// linha (`pattern_for_denied`). Vale a partir do próximo turno.
async fn allow_denied(State(st): State<AppState>, Json(b): Json<AllowDenied>) -> Response {
    let wanted = path_key(std::path::Path::new(&b.project));
    let Some(p) = known_projects(&st).into_iter().find(|k| path_key(k) == wanted) else {
        return err(StatusCode::BAD_REQUEST, "projeto desconhecido");
    };
    let Some(pattern) = crate::permissions::pattern_for_denied(&b.tool, &b.command) else {
        return err(StatusCode::BAD_REQUEST, "este tipo de ferramenta não pode ser liberado por aqui");
    };
    let res = tokio::task::spawn_blocking(move || {
        let mut list = crate::procs::allowed_commands(&p);
        if !list.contains(&pattern) {
            list.push(pattern);
            crate::procs::set_allowed_commands(&p, list)?;
        }
        anyhow::Ok(crate::procs::allowed_commands(&p))
    })
    .await;
    match res {
        Ok(Ok(list)) => Json(json!({ "commands": list })).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct Upload {
    /// Conversa já existente; vazio = anexo de uma conversa nova (vai para `novo/<draft>`).
    #[serde(default)]
    task: Option<TaskId>,
    #[serde(default)]
    draft: Option<String>,
    name: String,
    /// Conteúdo em base64.
    data: String,
}

/// Grava um anexo vindo do celular na pasta de anexos do Argus e devolve o
/// caminho, que o aparelho cita no bloco de anexos do pedido. O agente só
/// recebe a pasta daquela conversa (`attachments::dirs_for`).
async fn upload(State(st): State<AppState>, Json(b): Json<Upload>) -> Response {
    if b.task.is_some_and(|id| st.orch.task(id).is_none()) {
        return err(StatusCode::NOT_FOUND, "tarefa não encontrada");
    }
    let max = crate::attachments::MAX_BYTES;
    // 4 caracteres de base64 = 3 bytes: recusa antes de decodificar.
    if b.data.len() / 4 * 3 > max + 3 {
        return err(StatusCode::PAYLOAD_TOO_LARGE, format!("{}: anexo acima de {} MB.", b.name, max / 1024 / 1024));
    }
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b.data.trim()) else {
        return err(StatusCode::BAD_REQUEST, format!("{}: conteúdo inválido.", b.name));
    };
    let name = b.name.clone();
    let res = tokio::task::spawn_blocking(move || {
        crate::attachments::save(&crate::attachments::root(), b.task, b.draft.as_deref(), &name, &bytes)
    })
    .await;
    match res {
        Ok(Ok((path, size))) => (StatusCode::CREATED, Json(json!({ "path": path, "size": size }))).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Chave de comparação de caminhos (barras e maiúsculas não importam).
fn path_key(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// Projetos da pasta raiz aberta na IDE mais os das tarefas existentes, sem repetir.
fn known_projects(st: &AppState) -> Vec<std::path::PathBuf> {
    let mut v = st.projects.read().unwrap().clone();
    v.extend(st.orch.tasks().into_iter().map(|t| t.project));
    let mut seen = std::collections::HashSet::new();
    v.retain(|p| seen.insert(path_key(p)));
    v
}

/// Rota `/mcp`: o Argus servindo as próprias fontes por MCP (ver
/// [`crate::mcp_server`]). Mesmo token das outras rotas, mesmo `127.0.0.1`.
///
/// O corpo é uma mensagem JSON-RPC ou um lote delas. Notificação (mensagem sem
/// `id`) não gera resposta: um lote só de notificações sai como `202`, com
/// corpo vazio, que é o que o protocolo pede.
async fn mcp(State(st): State<AppState>, body: String) -> Response {
    let Ok(v) = serde_json::from_str::<Value>(&body) else {
        // -32700: JSON inválido. Sem `id`, porque não deu para ler qual era.
        return Json(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "JSON inválido" } })).into_response();
    };
    let cofre = st.cofre.read().unwrap().clone();
    let ctx = crate::mcp_server::McpCtx::new(known_projects(&st), cofre);
    match &v {
        Value::Array(msgs) => {
            let mut out: Vec<Value> = Vec::new();
            for m in msgs {
                if let Some(r) = crate::mcp_server::handle(m, &ctx).await {
                    out.push(r);
                }
            }
            if out.is_empty() {
                return StatusCode::ACCEPTED.into_response();
            }
            Json(Value::Array(out)).into_response()
        }
        _ => match crate::mcp_server::handle(&v, &ctx).await {
            Some(r) => Json(r).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
    }
}

/// Projetos conhecidos: `[{ "name", "path" }]`, por nome, com o chat geral na
/// frente (`"chat_geral": true`): conversa fora de projeto, somente leitura.
async fn projects(State(st): State<AppState>) -> Response {
    let chat = crate::chat_geral::dir();
    let mut v: Vec<Value> = known_projects(&st)
        .into_iter()
        .filter(|p| !crate::chat_geral::is(p))
        .map(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned());
            json!({ "name": name, "path": p })
        })
        .collect();
    v.sort_by_key(|p| p["name"].as_str().unwrap_or_default().to_lowercase());
    v.insert(0, json!({ "name": "Chat geral", "path": chat, "chat_geral": true }));
    Json(v).into_response()
}

/// Provedores de agente disponíveis: `[{ "id", "name" }]`.
async fn providers(State(st): State<AppState>) -> Response {
    let v: Vec<Value> = st.orch.providers().into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
    Json(v).into_response()
}

/// Tabela de preços usada no custo "equivalente em API" (a mesma das métricas da IDE).
async fn pricing() -> Response {
    let p = crate::metrics::Pricing::default_path().map(|p| crate::metrics::Pricing::load(&p)).unwrap_or_default();
    Json(p).into_response()
}

/// Servidores em execução vinculados a sessões e terminais.
async fn servers_list() -> Response {
    Json(crate::procs::tracker().servers()).into_response()
}

/// Derruba um servidor rastreado (o processo e os filhos). Devolve a lista atualizada.
async fn server_kill(Path(pid): Path<u32>) -> Response {
    let tracker = crate::procs::tracker();
    // Vale para o servidor e para o túnel que publica a porta dele.
    if !tracker.can_kill(pid) {
        return err(StatusCode::NOT_FOUND, "servidor não encontrado");
    }
    match tokio::task::spawn_blocking(move || crate::procs::tracker().kill(pid)).await {
        Ok(Ok(())) => Json(tracker.servers()).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn autowork_of(st: &AppState) -> Result<AutoWork, Response> {
    st.aw.read().unwrap().clone().ok_or_else(|| err(StatusCode::NOT_FOUND, "auto-work indisponível"))
}

/// Configuração por projeto + execuções em andamento.
async fn autowork_get(State(st): State<AppState>) -> Response {
    let aw = match autowork_of(&st) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let settings: Vec<Value> =
        aw.all_settings().into_iter().map(|(p, s)| json!({ "project": p, "settings": s })).collect();
    Json(json!({ "settings": settings, "runs": aw.all_status() })).into_response()
}

#[derive(Deserialize)]
struct AutoWorkToggle {
    project: String,
    enabled: bool,
}

async fn autowork_set(State(st): State<AppState>, Json(b): Json<AutoWorkToggle>) -> Response {
    let aw = match autowork_of(&st) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let p = std::path::PathBuf::from(&b.project);
    aw.set_enabled(&p, b.enabled);
    Json(json!({ "project": p, "settings": aw.settings(&p) })).into_response()
}

async fn autowork_action(State(st): State<AppState>, Path((id, action)): Path<(TaskId, String)>) -> Response {
    let aw = match autowork_of(&st) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let ok = match action.as_str() {
        "start" => aw.start_task(id),
        "pause" => aw.pause(id),
        "resume" => aw.resume(id),
        "stop" => aw.stop(id),
        _ => return err(StatusCode::BAD_REQUEST, "ação inválida"),
    };
    if ok {
        StatusCode::ACCEPTED.into_response()
    } else {
        err(StatusCode::CONFLICT, "auto-work não está nesse estado")
    }
}

/// Converte evento do orquestrador em JSON para o WebSocket.
pub fn event_json(ev: &OrchestratorEvent) -> Value {
    match ev {
        OrchestratorEvent::StateChanged { task, state } => json!({ "type": "state", "task": task, "state": state }),
        OrchestratorEvent::Agent { task, event } => json!({ "type": "agent", "task": task, "event": event }),
        OrchestratorEvent::Stderr { task, line } => json!({ "type": "stderr", "task": task, "line": line }),
        OrchestratorEvent::AutoWork(e) => json!({ "type": "autowork", "task": e.task, "autowork": e }),
        OrchestratorEvent::Removed { task } => json!({ "type": "removed", "task": task }),
        OrchestratorEvent::Mural { claim, conflicts } => json!({ "type": "mural", "task": claim.task, "claim": claim, "conflicts": conflicts }),
    }
}

async fn stream(State(st): State<AppState>, ws: WebSocketUpgrade) -> Response {
    let rx = st.orch.subscribe();
    let notices = st.notices.subscribe();
    let token = st.token.clone();
    let initial = token.read().unwrap().clone();
    let stopped = st.stopped.clone();
    ws.on_upgrade(move |sock| ws_loop(sock, rx, notices, token, initial, stopped))
}

async fn ws_loop(
    mut sock: WebSocket,
    mut rx: broadcast::Receiver<OrchestratorEvent>,
    mut notices: broadcast::Receiver<Value>,
    token: Arc<RwLock<String>>,
    initial: String,
    mut stopped: watch::Receiver<bool>,
) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(5));
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => {
                    let hidden = match &ev {
                        OrchestratorEvent::Stderr { line, .. } => hidden_notice(line),
                        OrchestratorEvent::Agent { event, .. } => is_hidden_event(event),
                        _ => false,
                    };
                    if hidden { continue; }
                    if sock.send(Message::Text(event_json(&ev).to_string().into())).await.is_err() { break; }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    // cliente atrasou: pede para recarregar
                    if sock.send(Message::Text(json!({"type":"resync"}).to_string().into())).await.is_err() { break; }
                }
                Err(_) => break,
            },
            notice = notices.recv() => match notice {
                Ok(v) => {
                    if sock.send(Message::Text(v.to_string().into())).await.is_err() { break; }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            },
            msg = sock.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
            _ = tick.tick() => {
                // token revogado: encerra conexões abertas
                if *token.read().unwrap() != initial { break; }
                // sinal de vida: o cliente reconecta se parar de receber
                if sock.send(Message::Text(json!({"type":"ping"}).to_string().into())).await.is_err() { break; }
            }
            // servidor desligado na IDE: quem está conectado cai na hora
            _ = stopped.changed() => break,
        }
    }
    let _ = sock.send(Message::Close(None)).await;
}

fn router(st: AppState) -> Router {
    let protected = Router::new()
        .route("/", get(|| async { asset("text/html; charset=utf-8", INDEX_HTML) }))
        .route("/app.js", get(|| async { asset("application/javascript; charset=utf-8", APP_JS) }))
        .route("/style.css", get(|| async { asset("text/css; charset=utf-8", STYLE_CSS) }))
        .route("/geist.woff2", get(|| async { font_asset() }))
        .route("/manifest.webmanifest", get(manifest))
        .route("/icon.svg", get(icon))
        .route("/api/tasks", get(list_tasks).post(create_task))
        .route("/api/projects", get(projects))
        .route("/mcp", post(mcp))
        .route("/api/providers", get(providers))
        .route("/api/pricing", get(pricing))
        .route("/api/servers", get(servers_list))
        .route("/api/servers/{pid}/kill", post(server_kill))
        .route("/api/tasks/{id}", get(get_task))
        .route("/api/tasks/{id}/reply", post(reply))
        .route("/api/tasks/{id}/cancel", post(cancel))
        .route("/api/stream", get(stream))
        .route("/api/autowork", get(autowork_get).post(autowork_set))
        .route("/api/tasks/{id}/autowork/{action}", post(autowork_action))
        // Anexo do celular: base64 de até 8 MB cabe em ~11 MB de corpo.
        .route("/api/uploads", post(upload).layer(DefaultBodyLimit::max(12 * 1024 * 1024)))
        .route("/api/permissions/allow", post(allow_denied))
        .route("/api/v1/mobile/outbox", get(outbox_novidades).post(outbox_receber))
        .route_layer(middleware::from_fn_with_state(st.clone(), auth));
    // Fora do `auth`: `/pair` cria o cookie, e a tela inicial é por onde se chega
    // até ele (colando o link ou lendo o QR code) quando ainda não há cookie.
    Router::new()
        .route("/pair", get(pair))
        .route("/entrada", get(|| async { entrada("text/html; charset=utf-8", ENTRADA_HTML) }))
        .route("/entrada.js", get(|| async { entrada("application/javascript; charset=utf-8", ENTRADA_JS) }))
        .merge(protected)
        .with_state(st)
}

struct Running {
    shutdown: oneshot::Sender<()>,
    stopped: watch::Sender<bool>,
    port: u16,
    exposure: Exposure,
    /// Base HTTPS publicada pelo Tailscale (`https://host.tailnet.ts.net`), quando houver.
    public_url: Option<String>,
}

/// Servidor remoto. Desligado até `start`.
pub struct RemoteServer {
    token: Arc<RwLock<String>>,
    running: Mutex<Option<Running>>,
    /// IP escolhido pelo usuário (None = automático).
    host: RwLock<Option<String>>,
    /// Controlador do auto-work exposto pela API (opcional).
    aw: Arc<RwLock<Option<AutoWork>>>,
    /// Projetos da pasta raiz aberta na IDE (os únicos onde o celular cria conversa).
    projects: Arc<RwLock<Vec<std::path::PathBuf>>>,
    /// Avisos repassados a todos os celulares conectados em `/api/stream`.
    notices: broadcast::Sender<Value>,
    /// Cofre da IDE: a rota `/mcp` usa as credenciais no processo do Argus.
    cofre: Arc<RwLock<Option<crate::cofre::Cofre>>>,
}

impl Default for RemoteServer {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteServer {
    pub fn new() -> Self {
        Self { token: Arc::new(RwLock::new(new_token())), running: Mutex::new(None), host: RwLock::new(None), aw: Arc::new(RwLock::new(None)), projects: Arc::new(RwLock::new(Vec::new())), notices: broadcast::channel(64).0, cofre: Arc::new(RwLock::new(None)) }
    }

    /// Liga o cofre de credenciais à rota `/mcp` (o segredo fica no Argus).
    pub fn set_cofre(&self, cofre: crate::cofre::Cofre) {
        *self.cofre.write().unwrap() = Some(cofre);
    }

    /// Informa os projetos da pasta raiz aberta na IDE (`/api/projects`).
    pub fn set_projects(&self, projects: Vec<std::path::PathBuf>) {
        *self.projects.write().unwrap() = projects;
    }

    /// Envia um aviso (JSON com `type`) aos celulares conectados em `/api/stream`.
    /// Sem ninguém conectado, o aviso se perde (não há fila).
    pub fn notify(&self, notice: Value) {
        let _ = self.notices.send(notice);
    }

    /// Liga os endpoints de auto-work (`/api/autowork`).
    pub fn set_autowork(&self, aw: AutoWork) {
        *self.aw.write().unwrap() = Some(aw);
    }

    pub fn is_running(&self) -> bool {
        self.running.lock().unwrap().is_some()
    }

    /// Inicia o servidor na porta dada (0 = porta livre). Se a porta pedida estiver ocupada
    /// (por exemplo, por outra cópia do Argus), usa a porta livre mais próxima acima dela; a
    /// porta de fato usada vem em `RemoteInfo`. Se já rodando, reinicia.
    ///
    /// Com `Exposure::Tailnet` ou `Funnel`, escuta só em 127.0.0.1 e manda o Tailscale
    /// publicar a porta em HTTPS — ligado aqui e desligado no `stop`, nunca antes. Se o
    /// Tailscale recusar, o servidor é derrubado junto: ninguém fica com uma porta aberta
    /// sem a publicação que o usuário pediu.
    pub async fn start(&self, orch: Orchestrator, port: u16, exposure: Exposure) -> anyhow::Result<RemoteInfo> {
        self.stop();
        let listener = bind_nearest(port, exposure.via_tailscale()).await?;
        let port = listener.local_addr()?.port();
        let public_url = if exposure.via_tailscale() {
            let url = tokio::task::spawn_blocking(move || tailscale::expose(exposure, port)).await??;
            Some(url)
        } else {
            None
        };
        let (stopped, stopped_rx) = watch::channel(false);
        let app = router(AppState {
            orch,
            aw: self.aw.clone(),
            token: self.token.clone(),
            projects: self.projects.clone(),
            stopped: stopped_rx,
            notices: self.notices.clone(),
            cofre: self.cofre.clone(),
        });
        let (tx, rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let r = axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
            if let Err(e) = r {
                tracing::warn!("servidor remoto: {e}");
            }
        });
        *self.running.lock().unwrap() = Some(Running { shutdown: tx, stopped, port, exposure, public_url: public_url.clone() });
        // A URL pública entra porque é endereço, não credencial: o token de
        // pareamento vai noutro parâmetro e nunca nesta string.
        crate::audit::log(
            crate::audit::Event::new(crate::audit::ActorType::User, crate::audit::Origin::Desktop, "remoto.ligou")
                .resource("servidor", "remoto")
                .decision(crate::audit::Decision::Allowed)
                .detail("porta", port as i64)
                .detail("exposicao", format!("{exposure:?}"))
                .detail("url_publica", public_url.unwrap_or_default()),
        );
        self.info()
    }

    pub fn stop(&self) {
        let Some(r) = self.running.lock().unwrap().take() else { return };
        crate::audit::log(
            crate::audit::Event::new(crate::audit::ActorType::User, crate::audit::Origin::Desktop, "remoto.desligou")
                .resource("servidor", "remoto")
                .decision(crate::audit::Decision::Allowed)
                .detail("porta", r.port as i64),
        );
        let _ = r.stopped.send(true);
        let _ = r.shutdown.send(());
        // Tira a publicação junto com o servidor: a URL HTTPS não sobrevive ao desligar.
        tailscale::unexpose(r.exposure);
    }

    /// Revoga o token atual (todos os aparelhos pareados perdem acesso) e gera outro.
    pub fn regenerate_token(&self) -> anyhow::Result<RemoteInfo> {
        *self.token.write().unwrap() = new_token();
        // Revogação (7.2, 7º item). Nem o token velho nem o novo entram.
        crate::audit::log(
            crate::audit::Event::new(crate::audit::ActorType::User, crate::audit::Origin::Desktop, "remoto.revogou")
                .resource("politica", "token_pareamento")
                .decision(crate::audit::Decision::Allowed)
                .detail("efeito", "todos os aparelhos pareados perderam acesso"),
        );
        self.info()
    }

    /// Fixa o IP usado na URL (None = automático) e devolve a nova info.
    pub fn set_host(&self, host: Option<String>) -> anyhow::Result<RemoteInfo> {
        *self.host.write().unwrap() = host;
        self.info()
    }

    /// URL + QR atuais (erro se parado).
    ///
    /// Publicado pelo Tailscale, o pareamento vai pela URL HTTPS e o IP escolhido à mão
    /// não entra na conta — quem resolve o nome é o Tailscale.
    pub fn info(&self) -> anyhow::Result<RemoteInfo> {
        let (port, exposure, public_url) = {
            let g = self.running.lock().unwrap();
            let r = g.as_ref().ok_or_else(|| anyhow::anyhow!("servidor parado"))?;
            (r.port, r.exposure, r.public_url.clone())
        };
        let token = self.token.read().unwrap().clone();
        let (url, host) = match &public_url {
            Some(base) => (format!("{base}/pair?token={token}"), base.trim_start_matches("https://").to_string()),
            None => {
                let host = self.host.read().unwrap().clone().unwrap_or_else(|| lan_ip().to_string());
                (format!("http://{host}:{port}/pair?token={token}"), host)
            }
        };
        Ok(RemoteInfo { qr_svg: qr_svg(&url)?, url, port, host, hosts: lan_addrs(), exposure, tailscale: tailscale::status() })
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn http(port: u16, req: String) -> String {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).await.unwrap();
        String::from_utf8_lossy(&out).into_owned()
    }

    fn get(path: &str, extra: &str) -> String {
        format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n{extra}\r\n")
    }

    #[test]
    fn classifies_and_ranks_addrs() {
        let c = |s: &str, i: &str| classify(s.parse().unwrap(), i);
        assert_eq!(c("192.168.0.5", "Wi-Fi"), Some(AddrKind::Lan));
        assert_eq!(c("172.20.1.1", "vEthernet (WSL)"), Some(AddrKind::Virtual));
        assert_eq!(c("26.1.2.3", "Radmin VPN"), Some(AddrKind::Virtual));
        assert_eq!(c("100.101.1.1", "Tailscale"), Some(AddrKind::Tailscale));
        assert_eq!(c("127.0.0.1", "lo"), None);
        assert_eq!(c("169.254.1.1", "Ethernet"), None);
        assert_eq!(c("8.8.8.8", "Ethernet"), None);
        let a = |ip: &str, kind| LanAddr { ip: ip.into(), iface: "x".into(), kind };
        let r = rank(vec![a("26.0.0.1", AddrKind::Virtual), a("100.64.0.1", AddrKind::Tailscale), a("10.0.0.2", AddrKind::Lan), a("192.168.1.2", AddrKind::Lan)]);
        let ips: Vec<_> = r.iter().map(|x| x.ip.as_str()).collect();
        assert_eq!(ips, ["192.168.1.2", "10.0.0.2", "100.64.0.1", "26.0.0.1"]);
    }

    #[test]
    fn token_and_qr() {
        let t = new_token();
        assert_eq!(t.len(), 43);
        assert_ne!(t, new_token());
        assert!(qr_svg("http://1.2.3.4:1/pair?token=abc").unwrap().contains("<svg"));
        assert!(ct_eq(b"abc", b"abc") && !ct_eq(b"abc", b"abd") && !ct_eq(b"a", b"ab"));
    }

    #[test]
    fn parses_bearer_and_cookie() {
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, "Bearer xyz".parse().unwrap());
        assert_eq!(token_from_headers(&h).as_deref(), Some("xyz"));
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, format!("a=1; {COOKIE}=tok; b=2").parse().unwrap());
        assert_eq!(token_from_headers(&h).as_deref(), Some("tok"));
    }


    #[tokio::test]
    async fn busy_port_falls_back_to_the_nearest_free_one() {
        let taken = bind_nearest(0, false).await.unwrap();
        let busy = taken.local_addr().unwrap().port();
        let l = bind_nearest(busy, false).await.unwrap();
        let got = l.local_addr().unwrap().port();
        assert!(got > busy && got <= busy.saturating_add(PORT_SEARCH), "{busy} -> {got}");
    }
    #[tokio::test]
    async fn auth_flow() {
        let srv = RemoteServer::new();
        let orch = Orchestrator::new(vec![]);
        let info = srv.start(orch, 0, Exposure::Lan).await.unwrap();
        assert!(info.qr_svg.contains("<svg"));
        let port = info.port;
        let token = srv.token.read().unwrap().clone();

        // sem token
        assert!(http(port, get("/api/tasks", "")).await.starts_with("HTTP/1.1 401"));
        assert!(http(port, get("/", "")).await.starts_with("HTTP/1.1 401"));
        // token errado
        assert!(http(port, get("/api/tasks", "Authorization: Bearer nope\r\n")).await.starts_with("HTTP/1.1 401"));
        assert!(http(port, get("/pair?token=nope", "")).await.starts_with("HTTP/1.1 401"));
        // bearer certo
        let r = http(port, get("/api/tasks", &format!("Authorization: Bearer {token}\r\n"))).await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(r.ends_with("[]"));
        // pareamento define cookie
        let r = http(port, get(&format!("/pair?token={token}"), "")).await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(r.contains("HttpOnly"));
        let ck = format!("Cookie: {COOKIE}={token}\r\n");
        assert!(http(port, get("/", &ck)).await.starts_with("HTTP/1.1 200"));
        assert!(http(port, get("/api/tasks/99", &ck)).await.starts_with("HTTP/1.1 404"));
        // revogação
        srv.regenerate_token().unwrap();
        assert!(http(port, get("/", &ck)).await.starts_with("HTTP/1.1 401"));
        srv.stop();
    }

    fn post(path: &str, extra: &str, body: &str) -> String {
        format!(
            "POST {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{extra}\r\n{body}",
            body.len()
        )
    }

    /// Pedido de upgrade para WebSocket; devolve só a primeira linha da resposta.
    async fn ws_status(port: u16, extra: &str) -> String {
        let req = format!(
            "GET /api/stream HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{extra}\r\n"
        );
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(req.as_bytes()).await.unwrap();
        let mut buf = [0u8; 64];
        let n = s.read(&mut buf).await.unwrap();
        String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or_default().to_string()
    }

    #[tokio::test]
    async fn every_route_requires_the_token() {
        let srv = RemoteServer::new();
        let port = srv.start(Orchestrator::new(vec![]), 0, Exposure::Lan).await.unwrap().port;
        let token = srv.token.read().unwrap().clone();
        let gets = [
            "/", "/app.js", "/style.css", "/manifest.webmanifest", "/icon.svg", "/api/tasks", "/api/tasks/1", "/api/projects",
            "/api/providers", "/api/pricing", "/api/servers", "/api/autowork", "/api/stream",
            "/api/v1/mobile/outbox",
        ];
        for path in gets {
            for extra in ["", "Authorization: Bearer errado\r\n", "Cookie: argus_token=errado\r\n"] {
                let r = http(port, get(path, extra)).await;
                assert!(r.starts_with("HTTP/1.1 401"), "GET {path}: {r}");
                assert!(!r.contains(&token), "GET {path} vazou o token");
            }
        }
        let posts = [
            "/api/tasks", "/api/tasks/1/reply", "/api/tasks/1/cancel", "/api/autowork", "/api/tasks/1/autowork/pause", "/api/servers/1/kill",
            "/api/uploads", "/api/permissions/allow", "/mcp", "/api/v1/mobile/outbox",
        ];
        for path in posts {
            let r = http(port, post(path, "", "{}")).await;
            assert!(r.starts_with("HTTP/1.1 401"), "POST {path}: {r}");
        }
        // WebSocket: sem token não faz o upgrade; com token, faz.
        assert!(ws_status(port, "").await.starts_with("HTTP/1.1 401"));
        assert!(ws_status(port, "Cookie: argus_token=errado\r\n").await.starts_with("HTTP/1.1 401"));
        assert!(ws_status(port, &format!("Cookie: {COOKIE}={token}\r\n")).await.starts_with("HTTP/1.1 101"));
        srv.stop();
    }

    /// A caixa de saída do celular pelo fio: ACK por item, reenvio que não
    /// duplica e — o que mais importa — pendência recebida **não vira tarefa**.
    #[tokio::test]
    async fn the_mobile_outbox_acks_each_item_and_starts_nothing() {
        let srv = RemoteServer::new();
        let db = crate::db::Db::open_in_memory().unwrap();
        let orch = Orchestrator::with_db(vec![], Some(db));
        let port = srv.start(orch.clone(), 0, Exposure::Lan).await.unwrap().port;
        let auth = format!("Cookie: {}={}\r\n", COOKIE, srv.token.read().unwrap());

        let corpo = r#"{"items":[
            {"idempotency_key":"k1","local_id":"l1","device_id":"d1","payload_version":1,
             "title":"arrumar o rodapé","body":"no celular","created_at_device":1},
            {"idempotency_key":"k2","local_id":"l2","device_id":"d1","payload_version":1,
             "title":"   "}
        ]}"#;
        let r = http(port, post("/api/v1/mobile/outbox", &auth, corpo)).await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        // O item bom entrou aguardando revisão; o de título vazio foi recusado
        // sozinho, sem derrubar o lote.
        assert!(r.contains(r#""local_id":"l1""#) && r.contains(r#""state":"awaiting_review""#), "{r}");
        assert!(r.contains(r#""local_id":"l2""#) && r.contains("sem título"), "{r}");
        // Recusa de conteúdo é final: o aparelho não deve reenviar para sempre.
        assert!(r.contains(r#""retryable":false"#), "{r}");

        // Nada foi submetido: a caixa de entrada não executa.
        assert!(orch.tasks().is_empty(), "a pendência virou tarefa sozinha");

        // Reenvio do mesmo lote (rede caiu no ACK): continua uma só pendência.
        let r2 = http(port, post("/api/v1/mobile/outbox", &auth, corpo)).await;
        assert!(r2.starts_with("HTTP/1.1 200"), "{r2}");
        let guardadas = orch.db().unwrap().outbox_list(None, 10).unwrap();
        assert_eq!(guardadas.len(), 1);
        assert_eq!(guardadas[0].title, "arrumar o rodapé");

        // As novidades a partir do zero trazem a pendência e um cursor novo.
        let n = http(port, get("/api/v1/mobile/outbox?cursor=0.0", &auth)).await;
        assert!(n.starts_with("HTTP/1.1 200"), "{n}");
        srv.stop();
    }

    /// A rota `/mcp` pelo fio: aperto de mão, catálogo e uma chamada de
    /// ferramenta, com o mesmo token das outras rotas. Notificação sai `202`
    /// sem corpo, e JSON quebrado vira erro de protocolo, não 500.
    #[tokio::test]
    async fn mcp_route_speaks_json_rpc() {
        let srv = RemoteServer::new();
        let port = srv.start(Orchestrator::new(vec![]), 0, Exposure::Lan).await.unwrap().port;
        let token = srv.token.read().unwrap().clone();
        let auth = format!("Authorization: Bearer {token}\r\n");
        let pedir = |body: String| {
            let auth = auth.clone();
            async move { http(port, post("/mcp", &auth, &body)).await }
        };

        let r = pedir(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }).to_string()).await;
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(r.contains(crate::mcp_server::PROTOCOL_VERSION), "{r}");

        let r = pedir(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string()).await;
        assert!(r.contains("memoria_buscar") && r.contains("mural_postar"), "{r}");

        let r = pedir(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "mural_postar", "arguments": { "texto": "pelo fio", "de": "teste" } } }).to_string()).await;
        assert!(r.contains("postado para todos"), "{r}");

        // Notificação: aceita e cala.
        let r = pedir(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string()).await;
        assert!(r.starts_with("HTTP/1.1 202"), "{r}");

        let r = pedir("{isto não é json".into()).await;
        assert!(r.starts_with("HTTP/1.1 200") && r.contains("-32700"), "{r}");
        srv.stop();
    }

    /// A tela inicial é a única página servida sem cookie, porque é por onde se
    /// chega ao pareamento. Ela não pode virar uma porta dos fundos: nada do que
    /// o servidor guarda sai nela, e o 401 aponta para ela.
    #[tokio::test]
    async fn the_entry_screen_is_served_without_a_token() {
        let srv = RemoteServer::new();
        let port = srv.start(Orchestrator::new(vec![]), 0, Exposure::Lan).await.unwrap().port;
        let token = srv.token.read().unwrap().clone();
        for path in ["/entrada", "/entrada?camera=1", "/entrada.js"] {
            for extra in ["", "Cookie: argus_token=errado\r\n"] {
                let r = http(port, get(path, extra)).await;
                assert!(r.starts_with("HTTP/1.1 200"), "GET {path}: {r}");
                assert!(!r.contains(&token), "GET {path} vazou o token");
                assert!(!r.contains("Set-Cookie"), "GET {path} criou cookie sem pareamento");
            }
        }
        // O script precisa da CSP própria, senão o leitor de QR code não roda.
        let js = http(port, get("/entrada.js", "")).await;
        assert!(js.contains("script-src 'self'"), "sem script-src na CSP: {js}");
        assert!(js.contains("BarcodeDetector"));
        // E a tela de "não autorizado" leva até ela, com e sem a câmera.
        let negado = http(port, get("/", "")).await;
        assert!(negado.starts_with("HTTP/1.1 401"));
        assert!(negado.contains("/entrada?camera=1"), "o 401 não oferece a câmera: {negado}");
        assert!(negado.contains("href=\"/entrada\""), "o 401 não leva à tela inicial: {negado}");
        srv.stop();
    }

    #[tokio::test]
    async fn stopping_the_server_closes_open_websockets() {
        let srv = RemoteServer::new();
        let port = srv.start(Orchestrator::new(vec![]), 0, Exposure::Lan).await.unwrap().port;
        let token = srv.token.read().unwrap().clone();
        let req = format!(
            "GET /api/stream HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nCookie: {COOKIE}={token}\r\n\r\n"
        );
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        s.write_all(req.as_bytes()).await.unwrap();
        let mut buf = [0u8; 512];
        let n = s.read(&mut buf).await.unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 101"));
        srv.stop();
        // O servidor fecha a conexão sozinho (sem isso o read ficaria parado para sempre).
        let closed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            let mut rest = Vec::new();
            let _ = s.read_to_end(&mut rest).await;
        })
        .await;
        assert!(closed.is_ok(), "o WebSocket continuou aberto depois de desligar o servidor");
        // E a porta deixa de aceitar conexões novas.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err());
    }

    #[tokio::test]
    async fn unauthorized_page_is_clear_and_leaks_nothing() {
        let srv = RemoteServer::new();
        let port = srv.start(Orchestrator::new(vec![]), 0, Exposure::Lan).await.unwrap().port;
        let token = srv.token.read().unwrap().clone();
        let missing = http(port, get("/pair", "")).await;
        let wrong = http(port, get("/pair?token=errado", "")).await;
        let empty = http(port, get("/pair?token=", "")).await;
        let home = http(port, get("/", "")).await;
        for r in [&missing, &wrong, &empty, &home] {
            assert!(r.starts_with("HTTP/1.1 401"), "{r}");
            assert!(r.contains("text/html") && r.contains("Não autorizado"));
            assert!(!r.to_ascii_lowercase().contains("set-cookie") && !r.contains(&token) && !r.contains("errado"));
        }
        // Token ausente e token errado dão exatamente a mesma página.
        let body = |r: &str| r.split("\r\n\r\n").nth(1).unwrap_or_default().to_string();
        assert_eq!(body(&missing), body(&wrong));
        // Pareamento certo: cookie e redirecionamento sem o token no endereço.
        let ok = http(port, get(&format!("/pair?token={token}"), "")).await;
        assert!(ok.starts_with("HTTP/1.1 200") && ok.contains("url=/?pareado=1") && ok.contains("SameSite=Lax"), "{ok}");
        assert!(!ok.contains("app=1"), "pareamento pelo navegador não marca o aplicativo");
        // Pareamento pelo aplicativo do celular: só o valor exato "1" é aceito.
        let app = http(port, get(&format!("/pair?token={token}&app=1"), "")).await;
        assert!(app.contains("url=/?pareado=1&app=1"), "{app}");
        let outro = http(port, get(&format!("/pair?token={token}&app=%3Cx%3E"), "")).await;
        assert!(outro.contains("url=/?pareado=1\"") && !outro.contains("app="), "{outro}");
        srv.stop();
    }

    /// O caminho do QR inteiro: ler o código, parear e navegar com o cookie.
    ///
    /// O teste acima confere que a resposta do `/pair` *diz* `SameSite=Lax`; aqui
    /// o cookie devolvido é reaproveitado numa navegação seguinte, que é onde
    /// dava "Não autorizado" quando ele era `Strict` (o navegador do celular não
    /// manda cookie `Strict` quando o link vem da câmera ou de outro aplicativo).
    #[tokio::test]
    async fn qr_cookie_authorizes_next_navigation() {
        let srv = RemoteServer::new();
        let port = srv.start(Orchestrator::new(vec![]), 0, Exposure::Lan).await.unwrap().port;
        let token = srv.token.read().unwrap().clone();

        let paired = http(port, get(&format!("/pair?token={token}"), "")).await;
        let set = paired
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
            .map(|l| l.split_once(':').unwrap().1.trim().to_string())
            .expect("o pareamento tem de devolver um cookie");

        // `Lax` é o que faz a navegação vinda da câmera levar o cookie.
        assert!(set.contains("SameSite=Lax"), "{set}");
        assert!(!set.contains("SameSite=Strict"), "{set}");
        // Sem `HttpOnly` o token ficaria ao alcance de qualquer script da página.
        assert!(set.contains("HttpOnly") && set.contains("Path=/"), "{set}");

        // O navegador reenvia só `nome=valor`, sem os atributos.
        let pair = set.split(';').next().unwrap().trim().to_string();
        let cookie = format!("Cookie: {pair}\r\n");
        assert!(pair.starts_with(&format!("{COOKIE}=")), "{pair}");

        // A tela inicial, o script e a fonte passam a abrir só com o cookie.
        for path in ["/", "/app.js", "/style.css", "/geist.woff2", "/api/tasks"] {
            let r = http(port, get(path, &cookie)).await;
            assert!(r.starts_with("HTTP/1.1 200"), "{path} com cookie: {}", r.lines().next().unwrap_or(""));
        }
        // E continuam fechadas sem ele.
        for path in ["/", "/app.js", "/geist.woff2", "/api/tasks"] {
            let r = http(port, get(path, "")).await;
            assert!(r.starts_with("HTTP/1.1 401"), "{path} sem cookie: {}", r.lines().next().unwrap_or(""));
        }
        // Cookie com outro valor não vale (o token é conferido, não só a presença).
        let r = http(port, get("/", &format!("Cookie: {COOKIE}=outro\r\n"))).await;
        assert!(r.starts_with("HTTP/1.1 401"), "{r}");

        // Revogar derruba o cookie já entregue.
        srv.regenerate_token().unwrap();
        let r = http(port, get("/", &cookie)).await;
        assert!(r.starts_with("HTTP/1.1 401"), "cookie antigo depois de revogar: {r}");
        srv.stop();
    }

    /// A Geist vai embutida e é servida pelo próprio servidor: a web app não
    /// pode depender de CDN (a CSP só permite `'self'`).
    #[tokio::test]
    async fn geist_is_served_locally_and_referenced_by_css() {
        let srv = RemoteServer::new();
        let port = srv.start(Orchestrator::new(vec![]), 0, Exposure::Lan).await.unwrap().port;
        let auth = format!("Authorization: Bearer {}\r\n", srv.token.read().unwrap());

        let r = http(port, get("/geist.woff2", &auth)).await;
        assert!(r.starts_with("HTTP/1.1 200"), "{}", r.lines().next().unwrap_or(""));
        assert!(r.to_ascii_lowercase().contains("content-type: font/woff2"), "tipo errado");
        assert!(r.to_ascii_lowercase().contains("nosniff"), "sem nosniff");

        // Assinatura de um woff2 de verdade ("wOF2"), e não um arquivo vazio.
        assert_eq!(&GEIST_WOFF2[..4], b"wOF2", "o arquivo embutido não é um woff2");
        assert!(GEIST_WOFF2.len() > 10_000, "woff2 pequeno demais: {} bytes", GEIST_WOFF2.len());

        // A folha de estilo declara a fonte e aponta para a rota local.
        assert!(STYLE_CSS.contains("@font-face"), "sem @font-face");
        assert!(STYLE_CSS.contains("url(\"/geist.woff2\")"), "a CSS não aponta para /geist.woff2");
        assert!(!STYLE_CSS.contains("https://"), "a CSS busca algo de fora");
        srv.stop();
    }

    #[tokio::test]
    async fn projects_providers_pricing_servers_and_theme() {
        let root = tempfile::tempdir().unwrap();
        let alfa = root.path().join("alfa");
        std::fs::create_dir(&alfa).unwrap();
        let srv = RemoteServer::new();
        srv.set_projects(vec![alfa.clone()]);
        let port = srv.start(Orchestrator::new(vec![]), 0, Exposure::Lan).await.unwrap().port;
        let auth = format!("Authorization: Bearer {}\r\n", srv.token.read().unwrap());

        let r = http(port, get("/api/projects", &auth)).await;
        assert!(r.starts_with("HTTP/1.1 200") && r.contains(r#""name":"alfa""#), "{r}");
        // O chat geral vem primeiro, marcado, para o celular abrir conversa fora de projeto.
        let corpo = &r[r.find("\r\n\r\n").unwrap() + 4..];
        assert!(corpo.starts_with(r#"[{"chat_geral":true,"name":"Chat geral""#), "{corpo}");
        let r = http(port, get("/api/providers", &auth)).await;
        assert!(r.starts_with("HTTP/1.1 200") && r.ends_with("[]"), "{r}");
        let r = http(port, get("/api/pricing", &auth)).await;
        assert!(r.starts_with("HTTP/1.1 200") && r.contains(r#""fallback""#) && r.contains(r#""models""#), "{r}");
        let r = http(port, get("/api/servers", &auth)).await;
        assert!(r.starts_with("HTTP/1.1 200") && r.contains('['), "{r}");
        // Só derruba processo rastreado: um PID qualquer não é aceito.
        let r = http(port, post("/api/servers/4294967295/kill", &auth, "")).await;
        assert!(r.starts_with("HTTP/1.1 404"), "{r}");

        // Conversa nova só em projeto conhecido.
        let body = json!({ "project": root.path(), "provider": "claude", "prompt": "oi" }).to_string();
        let r = http(port, post("/api/tasks", &auth, &body)).await;
        assert!(r.starts_with("HTTP/1.1 400") && r.contains("projeto desconhecido"), "{r}");
        let body = json!({ "project": alfa, "provider": "nenhum", "prompt": "oi" }).to_string();
        let r = http(port, post("/api/tasks", &auth, &body)).await;
        assert!(r.starts_with("HTTP/1.1 400") && r.contains("provedor desconhecido"), "{r}");

        // Manifest e ícone acompanham o tema.
        let r = http(port, get("/manifest.webmanifest", &auth)).await;
        assert!(r.contains("#0d1b2a") && r.contains("icon.svg?tema=oceano") && !r.contains("__"), "{r}");
        let r = http(port, get("/manifest.webmanifest?tema=brasa", &auth)).await;
        assert!(r.contains("#0b090a") && r.contains("icon.svg?tema=brasa"), "{r}");
        let r = http(port, get("/manifest.webmanifest?tema=%3Cx%3E", &auth)).await;
        assert!(r.contains("#0d1b2a") && r.contains("tema=oceano"), "{r}");
        let r = http(port, get("/icon.svg?tema=nebulosa", &auth)).await;
        assert!(r.contains("#0d061c") && r.contains("<svg"), "{r}");
        // A página não carrega nada de fora nem tem script ou estilo inline.
        let r = http(port, get("/", &auth)).await;
        assert!(r.contains("content-security-policy: default-src 'self'"), "{r}");
        assert!(!r.contains("https://") && !r.contains("<style"), "página com recurso externo ou estilo inline");
        srv.stop();
    }

    /// Anexo do celular: recusa o que não daria para guardar, sem tocar no disco.
    #[tokio::test]
    async fn rejects_bad_uploads() {
        let srv = RemoteServer::new();
        let port = srv.start(Orchestrator::new(vec![]), 0, crate::tailscale::Exposure::Lan).await.unwrap().port;
        let auth = format!("Authorization: Bearer {}\r\n", srv.token.read().unwrap());

        let body = json!({ "task": 404, "name": "a.png", "data": "" }).to_string();
        let r = http(port, post("/api/uploads", &auth, &body)).await;
        assert!(r.starts_with("HTTP/1.1 404"), "{r}");

        let body = json!({ "draft": "cel1", "name": "a.png", "data": "não é base64 %%" }).to_string();
        let r = http(port, post("/api/uploads", &auth, &body)).await;
        assert!(r.starts_with("HTTP/1.1 400") && r.contains("inv"), "{r}");

        // Sem tarefa e sem rascunho não há pasta onde guardar.
        let body = json!({ "name": "a.png", "data": "" }).to_string();
        let r = http(port, post("/api/uploads", &auth, &body)).await;
        assert!(r.starts_with("HTTP/1.1 400"), "{r}");

        // Acima de 8 MB de conteúdo (ainda dentro do limite de corpo do servidor).
        let body = json!({ "draft": "cel1", "name": "a.png", "data": "A".repeat(11_500_000) }).to_string();
        let r = http(port, post("/api/uploads", &auth, &body)).await;
        assert!(r.starts_with("HTTP/1.1 413"), "{r}");
        srv.stop();
    }

    /// "Liberar este comando neste projeto" pelo celular: projeto desconhecido e
    /// ferramenta que não é shell não passam.
    #[tokio::test]
    async fn allow_denied_only_for_known_projects_and_shell() {
        let root = tempfile::tempdir().unwrap();
        let alfa = root.path().join("alfa");
        std::fs::create_dir(&alfa).unwrap();
        let srv = RemoteServer::new();
        srv.set_projects(vec![alfa.clone()]);
        let port = srv.start(Orchestrator::new(vec![]), 0, crate::tailscale::Exposure::Lan).await.unwrap().port;
        let auth = format!("Authorization: Bearer {}\r\n", srv.token.read().unwrap());

        let body = json!({ "project": root.path(), "tool": "Bash", "command": "npm run build" }).to_string();
        let r = http(port, post("/api/permissions/allow", &auth, &body)).await;
        assert!(r.starts_with("HTTP/1.1 400") && r.contains("projeto desconhecido"), "{r}");

        let body = json!({ "project": alfa, "tool": "Read", "command": "x" }).to_string();
        let r = http(port, post("/api/permissions/allow", &auth, &body)).await;
        assert!(r.starts_with("HTTP/1.1 400"), "{r}");

        let body = json!({ "project": alfa, "tool": "Bash", "command": "a\nb" }).to_string();
        let r = http(port, post("/api/permissions/allow", &auth, &body)).await;
        assert!(r.starts_with("HTTP/1.1 400"), "{r}");
        srv.stop();
    }

    /// Web app num celular de verdade: sobe o servidor com uma conversa que já
    /// tem troca de agente, comando negado e uso de contexto, e fica no ar para o
    /// aparelho abrir. O que só um navegador prova — o cookie `SameSite=Lax` vindo
    /// de outro aplicativo (a câmera do QR) e o desenho da tela — não cabe nos
    /// testes acima.
    ///
    /// Escuta só em 127.0.0.1 de propósito: o celular chega por `adb reverse`, sem
    /// Firewall e sem Tailscale.
    ///
    /// ```text
    /// cargo test -p argus-core remote::tests::live_mobile_web_app -- --ignored --nocapture
    /// adb reverse tcp:8765 tcp:8765
    /// ```
    #[tokio::test]
    #[ignore]
    async fn live_mobile_web_app() {
        use crate::agents::provider::{AgentEvent, AgentProvider, CommandSpec, LoginStatus, TokenUsage, TurnOptions};
        use std::path::{Path, PathBuf};

        /// Provedor que lê um roteiro do disco e devolve os eventos que a tela precisa.
        struct Roteiro(PathBuf);
        impl AgentProvider for Roteiro {
            fn id(&self) -> &str {
                "roteiro"
            }
            fn display_name(&self) -> &str {
                "Roteiro"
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
            fn task_command(&self, _p: &str, cwd: &Path, _s: Option<&str>, _o: &TurnOptions) -> CommandSpec {
                let f = self.0.to_string_lossy().into_owned();
                let c = if cfg!(windows) {
                    CommandSpec::new("cmd").arg("/c").arg("type").arg(f.replace('/', "\\"))
                } else {
                    CommandSpec::new("cat").arg(f)
                };
                c.cwd(cwd)
            }
            fn parse_line(&self, l: &str) -> Vec<AgentEvent> {
                let l = l.trim();
                if let Some(r) = l.strip_prefix("TROCA ") {
                    let (de, para) = r.split_once(' ').unwrap_or(("claude", "opencode"));
                    return vec![AgentEvent::ProviderSwitch { from: de.into(), to: para.into() }];
                }
                if let Some(r) = l.strip_prefix("NEGADO ") {
                    let (tool, command) = r.split_once('|').unwrap_or((r, ""));
                    return vec![AgentEvent::Denied { tool: tool.into(), command: command.into(), reason: None }];
                }
                if l == "CONTEXTO" {
                    return vec![AgentEvent::Context(crate::agents::context::ContextUsage {
                        input_tokens: 162_000,
                        cache_read: 12_000,
                        cache_write: 0,
                        output_tokens: 1_200,
                        model: Some("claude-sonnet-4-5".into()),
                        window: None,
                    })];
                }
                if l == "USO" {
                    return vec![AgentEvent::Usage(TokenUsage {
                        input_tokens: 162_000,
                        output_tokens: 1_200,
                        cache_read: 12_000,
                        model: Some("claude-sonnet-4-5".into()),
                        ..Default::default()
                    })];
                }
                if l.is_empty() { vec![] } else { vec![AgentEvent::Text(l.to_string())] }
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let roteiro = dir.path().join("roteiro.txt");
        std::fs::write(
            &roteiro,
            "Primeira resposta, ainda no claude.\r\n\
             TROCA claude opencode\r\n\
             Agora quem responde e o opencode.\r\n\
             NEGADO PowerShell|git status\r\n\
             Fim do roteiro.\r\n\
             CONTEXTO\r\n\
             USO\r\n",
        )
        .unwrap();

        let projeto = dir.path().join("projeto");
        std::fs::create_dir(&projeto).unwrap();
        let prov: Arc<dyn crate::agents::provider::AgentProvider> = Arc::new(Roteiro(roteiro));
        // Com banco: sem ele o histórico volta vazio e a tela não teria o que mostrar.
        let orch = Orchestrator::with_db(vec![prov], Some(crate::db::Db::open(&dir.path().join("h.db")).unwrap()));
        let id = orch.submit(projeto.clone(), "roteiro", "conferindo a web app no celular").unwrap();

        // Espera o turno terminar para a conversa já abrir pronta no aparelho.
        for _ in 0..200 {
            if orch.task(id).map(|t| !t.state.is_active()).unwrap_or(false) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let eventos: Vec<_> = orch.history(id).into_iter().map(|e| e.kind().to_string()).collect();
        println!("eventos da conversa: {eventos:?}");

        let token = new_token();
        let (stopped_tx, stopped) = watch::channel(false);
        let st = AppState {
            orch,
            aw: Arc::new(RwLock::new(None)),
            token: Arc::new(RwLock::new(token.clone())),
            projects: Arc::new(RwLock::new(vec![projeto])),
            stopped,
            notices: broadcast::channel(16).0,
            cofre: Arc::new(RwLock::new(None)),
        };
        let listener = bind_nearest(8765, true).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = router(st);
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        println!("\nadb reverse tcp:{port} tcp:{port}");
        println!("pareamento: http://127.0.0.1:{port}/pair?token={token}\n");
        let minutos = std::env::var("ARGUS_MINUTOS").ok().and_then(|s| s.parse().ok()).unwrap_or(15u64);
        tokio::time::sleep(std::time::Duration::from_secs(minutos * 60)).await;
        let _ = stopped_tx.send(true);
    }

    #[test]
    fn hides_the_blocked_servers_notice() {
        use crate::agents::provider::AgentEvent;
        assert!(hidden_notice("Warning: claude.ai MCP servers blocked by policy of Fulana"));
        assert!(hidden_notice("  [stderr] warning: claude.ai mcp servers blocked"));
        assert!(!hidden_notice("Warning: outra coisa"));
        let raw = AgentEvent::Raw("Warning: claude.ai MCP servers blocked x".into());
        assert!(is_hidden_event(&raw));
        assert!(is_hidden_event(&raw.clone().scoped(Some("toolu_1"))));
        assert!(!is_hidden_event(&AgentEvent::Text("Warning: claude.ai MCP servers blocked x".into())));
    }
}
