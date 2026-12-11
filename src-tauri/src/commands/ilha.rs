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
use std::sync::atomic::{AtomicU64, Ordering};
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
        // Nasce escondida para o tipo da janela valer antes de ela ser mapeada.
        .visible(false)
        .position(x, y)
        .build()?;
    marcar_utilitaria(&janela);
    sem_aceleracao(&janela);
    janela.show()?;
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

/// No KDE, `skip_taskbar` tira a ilha da barra de tarefas, mas o Alt+Tab lista
/// toda janela comum. Como utilitária (`_NET_WM_WINDOW_TYPE_UTILITY`) ela sai
/// do Alt+Tab e do pager. O tipo só vale se for definido antes do mapeamento.
#[cfg(target_os = "linux")]
fn marcar_utilitaria(janela: &tauri::WebviewWindow) {
    use gtk::prelude::GtkWindowExt;
    match janela.gtk_window() {
        Ok(w) => {
            w.set_type_hint(gtk::gdk::WindowTypeHint::Utility);
            w.set_skip_taskbar_hint(true);
            w.set_skip_pager_hint(true);
        }
        Err(e) => eprintln!("ilha: janela GTK indisponível: {e}"),
    }
}

#[cfg(not(target_os = "linux"))]
fn marcar_utilitaria(_janela: &tauri::WebviewWindow) {}

/// Pinta a ilha por software, numa camada só. Com a composição acelerada do
/// WebKitGTK na janela transparente, a camada do fundo e da borda deixava de
/// ser atualizada enquanto a do texto seguia: a ilha aparecia só com capa e
/// títulos soltos sobre o app de trás (prints de 10/12/2026), e redesenhar a
/// janela (`repintar_gtk`, opacidade no CSS) não alcançava essa camada. A
/// janela é pequena; o custo de pintar sem GPU é desprezível.
#[cfg(target_os = "linux")]
fn sem_aceleracao(janela: &tauri::WebviewWindow) {
    let r = janela.with_webview(|wv| {
        use gtk::glib::{self, gobject_ffi::GObject, prelude::*, translate::from_glib_none};
        // `settings` não é legível como propriedade GObject; a função C já
        // está na libwebkit2gtk que o Tauri liga (sem dependência nova).
        extern "C" {
            fn webkit_web_view_get_settings(web_view: *mut GObject) -> *mut GObject;
        }
        let webview: glib::Object = wv.inner().upcast();
        // SAFETY: `webview` é um WebKitWebView vivo (vem do Tauri) e a função
        // devolve uma referência emprestada, que `from_glib_none` passa a reter.
        let ptr = unsafe { webkit_web_view_get_settings(webview.as_ptr()) };
        if ptr.is_null() {
            eprintln!("ilha: WebKit sem configurações");
            return;
        }
        let settings: glib::Object = unsafe { from_glib_none(ptr) };
        const PROP: &str = "hardware-acceleration-policy";
        let valor = settings
            .find_property(PROP)
            .and_then(|spec| glib::EnumClass::with_type(spec.value_type()))
            .and_then(|classe| classe.to_value_by_nick("never"));
        match valor {
            Some(v) => settings.set_property_from_value(PROP, &v),
            None => eprintln!("ilha: WebKit sem a opção {PROP}"),
        }
    });
    if let Err(e) = r {
        eprintln!("ilha: não deu para desligar a aceleração: {e}");
    }
}

#[cfg(not(target_os = "linux"))]
fn sem_aceleracao(_janela: &tauri::WebviewWindow) {}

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

/// Se o ponteiro do sistema está sobre a ilha. O `mouseleave` do WebView se
/// perde quando a janela muda de tamanho ou de lugar debaixo do ponteiro, e a
/// ilha ficava aberta para sempre; a ilha confere por aqui enquanto aberta.
#[tauri::command]
pub fn ilha_cursor_dentro(app: AppHandle) -> Result<bool, String> {
    let Some(ilha) = app.get_webview_window(ILHA) else {
        return Err("A ilha não está aberta.".into());
    };
    // No Wayland nativo as posições voltam zeradas ou erradas; com erro, a ilha
    // fica só com o `mouseleave` e não recolhe com o mouse em cima.
    if crate::WAYLAND_NATIVO.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("Posição do ponteiro indisponível no Wayland nativo.".into());
    }
    let c = app.cursor_position().map_err(|e| e.to_string())?;
    let pos = ilha.outer_position().map_err(|e| e.to_string())?;
    // Com a moldura fixa, a janela é maior que a ilha: vale o retângulo dela.
    if let Some([x, y, largura, altura]) = *AREA.lock().map_err(|e| e.to_string())? {
        let escala = ilha.scale_factor().unwrap_or(1.0);
        let px = pos.x + (x * escala).round() as i32;
        let py = pos.y + (y * escala).round() as i32;
        return Ok(dentro(c.x, c.y, px, py, (largura * escala).round() as u32, (altura * escala).round() as u32));
    }
    let tam = ilha.outer_size().map_err(|e| e.to_string())?;
    Ok(dentro(c.x, c.y, pos.x, pos.y, tam.width, tam.height))
}

/// Retângulo da ilha dentro da janela, em px CSS, quando a janela é uma
/// moldura fixa maior que ela (Linux). `None` = a janela é a própria ilha.
static AREA: std::sync::Mutex<Option<[f64; 4]>> = std::sync::Mutex::new(None);

/// Só o retângulo da ilha recebe o mouse; o resto da moldura deixa o clique
/// passar para o app de trás.
///
/// No Linux a janela da ilha não muda mais de tamanho a cada estado: no
/// WebKitGTK com janela transparente, a área que mudava de tamanho ficava sem
/// pintar e a ilha "encolhia" aos pedaços (prints de 10/12/2026), e nem
/// redesenhar nem pintar por software resolveu. A janela fica do tamanho da
/// ilha aberta e o CSS posiciona a ilha dentro dela; o recorte de entrada
/// (`input_shape_combine_region`) faz o resto. Devolve `false` onde não há
/// recorte (Windows): lá a janela continua acompanhando a ilha.
#[tauri::command]
pub fn ilha_area_clicavel(app: AppHandle, x: f64, y: f64, largura: f64, altura: f64) -> Result<bool, String> {
    let Some(ilha) = app.get_webview_window(ILHA) else {
        return Err("A ilha não está aberta.".into());
    };
    if !cfg!(target_os = "linux") {
        return Ok(false);
    }
    *AREA.lock().map_err(|e| e.to_string())? = Some([x, y, largura, altura]);
    recortar_entrada(&ilha, x, y, largura, altura);
    Ok(true)
}

#[cfg(target_os = "linux")]
fn recortar_entrada(janela: &tauri::WebviewWindow, x: f64, y: f64, largura: f64, altura: f64) {
    let j = janela.clone();
    let _ = janela.run_on_main_thread(move || {
        use gtk::prelude::WidgetExt;
        let Ok(w) = j.gtk_window() else { return };
        let Some(gdk) = w.window() else { return };
        // Coordenadas do GDK são lógicas, como as do CSS.
        let r = gtk::cairo::RectangleInt::new(
            x.floor() as i32,
            y.floor() as i32,
            largura.ceil().max(1.0) as i32,
            altura.ceil().max(1.0) as i32,
        );
        gdk.input_shape_combine_region(&gtk::cairo::Region::create_rectangle(&r), 0, 0);
    });
}

#[cfg(not(target_os = "linux"))]
fn recortar_entrada(_janela: &tauri::WebviewWindow, _x: f64, _y: f64, _largura: f64, _altura: f64) {}

fn dentro(cx: f64, cy: f64, x: i32, y: i32, largura: u32, altura: u32) -> bool {
    cx >= x as f64 && cy >= y as f64 && cx < x as f64 + largura as f64 && cy < y as f64 + altura as f64
}

#[cfg(test)]
mod testes {
    use super::dentro;

    #[test]
    fn ponteiro_dentro_e_fora_da_ilha() {
        assert!(dentro(710.0, 50.0, 700, 44, 520, 58));
        assert!(!dentro(699.0, 50.0, 700, 44, 520, 58));
        assert!(!dentro(1220.0, 50.0, 700, 44, 520, 58));
        assert!(!dentro(710.0, 102.0, 700, 44, 520, 58));
    }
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
    let geracao = GERACAO.fetch_add(1, Ordering::SeqCst) + 1;
    ilha.set_size(tauri::PhysicalSize::new(largura.max(1), altura.max(1))).map_err(|e| e.to_string())?;
    ilha.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    repintar_gtk(&ilha);
    // O gerenciador de janelas (KWin no X11) pode receber a posição antes do
    // tamanho novo e empurrar a janela para caber na tela com a largura
    // antiga. Reaplica quando o tamanho já assentou, se nada mais moveu a
    // ilha nesse meio tempo (um arrasto não pode levar um puxão para trás).
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        if GERACAO.load(Ordering::SeqCst) == geracao {
            let _ = ilha.set_position(PhysicalPosition::new(x, y));
        }
        repintar_gtk(&ilha);
        std::thread::sleep(std::time::Duration::from_millis(280));
        repintar_gtk(&ilha);
    });
    Ok(())
}

/// Invalida a janela GTK inteira (moldura e WebView). No WebKitGTK com janela
/// transparente, a área que a ilha ganha ao crescer ficava sem pintar — só o
/// que se atualizava sozinho aparecia (barra e tempo da mídia, ou a borda
/// direita dos cartões) — e a troca de opacidade no CSS nem sempre bastava.
#[cfg(target_os = "linux")]
fn repintar_gtk(janela: &tauri::WebviewWindow) {
    let j = janela.clone();
    let _ = janela.run_on_main_thread(move || {
        use gtk::prelude::WidgetExt;
        if let Ok(w) = j.gtk_window() {
            w.queue_draw();
        }
    });
}

#[cfg(not(target_os = "linux"))]
fn repintar_gtk(_janela: &tauri::WebviewWindow) {}

/// Conta as mudanças de geometria pedidas, para a reaplicação atrasada de
/// `ilha_aplicar_geometria` não desfazer um movimento mais novo.
static GERACAO: AtomicU64 = AtomicU64::new(0);

/// Move a ilha durante o arrasto, em pixels físicos, sem mexer no tamanho.
/// O arrasto é feito pela própria ilha, não pelo gerenciador de janelas: no
/// KWin, arrastar pela moldura do sistema até a borda da tela liga o encaixe
/// lateral (o retângulo cinza de meia tela) e solta a janela fora do lugar.
#[tauri::command]
pub fn ilha_mover(app: AppHandle, x: i32, y: i32) -> Result<(), String> {
    let Some(ilha) = app.get_webview_window(ILHA) else {
        return Err("A ilha não está aberta.".into());
    };
    GERACAO.fetch_add(1, Ordering::SeqCst);
    ilha.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())
}
