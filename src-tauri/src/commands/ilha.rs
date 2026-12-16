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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};
use argus_core::agents::orchestrator::TaskId;

/// Avisa a janela principal para abrir uma conversa ou uma área.
pub const ILHA_NAV: &str = "ilha-nav";
/// Pede à ilha que volte para a posição padrão (Configurações › Aparência).
pub const ILHA_REPOSICIONAR: &str = "ilha-reposicionar";
/// Na superfície de camada: onde fica a moldura da ilha dentro dela (px CSS).
pub const ILHA_QUADRO: &str = "ilha-quadro";
/// Ponteiro entrou (`true`) ou saiu (`false`) da ilha, na superfície de camada.
pub const ILHA_PONTEIRO: &str = "ilha-ponteiro";

#[cfg(target_os = "linux")]
#[path = "camada.rs"]
mod camada;

/// A ilha virou superfície do gtk-layer-shell (ver `camada.rs`). Aí a janela
/// cobre o monitor e fica parada: posição e tamanho pedidos pelo frontend
/// viram o `Quadro`, desenhado pelo CSS, e não mexem na janela.
static CAMADA: AtomicBool = AtomicBool::new(false);

fn em_camada() -> bool {
    CAMADA.load(Ordering::Relaxed)
}

/// A biblioteca do gtk-layer-shell está instalada: o `main` pode deixar o app
/// no Wayland nativo em vez de subir pelo XWayland.
#[cfg(target_os = "linux")]
pub(crate) fn camada_disponivel() -> bool {
    camada::api().is_some()
}

/// Janela "virtual" da ilha na superfície de camada: posição e tamanho em px
/// físicos (o que o frontend pediu) e o deslocamento da moldura dentro da
/// superfície, em px lógicos.
#[derive(Clone, Copy, Debug)]
struct Quadro {
    x: i32,
    y: i32,
    largura: u32,
    altura: u32,
    dx: f64,
    dy: f64,
}

static QUADRO: std::sync::Mutex<Option<Quadro>> = std::sync::Mutex::new(None);

#[derive(Clone, Serialize)]
struct QuadroCss {
    x: f64,
    y: f64,
    largura: f64,
    altura: f64,
}

/// Deslocamento da moldura dentro da janela (zero fora da camada).
fn deslocamento() -> (f64, f64) {
    QUADRO.lock().ok().and_then(|q| *q).map(|q| (q.dx, q.dy)).unwrap_or((0.0, 0.0))
}

const MAIN: &str = "main";
const ILHA: &str = "ilha";
const OPCOES: &str = "opcoes";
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
    pub opcoes: bool,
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
    let camada = preparar_camada(&janela);
    if !camada {
        marcar_utilitaria(&janela);
    }
    vigiar_ponteiro(&janela);
    sem_aceleracao(&janela);
    janela.show()?;
    // Na camada não: no GTK isso zera o recorte de entrada, e a superfície do
    // tamanho do monitor seguraria todo clique até a ilha dizer onde está.
    if !camada {
        let _ = janela.set_ignore_cursor_events(false);
    }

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
/// toda janela comum. Como dock (`_NET_WM_WINDOW_TYPE_DOCK`, o mesmo do coucou)
/// ela sai do Alt+Tab e do pager, fica acima das janelas comuns e o KWin não
/// aplica o encaixe lateral; a ilha não tem campo de texto, então não perde
/// nada por não receber foco de teclado. `ARGUS_ILHA_UTILITY=1` volta ao tipo
/// utilitário de antes. O tipo só vale se for definido antes do mapeamento.
///
/// O GTK refaz a região de entrada ao mapear a janela: sem reaplicar o recorte
/// guardado em `AREA` a cada `map`, a moldura inteira voltava a segurar o
/// clique depois de esconder e mostrar a ilha.
#[cfg(target_os = "linux")]
fn marcar_utilitaria(janela: &tauri::WebviewWindow) {
    use gtk::prelude::{GtkWindowExt, WidgetExt, WidgetExtManual};
    match janela.gtk_window() {
        Ok(w) => {
            let utilitaria = std::env::var("ARGUS_ILHA_UTILITY").is_ok_and(|v| v == "1");
            w.set_type_hint(if utilitaria { gtk::gdk::WindowTypeHint::Utility } else { gtk::gdk::WindowTypeHint::Dock });
            w.set_accept_focus(false);
            w.set_keep_above(true);
            w.set_skip_taskbar_hint(true);
            w.set_skip_pager_hint(true);
            w.connect_map_event(|w, _| {
                if let Some(gdk) = w.window() {
                    aplicar_recorte(&gdk);
                }
                gtk::glib::Propagation::Proceed
            });
        }
        Err(e) => eprintln!("ilha: janela GTK indisponível: {e}"),
    }
}

#[cfg(not(target_os = "linux"))]
fn marcar_utilitaria(_janela: &tauri::WebviewWindow) {}

/// Tenta fazer da ilha uma superfície de camada (Wayland nativo com
/// gtk-layer-shell). `ARGUS_ILHA_X11=1` desliga; sem biblioteca, sem suporte
/// no compositor ou no XWayland, devolve `false` e a ilha segue janela comum.
#[cfg(target_os = "linux")]
fn preparar_camada(janela: &tauri::WebviewWindow) -> bool {
    use gtk::prelude::{WidgetExt, WidgetExtManual};
    if !crate::WAYLAND_NATIVO.load(Ordering::Relaxed) || std::env::var_os("ARGUS_ILHA_X11").is_some() {
        return false;
    }
    let Ok(w) = janela.gtk_window() else { return false };
    if !camada::preparar(&w) {
        eprintln!("ilha: gtk-layer-shell indisponível; a ilha fica como janela comum");
        return false;
    }
    CAMADA.store(true, Ordering::Relaxed);
    eprintln!("ilha: superfície de camada (gtk-layer-shell), realizada={}", w.is_realized());
    // O WebKitGTK numa superfície de camada recém-mapeada não pinta o primeiro
    // quadro (visto no coucou); esconder e mostrar uma vez, logo depois do
    // primeiro `map`, resolve. O GTK refaz a região de entrada a cada `map`.
    let remapeou = std::cell::Cell::new(false);
    w.connect_map_event(move |w, _| {
        if let Some(gdk) = w.window() {
            aplicar_recorte(&gdk);
        }
        if !remapeou.replace(true) {
            let w = w.clone();
            gtk::glib::idle_add_local_once(move || {
                w.hide();
                w.show_all();
                if let Some(gdk) = w.window() {
                    aplicar_recorte(&gdk);
                }
            });
        }
        gtk::glib::Propagation::Proceed
    });
    true
}

#[cfg(not(target_os = "linux"))]
fn preparar_camada(_janela: &tauri::WebviewWindow) -> bool {
    false
}

/// Entrada e saída do ponteiro na ilha, do jeito do coucou
/// (`watch_pointer_leave` em `platform/linux.rs`), avisadas à página por
/// `ilha-ponteiro` só quando mudam.
///
/// Na camada a página não recebe `mouseleave`, e os eventos de cruzamento do
/// GTK mentem: toda mudança da região de entrada (cada troca de estado da
/// ilha) solta uma saída seguida de reentrada com o ponteiro parado em cima.
/// Repassados um a um, a ilha recolhia debaixo do mouse. O vigia lê a cada
/// 100 ms o foco do ponteiro do GDK (o `wl_pointer` do compositor; no X11, a
/// janela sob o ponteiro): sobre a nossa é dentro, sobre outra é fora. Quando
/// o GDK não sabe (foco vazio logo depois de a região mudar), vale o último
/// cruzamento. A saída só é avisada depois de dois toques seguidos fora, para
/// a saída falsa com reentrada logo em seguida não passar.
#[cfg(target_os = "linux")]
fn vigiar_ponteiro(janela: &tauri::WebviewWindow) {
    use gtk::prelude::{DeviceExt, ObjectExt, SeatExt, WidgetExt};
    use std::cell::Cell;
    use std::rc::Rc;
    let Ok(w) = janela.gtk_window() else { return };
    // Último cruzamento do GTK. `Inferior` é o ponteiro indo para uma
    // subjanela nossa, não saída.
    let cruzou = Rc::new(Cell::new(false));
    for dentro in [true, false] {
        let c = cruzou.clone();
        let marcar = move |e: &gtk::gdk::EventCrossing| {
            if e.detail() != gtk::gdk::NotifyType::Inferior {
                c.set(dentro);
            }
            gtk::glib::Propagation::Proceed
        };
        if dentro {
            w.connect_enter_notify_event(move |_, e| marcar(e));
        } else {
            w.connect_leave_notify_event(move |_, e| marcar(e));
        }
    }
    let j = janela.clone();
    let fraca = w.downgrade();
    // Começa como "fora" sem avisar: até o primeiro "dentro" a página segue
    // pelos próprios eventos.
    let avisado = Cell::new(false);
    let fora_seguidas = Cell::new(0u8);
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        let Some(w) = fraca.upgrade() else { return gtk::glib::ControlFlow::Break };
        let foco = (|| {
            let nossa = w.window()?;
            let ponteiro = gtk::gdk::Display::default()?.default_seat()?.pointer()?;
            let (sob, _, _) = ponteiro.window_at_position();
            Some(sob.map(|s| s.toplevel() == nossa.toplevel()))
        })()
        .flatten();
        let dentro = foco.unwrap_or_else(|| cruzou.get());
        fora_seguidas.set(if dentro { 0 } else { fora_seguidas.get().saturating_add(1) });
        if !dentro && fora_seguidas.get() < 2 {
            return gtk::glib::ControlFlow::Continue;
        }
        if avisado.replace(dentro) != dentro {
            if std::env::var_os("ARGUS_ILHA_LOG").is_some() {
                eprintln!("ilha: ponteiro {} (foco do GDK: {foco:?})", if dentro { "entrou" } else { "saiu" });
            }
            let _ = j.emit_to(ILHA, ILHA_PONTEIRO, dentro);
        }
        gtk::glib::ControlFlow::Continue
    });
}

#[cfg(not(target_os = "linux"))]
fn vigiar_ponteiro(_janela: &tauri::WebviewWindow) {}

/// Aplica o recorte de entrada guardado (`AREA` + deslocamento da moldura).
/// Na camada, sem recorte conhecido, nada recebe o mouse: a superfície cobre
/// o monitor inteiro.
#[cfg(target_os = "linux")]
fn aplicar_recorte(gdk: &gtk::gdk::Window) {
    let area = AREA.lock().ok().and_then(|a| *a);
    let (dx, dy) = deslocamento();
    let regiao = match area {
        Some([x, y, largura, altura]) => gtk::cairo::Region::create_rectangle(&retangulo(x + dx, y + dy, largura, altura)),
        None if em_camada() => gtk::cairo::Region::create(),
        None => return,
    };
    gdk.input_shape_combine_region(&regiao, 0, 0);
}

/// Roda `f` na thread do GTK: na hora, se já está nela (comando síncrono do
/// Tauri), ou pela fila da janela.
#[cfg(target_os = "linux")]
fn no_gtk(janela: &tauri::WebviewWindow, f: impl FnOnce() + Send + 'static) {
    if gtk::is_initialized_main_thread() {
        f();
    } else {
        let _ = janela.run_on_main_thread(f);
    }
}

/// Leva a moldura da ilha para (x, y) em px físicos, na superfície de camada:
/// prende a superfície no monitor desse ponto, move por margem, ajusta o
/// tamanho da superfície ao da moldura e guarda o `Quadro`.
#[cfg(target_os = "linux")]
fn posicionar_camada(app: &AppHandle, ilha: &tauri::WebviewWindow, x: i32, y: i32, largura: u32, altura: u32) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let j = ilha.clone();
    no_gtk(ilha, move || {
        use gtk::prelude::{MonitorExt, WidgetExt};
        let r = (|| {
            let w = j.gtk_window().ok()?;
            let display = WidgetExt::display(&w);
            let lista: Vec<gtk::gdk::Monitor> = (0..display.n_monitors()).filter_map(|i| display.monitor(i)).collect();
            let (cx, cy) = (x as f64 + largura as f64 / 2.0, y as f64 + altura as f64 / 2.0);
            let m = lista
                .iter()
                .find(|m| {
                    let g = m.geometry();
                    let s = m.scale_factor().max(1) as f64;
                    cx >= g.x() as f64 * s && cx < (g.x() + g.width()) as f64 * s && cy >= g.y() as f64 * s && cy < (g.y() + g.height()) as f64 * s
                })
                .or(lista.first())?
                .clone();
            let g = m.geometry();
            let s = m.scale_factor().max(1) as f64;
            let novo = MONITOR_PRESO.with(|c| {
                let chave = (g.x(), g.y());
                c.replace(Some(chave)) != Some(chave)
            });
            if novo {
                camada::prender_no_monitor(&w, &m);
            }
            let (lx, ly) = (x as f64 / s - g.x() as f64, y as f64 / s - g.y() as f64);
            camada::posicionar(&w, lx.round() as i32, ly.round() as i32);
            let (lw, lh) = ((largura as f64 / s).round() as i32, (altura as f64 / s).round() as i32);
            w.set_size_request(lw, lh);
            gtk::prelude::GtkWindowExt::resize(&w, lw, lh);
            Some((lx, ly, s))
        })();
        let _ = tx.send(r);
    });
    let (dx, dy, s) = rx
        .recv_timeout(std::time::Duration::from_millis(500))
        .ok()
        .flatten()
        .ok_or_else(|| "Monitor da ilha indisponível.".to_string())?;
    if std::env::var_os("ARGUS_ILHA_LOG").is_some() {
        eprintln!("ilha: quadro x={x} y={y} {largura}x{altura} -> deslocamento ({dx:.0}, {dy:.0}) escala {s}");
    }
    // A superfície já está no lugar (margens): dentro dela a moldura começa em
    // (0, 0), sem deslocamento no CSS nem no recorte de entrada.
    *QUADRO.lock().map_err(|e| e.to_string())? = Some(Quadro { x, y, largura, altura, dx: 0.0, dy: 0.0 });
    app.emit_to(ILHA, ILHA_QUADRO, QuadroCss { x: 0.0, y: 0.0, largura: largura as f64 / s, altura: altura as f64 / s })
        .map_err(|e| e.to_string())?;
    recortar_entrada(ilha);
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn posicionar_camada(_app: &AppHandle, _ilha: &tauri::WebviewWindow, _x: i32, _y: i32, _largura: u32, _altura: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "linux")]
thread_local! {
    /// Origem lógica do monitor em que a superfície está presa (thread do GTK).
    static MONITOR_PRESO: std::cell::Cell<Option<(i32, i32)>> = const { std::cell::Cell::new(None) };
}

/// Ponteiro sobre a ilha, na camada. No Wayland não há posição global do
/// ponteiro; o GDK sabe se ele está sobre uma superfície nossa (entrada e
/// saída do `wl_pointer`) e onde, relativo a ela.
#[cfg(target_os = "linux")]
fn cursor_na_camada(ilha: &tauri::WebviewWindow) -> Result<bool, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let j = ilha.clone();
    no_gtk(ilha, move || {
        use gtk::prelude::{DeviceExt, SeatExt, WidgetExt};
        let r = (|| {
            let w = j.gtk_window().ok()?;
            let nossa = w.window()?;
            let ponteiro = gtk::gdk::Display::default()?.default_seat()?.pointer()?;
            let log = std::env::var_os("ARGUS_ILHA_LOG").is_some();
            let (sob, _, _) = ponteiro.window_at_position();
            // Logo depois de a região de entrada mudar, o compositor solta o
            // foco do ponteiro por um instante e não há janela embaixo, mesmo
            // com o mouse sobre a ilha. Isso não é "fora": é "não sei". A ilha
            // ignora o erro e recolhe pelo `mouseleave`, que na camada é
            // confiável porque a janela não muda de tamanho.
            let Some(sob) = sob else {
                if log { eprintln!("ilha: ponteiro sem janela embaixo"); }
                return None;
            };
            if sob.toplevel() != nossa.toplevel() {
                if log { eprintln!("ilha: ponteiro sobre outra janela"); }
                return Some(false);
            }
            let (_, px, py, _) = nossa.device_position(&ponteiro);
            if log { eprintln!("ilha: ponteiro em ({px}, {py}), área {:?}", AREA.lock().ok().and_then(|a| *a)); }
            let Some([x, y, largura, altura]) = AREA.lock().ok().and_then(|a| *a) else { return Some(false) };
            let (dx, dy) = deslocamento();
            let (px, py) = (px as f64, py as f64);
            Some(px >= x + dx && px < x + dx + largura && py >= y + dy && py < y + dy + altura)
        })();
        let _ = tx.send(r);
    });
    rx.recv_timeout(std::time::Duration::from_millis(500))
        .ok()
        .flatten()
        .ok_or_else(|| "Ponteiro indisponível.".to_string())
}

#[cfg(not(target_os = "linux"))]
fn cursor_na_camada(_ilha: &tauri::WebviewWindow) -> Result<bool, String> {
    Err("Sem camada fora do Linux.".into())
}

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
    if em_camada() {
        let q = QUADRO.lock().map_err(|e| e.to_string())?.ok_or_else(|| "A ilha ainda não foi posicionada.".to_string())?;
        return Ok(IlhaGeometria { x: q.x, y: q.y, largura: q.largura, altura: q.altura });
    }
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
    if em_camada() {
        return cursor_na_camada(&ilha);
    }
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
    if std::env::var_os("ARGUS_ILHA_LOG").is_some() {
        eprintln!("ilha: área clicável ({x:.0}, {y:.0}) {largura:.0}x{altura:.0}, deslocamento {:?}", deslocamento());
    }
    recortar_entrada(&ilha);
    // Na camada a janela cobre o monitor e não muda de tamanho: sem invalidar
    // a janela GTK, a área que a ilha ganha ao abrir ficava sem fundo nem borda.
    if em_camada() {
        repintar_durante(&ilha, 700);
    }
    Ok(true)
}

#[cfg(target_os = "linux")]
fn recortar_entrada(janela: &tauri::WebviewWindow) {
    let j = janela.clone();
    no_gtk(janela, move || {
        use gtk::prelude::WidgetExt;
        let Ok(w) = j.gtk_window() else { return };
        if let Some(gdk) = w.window() {
            aplicar_recorte(&gdk);
        }
    });
}

#[cfg(not(target_os = "linux"))]
fn recortar_entrada(_janela: &tauri::WebviewWindow) {}

/// Retângulo do recorte de entrada. Coordenadas do GDK são lógicas, como as do CSS.
#[cfg(target_os = "linux")]
fn retangulo(x: f64, y: f64, largura: f64, altura: f64) -> gtk::cairo::RectangleInt {
    gtk::cairo::RectangleInt::new(x.floor() as i32, y.floor() as i32, largura.ceil().max(1.0) as i32, altura.ceil().max(1.0) as i32)
}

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

/// Foco das janelas do app. O som de aviso só toca quando nenhuma está com foco.
#[tauri::command]
pub fn ilha_focus(app: AppHandle) -> IlhaFocus {
    let foco = |label: &str| app.get_webview_window(label).and_then(|w| w.is_focused().ok()).unwrap_or(false);
    IlhaFocus { main: foco(MAIN), ilha: foco(ILHA), opcoes: foco(OPCOES) }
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
    if em_camada() {
        // A camada overlay já fica acima de tudo.
        return Ok(());
    }
    ilha.set_always_on_top(true).map_err(|e| e.to_string())
}

/// Leva a ilha para a posição pedida, em pixels físicos, e devolve o que foi
/// aplicado. Centralizar no Rust evita divergência de escala entre as janelas.
#[tauri::command]
pub fn ilha_aplicar_geometria(app: AppHandle, x: i32, y: i32, largura: u32, altura: u32) -> Result<(), String> {
    let Some(ilha) = app.get_webview_window(ILHA) else {
        return Err("A ilha não está aberta.".into());
    };
    if em_camada() {
        return posicionar_camada(&app, &ilha, x, y, largura, altura);
    }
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

/// Redesenha a janela inteira a cada quadro por `ms`. Na superfície de camada
/// a ilha encolhendo deixava pedaços da completa pintados (linhas da lista
/// soltas, sem fundo; print de 12/12/2026): o WebKit invalida só o que muda
/// e o que ficou transparente não era limpo. Um pedido novo recomeça a conta.
#[cfg(target_os = "linux")]
fn repintar_durante(janela: &tauri::WebviewWindow, ms: u64) {
    static ATE: AtomicU64 = AtomicU64::new(0);
    static RODANDO: AtomicBool = AtomicBool::new(false);
    let agora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    ATE.store(agora + ms, Ordering::SeqCst);
    if RODANDO.swap(true, Ordering::SeqCst) {
        return;
    }
    let j = janela.clone();
    no_gtk(janela, move || {
        use gtk::prelude::WidgetExt;
        let Ok(w) = j.gtk_window() else {
            RODANDO.store(false, Ordering::SeqCst);
            return;
        };
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
            w.queue_draw();
            let agora = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            if agora < ATE.load(Ordering::SeqCst) {
                gtk::glib::ControlFlow::Continue
            } else {
                RODANDO.store(false, Ordering::SeqCst);
                gtk::glib::ControlFlow::Break
            }
        });
    });
}

#[cfg(not(target_os = "linux"))]
fn repintar_durante(_janela: &tauri::WebviewWindow, _ms: u64) {}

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
    if em_camada() {
        let q = QUADRO.lock().map_err(|e| e.to_string())?.ok_or_else(|| "A ilha ainda não foi posicionada.".to_string())?;
        return posicionar_camada(&app, &ilha, x, y, q.largura, q.altura);
    }
    ilha.set_position(PhysicalPosition::new(x, y)).map_err(|e| e.to_string())
}
