//! Editor ao vivo dos mockups no navegador de verdade.
//!
//! A Prévia mostra `.argus/mockups/*.html` num `iframe` com `srcdoc`. Aqui a
//! mesma pasta é servida por HTTP só no loopback, com o cliente do editor
//! (`assets/preview/argus-editar.js`) injetado no fim da página: no navegador
//! comum o usuário seleciona qualquer elemento e muda texto, estilo, classes e
//! estrutura, vendo o resultado na hora.
//!
//! **As alterações não são gravadas.** O cliente manda um resumo (com o HTML
//! final dos elementos alterados) e o servidor o entrega à janela do Argus,
//! que o põe na caixa da conversa; o agente decide o que escrever no arquivo.
//!
//! Segurança: escuta só em 127.0.0.1, toda rota exige o token aleatório da
//! URL e a única escrita possível é esse evento. O mockup roda com o token da
//! própria página (é conteúdo do projeto, gerado pelo agente a pedido do
//! usuário); ainda assim, nada aqui alcança o disco a partir do navegador.

use axum::{
    extract::{DefaultBodyLimit, Path as AxumPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::oneshot;

/// Cliente do editor, embutido no executável.
pub const CLIENTE: &str = include_str!("../assets/preview/argus-editar.js");

/// Teto do resumo vindo do navegador (o HTML dos elementos alterados cabe folgado).
const MAX_RESUMO: usize = 400_000;
/// Teto do corpo do POST inteiro.
const MAX_CORPO: usize = 512 * 1024;

/// Edição recebida do navegador, repassada à janela do Argus.
#[derive(Debug, Clone, Serialize)]
pub struct Edicao {
    /// Mockup editado (`tela.html`).
    pub nome: String,
    /// Conversa de destino: chave opaca da interface (tarefa ou rascunho).
    pub chave: String,
    /// Texto pronto para o agente: mudanças e HTML final dos elementos alterados.
    pub resumo: String,
}

/// O que a interface precisa para abrir o navegador.
#[derive(Debug, Clone, Serialize)]
pub struct EditorInfo {
    /// URL da página com o token.
    pub url: String,
    pub port: u16,
}

/// Servidor do editor em execução. Parar = soltar (ou `parar`).
pub struct EditorMockup {
    info: EditorInfo,
    encerrar: Option<oneshot::Sender<()>>,
}

impl EditorMockup {
    pub fn info(&self) -> &EditorInfo {
        &self.info
    }

    /// Encerra o servidor. A página aberta no navegador deixa de responder.
    pub fn parar(&mut self) {
        if let Some(tx) = self.encerrar.take() {
            let _ = tx.send(());
        }
    }
}

#[derive(Clone)]
struct Estado {
    projeto: PathBuf,
    token: String,
    nome: String,
    chave: String,
    ao_editar: Arc<dyn Fn(Edicao) + Send + Sync>,
}

/// Sobe o servidor do mockup `nome` do projeto, com o editor injetado, e
/// devolve a URL para abrir no navegador. `chave` identifica a conversa que
/// recebe as edições; `ao_editar` é chamado a cada envio do navegador.
pub async fn iniciar(
    projeto: PathBuf,
    nome: String,
    chave: String,
    ao_editar: Arc<dyn Fn(Edicao) + Send + Sync>,
) -> Result<EditorMockup, String> {
    if !arquivo_valido(&nome) {
        return Err("nome de mockup inválido".into());
    }
    if !projeto.join(crate::previa::MOCKUPS).join(&nome).is_file() {
        return Err(format!("mockup não encontrado: {nome}"));
    }
    let token = crate::remote::new_token();
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|e| format!("não consegui abrir o servidor local: {e}"))?;
    let porta = listener.local_addr().map_err(|e| e.to_string())?.port();
    let estado = Estado {
        projeto,
        token: token.clone(),
        nome: nome.clone(),
        chave,
        ao_editar,
    };
    let app = Router::new()
        .route("/", get(raiz))
        .route("/m/{nome}", get(servir))
        .route("/api/enviar", post(enviar))
        .layer(DefaultBodyLimit::max(MAX_CORPO))
        .with_state(estado);
    let (tx, rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await;
    });
    Ok(EditorMockup {
        info: EditorInfo {
            url: format!("http://127.0.0.1:{porta}/m/{}?token={token}", segmento_url(&nome)),
            port: porta,
        },
        encerrar: Some(tx),
    })
}

/// Nome de arquivo simples dentro de `.argus/mockups/`: sem pasta, sem
/// travessia e sem começar por ponto.
fn arquivo_valido(nome: &str) -> bool {
    !nome.is_empty()
        && nome.len() <= 120
        && !nome.starts_with('.')
        && !nome.contains(['/', '\\', ':', '\0'])
        && !nome.contains("..")
}

/// Segmento de URL com o que não é seguro percent-encoded (UTF-8).
fn segmento_url(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// O mockup com o cliente do editor antes do `</body>`.
pub fn injetar_editor(html: &str) -> String {
    let script = format!("<script>\n{}</script>", CLIENTE.trim_end());
    match html.to_ascii_lowercase().rfind("</body>") {
        Some(i) => format!("{}{}{}", &html[..i], script, &html[i..]),
        None => format!("{html}{script}"),
    }
}

fn tipo_de(nome: &str) -> &'static str {
    let ext = nome.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "txt" | "md" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn com_cabecalhos(tipo: &str, corpo: Vec<u8>) -> Response {
    let cabecalhos = [
        (header::CONTENT_TYPE, tipo.to_string()),
        // O token está na URL: nenhum recurso externo deve recebê-la como referrer.
        (header::REFERRER_POLICY, "no-referrer".into()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
        (header::CACHE_CONTROL, "no-store".into()),
    ];
    (cabecalhos, corpo).into_response()
}

fn nao_encontrado() -> Response {
    (StatusCode::NOT_FOUND, "arquivo não encontrado").into_response()
}

async fn raiz(State(st): State<Estado>) -> Response {
    let destino = format!("/m/{}?token={}", segmento_url(&st.nome), st.token);
    (StatusCode::FOUND, [(header::LOCATION, destino)]).into_response()
}

async fn servir(
    State(st): State<Estado>,
    AxumPath(nome): AxumPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if q.get("token").map(String::as_str) != Some(st.token.as_str()) {
        return (StatusCode::UNAUTHORIZED, "token inválido").into_response();
    }
    if !arquivo_valido(&nome) {
        return nao_encontrado();
    }
    let Ok(bytes) = tokio::fs::read(st.projeto.join(crate::previa::MOCKUPS).join(&nome)).await else {
        return nao_encontrado();
    };
    if matches!(tipo_de(&nome), "text/html; charset=utf-8") {
        let Ok(html) = String::from_utf8(bytes) else {
            return (StatusCode::UNPROCESSABLE_ENTITY, "o mockup não é UTF-8").into_response();
        };
        return com_cabecalhos(tipo_de(&nome), injetar_editor(&html).into_bytes());
    }
    com_cabecalhos(tipo_de(&nome), bytes)
}

#[derive(Deserialize)]
struct Pedido {
    resumo: String,
}

fn autorizado(st: &Estado, headers: &HeaderMap) -> bool {
    headers
        .get("x-argus-token")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t == st.token)
}

async fn enviar(State(st): State<Estado>, headers: HeaderMap, Json(p): Json<Pedido>) -> Response {
    if !autorizado(&st, &headers) {
        return (StatusCode::UNAUTHORIZED, "token inválido").into_response();
    }
    let resumo = p.resumo.trim().to_string();
    if resumo.is_empty() {
        return (StatusCode::BAD_REQUEST, "resumo vazio").into_response();
    }
    if resumo.len() > MAX_RESUMO {
        return (StatusCode::PAYLOAD_TOO_LARGE, "resumo grande demais").into_response();
    }
    (st.ao_editar)(Edicao {
        nome: st.nome.clone(),
        chave: st.chave.clone(),
        resumo,
    });
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use std::path::Path;
    use std::sync::Mutex;

    fn pasta(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("argus-editor-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn estado_de_teste(dir: &Path) -> (Estado, Arc<Mutex<Vec<Edicao>>>) {
        let recebidas = Arc::new(Mutex::new(Vec::new()));
        let r = recebidas.clone();
        let ao_editar = Arc::new(move |e: Edicao| r.lock().unwrap().push(e));
        (
            Estado {
                projeto: dir.to_path_buf(),
                token: "t".into(),
                nome: "a.html".into(),
                chave: "7".into(),
                ao_editar,
            },
            recebidas,
        )
    }

    #[tokio::test]
    async fn serve_com_token_e_entrega_a_edicao_sem_gravar() {
        let d = pasta("servidor");
        let m = d.join(crate::previa::MOCKUPS);
        std::fs::create_dir_all(&m).unwrap();
        std::fs::write(m.join("a.html"), "<html><body><p>oi</p></body></html>").unwrap();
        let (st, recebidas) = estado_de_teste(&d);

        let mut q = HashMap::new();
        q.insert("token".to_string(), "t".to_string());
        let r = servir(State(st.clone()), AxumPath("a.html".into()), Query(q)).await;
        assert_eq!(r.status(), StatusCode::OK);
        let corpo = axum::body::to_bytes(r.into_body(), usize::MAX).await.unwrap();
        let texto = String::from_utf8(corpo.to_vec()).unwrap();
        assert!(texto.contains("Editor do Argus") && texto.contains("<p>oi</p>"));

        // Sem token, 401; travessia, 404.
        let r = servir(State(st.clone()), AxumPath("a.html".into()), Query(HashMap::new())).await;
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        let mut q = HashMap::new();
        q.insert("token".to_string(), "t".to_string());
        let r = servir(State(st.clone()), AxumPath("../a.html".into()), Query(q)).await;
        assert_eq!(r.status(), StatusCode::NOT_FOUND);

        let mut h = HeaderMap::new();
        h.insert("x-argus-token", HeaderValue::from_static("t"));
        let r = enviar(State(st.clone()), h, Json(Pedido { resumo: "mudei o título".into() })).await;
        assert_eq!(r.status(), StatusCode::NO_CONTENT);
        {
            let v = recebidas.lock().unwrap();
            assert_eq!(v.len(), 1);
            assert_eq!((v[0].nome.as_str(), v[0].chave.as_str(), v[0].resumo.as_str()), ("a.html", "7", "mudei o título"));
        }
        // O arquivo no disco continua igual.
        assert_eq!(std::fs::read_to_string(m.join("a.html")).unwrap(), "<html><body><p>oi</p></body></html>");

        let mut h = HeaderMap::new();
        h.insert("x-argus-token", HeaderValue::from_static("x"));
        let r = enviar(State(st), h, Json(Pedido { resumo: "x".into() })).await;
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        let _ = std::fs::remove_dir_all(&d);
    }

    async fn pedir(porta: u16, req: &str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", porta)).await.unwrap();
        s.write_all(req.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).await.unwrap();
        String::from_utf8_lossy(&out).into_owned()
    }

    #[tokio::test]
    async fn servidor_real_atende_e_recebe_a_edicao() {
        let d = pasta("http");
        let m = d.join(crate::previa::MOCKUPS);
        std::fs::create_dir_all(&m).unwrap();
        std::fs::write(m.join("a.html"), "<html><body><p>oi</p></body></html>").unwrap();
        let recebidas = Arc::new(Mutex::new(Vec::new()));
        let r = recebidas.clone();
        let mut editor = iniciar(d.clone(), "a.html".into(), "9".into(), Arc::new(move |e| r.lock().unwrap().push(e)))
            .await
            .unwrap();
        let porta = editor.info().port;
        let token = editor.info().url.split("token=").nth(1).unwrap().to_string();

        let resp = pedir(porta, &format!("GET /m/a.html?token={token} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")).await;
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert!(resp.contains("Editor do Argus") && resp.contains("<p>oi</p>"));

        let corpo = r#"{"resumo":"mudei o título"}"#;
        let resp = pedir(
            porta,
            &format!(
                "POST /api/enviar HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Argus-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{corpo}",
                corpo.len()
            ),
        )
        .await;
        assert!(resp.starts_with("HTTP/1.1 204"), "{resp}");
        assert_eq!(recebidas.lock().unwrap().len(), 1);
        assert_eq!(recebidas.lock().unwrap()[0].chave, "9");

        editor.parar();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn injeta_antes_do_fim_do_body() {
        let html = injetar_editor("<html><body><p>a</p></BODY></html>");
        let i = html.find("<script>").unwrap();
        assert!(i < html.find("</BODY>").unwrap());
        assert!(html.contains("Editor do Argus"));
        assert!(injetar_editor("<p>sem body</p>").ends_with("</script>"));
    }

    #[test]
    fn so_nomes_simples() {
        for bom in ["a.html", "tela inicial.html", "ícone.html"] {
            assert!(arquivo_valido(bom), "{bom}");
        }
        for ruim in ["", "../a.html", "x/a.html", "a\\b.html", "C:a.html", ".oculto.html", "a..html"] {
            assert!(!arquivo_valido(ruim), "{ruim}");
        }
    }

    #[test]
    fn url_codifica_o_nome() {
        assert_eq!(segmento_url("a.html"), "a.html");
        assert_eq!(segmento_url("tela 1.html"), "tela%201.html");
        assert_eq!(segmento_url("ícone.html"), "%C3%ADcone.html");
    }

    #[test]
    fn tipo_pelo_nome() {
        assert!(tipo_de("a.html").starts_with("text/html"));
        assert!(tipo_de("x.PNG").starts_with("image/png"));
        assert_eq!(tipo_de("sem.extensao"), "application/octet-stream");
    }
}
