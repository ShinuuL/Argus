//! Argus Celular: a casca nativa (Tauri 2) do aplicativo do aparelho.
//!
//! A tela que vem embutida aqui é o pareamento e a caixa de saída. Depois de
//! parear, a webview vai para o próprio servidor do Argus
//! (`crates/core/assets/remote`), que é a interface de verdade — a mesma do
//! navegador, agora dentro do aplicativo, com acesso à galeria do aparelho pelo
//! seletor de arquivos do sistema.
//!
//! Sem rede não há para onde ir, e é aí que entra o `caixa`: a pessoa anota a
//! pendência no aparelho mesmo, o texto fica guardado deste lado (não na
//! webview, que é descartável) e sobe na próxima vez que o computador
//! responder.
//!
//! O aplicativo não guarda token nenhum do lado do Rust: o endereço pareado fica
//! no `localStorage` da tela de pareamento e o token, no cookie do servidor.

mod caixa;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            caixa::caixa_listar,
            caixa::caixa_gravar,
            caixa::caixa_marcar,
            caixa::caixa_limpar_enviadas,
        ])
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o Argus Celular");
}
