//! Janela flutuante "ilha" e as pontes com a janela principal.
//!
//! A ilha é uma janela própria, sem moldura, transparente, sempre no topo e
//! fora da barra de tarefas. O conteúdo é o mesmo frontend (`index.html`), que
//! escolhe montar a ilha pelo rótulo da janela. A configuração e a posição
//! ficam no `localStorage` das duas janelas (mesma origem).
//!
//! A ilha não rouba foco: nasce sem foco e nunca chama `set_focus`. Para abrir
//! uma conversa ou uma tela, ela pede ao Rust, que traz a janela principal à
//! frente e avisa o frontend dela pelo evento `ilha-nav`.
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};
use argus_core::agents::orchestrator::TaskId;

/// Avisa a janela principal para abrir uma conversa ou uma área.
pub const ILHA_NAV: &str = "ilha-nav";
/// Pede à ilha que volte para a posição padrão (Configurações › Aparência).
pub const ILHA_REPOSICIONAR: &str = "ilha-reposicionar";

const MAIN: &str = "main";
const ILHA: &str = "ilha";
const MARGEM_LOGICA: f64 = 12.0;
const LARGURA_COMPACTA: f64 = 520.0;
const ALTURA_COMPACTA: f64 = 58.0;

#[derive(Clone, Serialize)]
struct Nav {
    task: Option<TaskId>,
    area: Option<String>,
}

/// Monitor da janela principal, com a área útil em pixels físicos.
#[derive(Clone, Debug, Serialize)]
pub struct IlhaMonitor {
    pub name: Option<String>,
    pub scale: f64,
    pub position: [i32; 2],
    pub size: [u32; 2],
    pub work_position: [i32; 2],
    pub work_size: [u32; 2],
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct IlhaFocus {
    pub main: bool,
    pub ilha: bool,
}

fn monitor_of(app: &AppHandle) -> Option<tauri::Monitor> {
    app.get_webview_window(MAIN)
        .and_then(|w| w.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten())
}

fn monitor_da_ilha(app: &AppHandle) -> Option<IlhaMonitor> {
    monitor_of(app).map(|m| IlhaMonitor {
        name: m.name().cloned(),
        scale: m.scale_factor(),
        position: [m.position().x, m.position().y],
        size: [m.size().width, m.size().height],
        work_position: [m.work_area().position.x, m.work_area().position.y],
        work_size: [m.work_area().size.width, m.work_area().size.height],
    })
}

/// Cria a janela da ilha no canto superior central do monitor da janela
/// principal. O frontend reposiciona e redimensiona logo no primeiro quadro.
pub fn create(app: &AppHandle) -> tauri::Result<()> {
    if app.get_webview_window(ILHA).is_some() {
        return Ok(());
    }
    let mut x = 40.0;
    let mut y = 40.0;
    if let Some(m) = monitor_da_ilha(app) {
        let escala = if m.scale > 0.0 { m.scale } else { 1.0 };
        let largura = LARGURA_COMPACTA * escala;
        let margem = MARGEM_LOGICA * escala;
        let fisico_x = m.work_position[0] as f64 + (m.work_size[0] as f64 - largura) / 2.0;
        let fisico_y = m.work_position[1] as f64 + margem;
        x = fisico_x / escala;
        y = fisico_y / escala;
    }
    let janela = WebviewWindowBuilder::new(app, ILHA, WebviewUrl::App("index.html".into()))
        .title("Argus Ilha")
        .inner_size(LARGURA_COMPACTA, ALTURA_COMPACTA)
        // Escondida, a ilha é uma faixa de 6 px; o mínimo não pode passar disso.
        .min_inner_size(4.0, 4.0)
        // No GTK, janela não redimensionável ignora `set_size` e fica no tamanho
        // natural (≈200 px de altura): a pílula compacta não encolhia.
        .resizable(true)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(true)
        .position(x, y)
        .build()?;
    let _ = janela.set_ignore_cursor_events(false);

    // Sem isto, fechar a janela principal deixaria a ilha viva e o app aberto.
    if let Some(main) = app.get_webview_window(MAIN) {
        let handle = app.clone();
        main.on_window_event(move |ev| {
            if matches!(ev, tauri::WindowEvent::CloseRequested { .. }) {
                handle.exit(0);
            }
        });
    }
    Ok(())
}

fn para_monitor(m: &tauri::Monitor) -> IlhaMonitor {
    IlhaMonitor {
        name: m.name().cloned(),
        scale: m.scale_factor(),
        position: [m.position().x, m.position().y],
        size: [m.size().width, m.size().height],
        work_position: [m.work_area().position.x, m.work_area().position.y],
        work_size: [m.work_area().size.width, m.work_area().size.height],
    }
}

/// Monitor onde a ilha deve nascer: o da janela principal, ou o primário.
#[tauri::command]
pub fn ilha_monitor(app: AppHandle) -> Result<IlhaMonitor, String> {
    monitor_da_ilha(&app).ok_or_else(|| "Nenhum monitor encontrado.".into())
}

/// Todos os monitores, em pixels físicos, para escolher a borda depois de arrastar.
#[tauri::command]
pub fn ilha_monitores(app: AppHandle) -> Result<Vec<IlhaMonitor>, String> {
    app.available_monitors()
        .map(|lista| lista.iter().map(para_monitor).collect())
        .map_err(|e| e.to_string())
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct IlhaGeometria {
    pub x: i32,
    pub y: i32,
    pub largura: u32,
    pub altura: u32,
}

/// Posição e tamanho atuais da ilha, em pixels físicos.
#[tauri::command]
pub fn ilha_geometria(app: AppHandle) -> Result<IlhaGeometria, String> {
    let Some(ilha) = app.get_webview_window(ILHA) else {
        return Err("A ilha não está aberta.".into());
    };
    let pos = ilha.outer_position().map_err(|e| e.to_string())?;
    let tam = ilha.inner_size().map_err(|e| e.to_string())?;
    Ok(IlhaGeometria { x: pos.x, y: pos.y, largura: tam.width, altura: tam.height })
}

/// Foco das duas janelas. O som de aviso só toca quando as duas estão sem foco.
#[tauri::command]
pub fn ilha_focus(app: AppHandle) -> IlhaFocus {
    let foco = |label: &str| app.get_webview_window(label).and_then(|w| w.is_focused().ok()).unwrap_or(false);
    IlhaFocus { main: foco(MAIN), ilha: foco(ILHA) }
}

/// Traz o Argus à frente e abre uma conversa (`task`) ou uma área (`area`).
#[tauri::command]
pub fn ilha_nav(app: AppHandle, task: Option<TaskId>, area: Option<String>) -> Result<(), String> {
    let Some(main) = app.get_webview_window(MAIN) else {
        return Err("A janela principal não está aberta.".into());
    };
    let _ = main.unminimize();
    let _ = main.show();
    let _ = main.set_focus();
    app.emit_to(MAIN, ILHA_NAV, Nav { task, area }).map_err(|e| e.to_string())
}

/// Devolve a ilha ao canto superior central do monitor da janela principal.
#[tauri::command]
pub fn ilha_reposicionar(app: AppHandle) -> Result<(), String> {
    app.emit_to(ILHA, ILHA_REPOSICIONAR, ()).map_err(|e| e.to_string())
}

/// Deixa a ilha sempre visível sobre as outras janelas (o SO pode perder o
/// estado ao trocar de área de trabalho ou de monitor).
#[tauri::command]
pub fn ilha_manter_no_topo(app: AppHandle) -> Result<(), String> {
    let Some(ilha) = app.get_webview_window(ILHA) else {
        return Err("A ilha não está aberta.".into());
    };
    ilha.set_always_on_top(true).map_err(|e| e.to_string())
}

/// Leva a ilha para a posição pedida, em pixels físicos, e devolve o que foi
/// aplicado. Centralizar no Rust evita divergência de escala entre as janelas.
#[tauri::command]
pub fn ilha_aplicar_geometria(app: AppHandle, x: i32, y: i32, largura: u32, altura: u32) -> Result<(), String> {
    let Some(ilha) = app.get_webview_window(ILHA) else {
        return Err("A ilha não está aberta.".into());
    };
    ilha.set_size(tauri::PhysicalSize::new(largura.max(1), altura.max(1))).map_err(|e| e.to_string())?;
    ilha.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    // O gerenciador de janelas (KWin no X11) pode receber a posição antes do
    // tamanho novo e empurrar a janela para caber na tela com a largura
    // antiga. Reaplica quando o tamanho já assentou.
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        let _ = ilha.set_position(PhysicalPosition::new(x, y));
    });
    Ok(())
}
