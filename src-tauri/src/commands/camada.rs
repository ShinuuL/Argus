//! Ilha como superfície do gtk-layer-shell no Wayland nativo (KDE, Hyprland,
//! Sway…), do jeito do coucou (github.com/Louis-CFM/coucou, MIT,
//! `windows/src-tauri/src/platform/linux.rs`).
//!
//! No Wayland o compositor ignora posição e "sempre no topo" de janela comum;
//! uma superfície de camada (`zwlr_layer_shell_v1`) fica na camada overlay e é
//! posicionada pelo próprio app. A superfície tem o tamanho da moldura fixa
//! da ilha, ancorada no topo e à esquerda do monitor, e anda por margem. Ela
//! já cobriu o monitor inteiro com a ilha posicionada pelo CSS, mas o WebKitGTK
//! pintando 1920x1080 por software deixava a ilha aparecer aos pedaços (print
//! de 12/12/2026).
//!
//! A biblioteca é carregada com `dlopen` na hora: sem `libgtk-layer-shell.so.0`
//! o Argus abre como antes (XWayland), sem dependência nova no build nem no
//! pacote.
use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

extern "C" {
    fn dlopen(arquivo: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, simbolo: *const c_char) -> *mut c_void;
}
const RTLD_NOW: c_int = 2;
const RTLD_GLOBAL: c_int = 0x100;

pub const CAMADA_OVERLAY: c_int = 3;
pub const BORDA_ESQUERDA: c_int = 0;
pub const BORDA_DIREITA: c_int = 1;
pub const BORDA_TOPO: c_int = 2;
pub const BORDA_BAIXO: c_int = 3;
pub const TECLADO_NENHUM: c_int = 0;

type Janela = *mut c_void;

/// As chamadas do gtk-layer-shell que a ilha usa.
pub struct Api {
    pub suportado: unsafe extern "C" fn() -> c_int,
    pub iniciar: unsafe extern "C" fn(Janela),
    pub nome: unsafe extern "C" fn(Janela, *const c_char),
    pub camada: unsafe extern "C" fn(Janela, c_int),
    pub ancora: unsafe extern "C" fn(Janela, c_int, c_int),
    pub margem: unsafe extern "C" fn(Janela, c_int, c_int),
    pub monitor: unsafe extern "C" fn(Janela, *mut c_void),
    pub zona_exclusiva: unsafe extern "C" fn(Janela, c_int),
    pub teclado: unsafe extern "C" fn(Janela, c_int),
}

static API: OnceLock<Option<Api>> = OnceLock::new();

/// A biblioteca, se estiver instalada. Pode ser chamada antes do GTK iniciar.
pub fn api() -> Option<&'static Api> {
    API.get_or_init(carregar).as_ref()
}

fn carregar() -> Option<Api> {
    // SAFETY: nomes e assinaturas conferidos com gtk-layer-shell.h (0.6+);
    // um símbolo ausente devolve `None` antes de qualquer chamada.
    unsafe {
        let h = dlopen(c"libgtk-layer-shell.so.0".as_ptr(), RTLD_NOW | RTLD_GLOBAL);
        if h.is_null() {
            return None;
        }
        macro_rules! simbolo {
            ($nome:literal) => {{
                let p = dlsym(h, concat!($nome, "\0").as_ptr() as *const c_char);
                if p.is_null() {
                    return None;
                }
                std::mem::transmute::<*mut c_void, _>(p)
            }};
        }
        Some(Api {
            suportado: simbolo!("gtk_layer_is_supported"),
            iniciar: simbolo!("gtk_layer_init_for_window"),
            nome: simbolo!("gtk_layer_set_namespace"),
            camada: simbolo!("gtk_layer_set_layer"),
            ancora: simbolo!("gtk_layer_set_anchor"),
            margem: simbolo!("gtk_layer_set_margin"),
            monitor: simbolo!("gtk_layer_set_monitor"),
            zona_exclusiva: simbolo!("gtk_layer_set_exclusive_zone"),
            teclado: simbolo!("gtk_layer_set_keyboard_mode"),
        })
    }
}

/// Ponteiro C da janela GTK, para as funções do gtk-layer-shell.
pub fn ptr(w: &gtk::ApplicationWindow) -> Janela {
    use gtk::glib::translate::ToGlibPtr;
    use gtk::prelude::Cast;
    let w: &gtk::Window = w.upcast_ref();
    let p: *mut gtk::ffi::GtkWindow = w.to_glib_none().0;
    p as Janela
}

/// Transforma a janela numa superfície overlay, presa ao canto de cima à
/// esquerda do monitor (a posição vem das margens), que nunca
/// pega o teclado. Só vale antes de a janela ser realizada; devolve `false`
/// quando não deu (sem biblioteca, compositor sem layer-shell, janela já
/// mostrada) e a ilha segue como janela comum.
pub fn preparar(w: &gtk::ApplicationWindow) -> bool {
    use gtk::prelude::{GtkWindowExt, WidgetExt};
    let Some(api) = api() else { return false };
    // SAFETY: GTK já iniciado (a janela existe) e estamos na thread dele.
    if unsafe { (api.suportado)() } == 0 || w.is_realized() {
        return false;
    }
    // O tao dá às janelas sem moldura do Wayland uma barra de título vazia
    // (decoração do cliente), que recalcula a região de entrada a cada `map`
    // por cima da nossa. Superfície de camada não tem moldura.
    w.set_titlebar(None::<&gtk::Widget>);
    let p = ptr(w);
    // SAFETY: `p` é a GtkWindow viva desta janela, ainda não realizada.
    unsafe {
        (api.iniciar)(p);
        (api.nome)(p, c"argus-ilha".as_ptr());
        (api.camada)(p, CAMADA_OVERLAY);
        for (borda, presa) in [(BORDA_ESQUERDA, 1), (BORDA_DIREITA, 0), (BORDA_TOPO, 1), (BORDA_BAIXO, 0)] {
            (api.ancora)(p, borda, presa);
        }
        // -1: cobre também os painéis do sistema, sem empurrar nada.
        (api.zona_exclusiva)(p, -1);
        (api.teclado)(p, TECLADO_NENHUM);
    }
    true
}

/// Prende a superfície num monitor. Sem isso o compositor escolhe o monitor
/// com foco a cada vez que ela é mapeada.
pub fn prender_no_monitor(w: &gtk::ApplicationWindow, m: &gtk::gdk::Monitor) {
    use gtk::glib::translate::ToGlibPtr;
    let Some(api) = api() else { return };
    let mp: *mut gtk::gdk::ffi::GdkMonitor = m.to_glib_none().0;
    // SAFETY: janela e monitor vivos, na thread do GTK.
    unsafe { (api.monitor)(ptr(w), mp as *mut c_void) };
}

/// Leva a superfície para (x, y), em px lógicos a partir do canto de cima à
/// esquerda do monitor.
pub fn posicionar(w: &gtk::ApplicationWindow, x: i32, y: i32) {
    let Some(api) = api() else { return };
    let p = ptr(w);
    // SAFETY: janela viva, na thread do GTK.
    unsafe {
        (api.margem)(p, BORDA_ESQUERDA, x);
        (api.margem)(p, BORDA_TOPO, y);
    }
}
