//! Janela flutuante "Opções da conversa" (rótulo `opcoes`).
//!
//! É o mesmo painel do botão de ajustes da caixa de composição, solto numa
//! janela pequena e sempre no topo, como um painel destacado do VS Code. Há uma
//! só: abrir de novo foca a que já existe e troca a conversa mostrada.
//!
//! A janela carrega o mesmo bundle da principal (src/main.tsx escolhe o que
//! montar pela etiqueta). A conversa mostrada fica guardada aqui para a janela
//! ler ao nascer (`opcoes_tarefa`); com ela aberta, a troca chega pelo evento
//! `opcoes-tarefa`. Ações que pertencem à principal (abrir o mapa de agentes,
//! os servidores, um ramo novo) voltam para ela pelo evento `opcoes-acao`.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use argus_core::agents::orchestrator::TaskId;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

const MAIN: &str = "main";
const OPCOES: &str = "opcoes";
/// Troca a conversa mostrada na janela flutuante.
pub const OPCOES_TAREFA: &str = "opcoes-tarefa";
/// Pede à janela principal uma ação da sessão.
pub const OPCOES_ACAO: &str = "opcoes-acao";

const LARGURA: f64 = 380.0;
const ALTURA: f64 = 640.0;

/// Conversa que a janela flutuante mostra (lida por ela ao nascer).
static TAREFA: Mutex<Option<TaskId>> = Mutex::new(None);
/// O aviso de fechamento da principal só é registrado uma vez.
static FECHA_JUNTO: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Serialize)]
struct Tarefa {
    task: TaskId,
}

#[derive(Clone, Serialize)]
struct Acao {
    task: TaskId,
    acao: String,
}

/// Abre a janela flutuante com a conversa `task`, ou foca a que já está aberta
/// e troca a conversa mostrada. Assíncrono de propósito: criar janela num
/// comando síncrono trava o WebView2 no Windows.
#[tauri::command]
pub async fn opcoes_abrir(app: AppHandle, task: TaskId) -> Result<(), String> {
    *TAREFA.lock().map_err(|e| e.to_string())? = Some(task);
    if let Some(janela) = app.get_webview_window(OPCOES) {
        let _ = janela.unminimize();
        let _ = janela.show();
        let _ = janela.set_focus();
        return app.emit_to(OPCOES, OPCOES_TAREFA, Tarefa { task }).map_err(|e| e.to_string());
    }
    let mut construtor = WebviewWindowBuilder::new(&app, OPCOES, WebviewUrl::App("index.html".into()))
        .title("Opções da conversa")
        .inner_size(LARGURA, ALTURA)
        .min_inner_size(300.0, 320.0)
        .resizable(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(true);
    // Nasce ao lado da janela principal, quando ela informa onde está.
    if let Some((x, y)) = posicao_ao_lado(&app) {
        construtor = construtor.position(x, y);
    }
    let janela = construtor.build().map_err(|e| e.to_string())?;
    let _ = janela.set_focus();

    // Sem isto, fechar a principal deixaria esta janela viva e o app aberto.
    if !FECHA_JUNTO.swap(true, Ordering::SeqCst) {
        if let Some(main) = app.get_webview_window(MAIN) {
            let handle = app.clone();
            main.on_window_event(move |ev| {
                if matches!(ev, tauri::WindowEvent::CloseRequested { .. }) {
                    if let Some(j) = handle.get_webview_window(OPCOES) {
                        let _ = j.close();
                    }
                }
            });
        }
    }
    Ok(())
}

/// Conversa mostrada pela janela flutuante (`None` antes de ela ser aberta).
#[tauri::command]
pub fn opcoes_tarefa() -> Result<Option<TaskId>, String> {
    Ok(*TAREFA.lock().map_err(|e| e.to_string())?)
}

/// Traz a principal à frente e pede a ela uma ação da sessão: `sessao` (abrir
/// a conversa), `mapa` (aba Agentes do painel direito), `servidores` ou
/// `configuracoes`.
#[tauri::command]
pub fn opcoes_acao(app: AppHandle, task: TaskId, acao: String) -> Result<(), String> {
    if !matches!(acao.as_str(), "sessao" | "mapa" | "servidores" | "configuracoes") {
        return Err(format!("Ação desconhecida: {acao}"));
    }
    let Some(main) = app.get_webview_window(MAIN) else {
        return Err("A janela principal não está aberta.".into());
    };
    let _ = main.unminimize();
    let _ = main.show();
    let _ = main.set_focus();
    app.emit_to(MAIN, OPCOES_ACAO, Acao { task, acao }).map_err(|e| e.to_string())
}

/// Canto superior direito da principal, em coordenadas lógicas, com a janela
/// flutuante encostada por dentro. `None` quando a principal não informa.
fn posicao_ao_lado(app: &AppHandle) -> Option<(f64, f64)> {
    let main = app.get_webview_window(MAIN)?;
    let escala = main.scale_factor().ok()?;
    let pos = main.outer_position().ok()?;
    let tam = main.outer_size().ok()?;
    let direita = (pos.x as f64 + tam.width as f64) / escala;
    let topo = pos.y as f64 / escala;
    Some(((direita - LARGURA - 24.0).max(0.0), topo + 72.0))
}
