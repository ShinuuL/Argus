//! Sistema: uso de CPU/memória, abrir URL no navegador, confirmação nativa e dados do app.
use super::{blocking, err};
use crate::state::AppCtx;
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct SystemUsage {
    /// CPU global em % (0–100).
    pub cpu: f32,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct AppInfo {
    pub version: String,
    /// Caminho do banco em uso (None = histórico desligado).
    pub db_path: Option<PathBuf>,
    pub has_db: bool,
    /// Pasta de dados do Argus, se existir.
    pub data_dir: Option<PathBuf>,
}

/// CPU e memória do sistema. A CPU é a média desde a chamada anterior:
/// chame a cada ~2 s. A primeira leitura só abre os contadores e devolve 0,
/// para não deixar o pet preso num falso 100%.
#[tauri::command]
pub async fn system_usage(ctx: State<'_, AppCtx>) -> Result<SystemUsage, String> {
    let sys = ctx.sys.clone();
    blocking(move || {
        let mut guard = sys.lock().map_err(err)?;
        let first = guard.is_none();
        if first {
            *guard = Some(sysinfo::System::new().map_err(err)?);
        }
        let Some(sys) = guard.as_mut() else { return Ok(SystemUsage::default()) };
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        Ok(SystemUsage {
            cpu: if first { 0.0 } else { sys.global_cpu_usage().clamp(0.0, 100.0) },
            mem_used_mb: sys.used_memory() / 1_048_576,
            mem_total_mb: sys.total_memory() / 1_048_576,
        })
    })
    .await
}

/// Só http(s): a URL vai para o shell do sistema.
pub fn is_web_url(url: &str) -> bool {
    let u = url.trim();
    (u.starts_with("http://") || u.starts_with("https://")) && !u.chars().any(|c| c.is_control() || c == '"')
}

/// Abre uma URL http(s) no navegador padrão.
#[tauri::command]
pub async fn system_open_url(url: String) -> Result<(), String> {
    if !is_web_url(&url) {
        return Err("Só é possível abrir endereços http:// ou https://.".into());
    }
    open_with_system(url.trim().to_string()).await
}

/// Entrega a URL ao programa padrão do sistema (navegador, Obsidian...). Quem chama
/// valida a URL antes.
pub async fn open_with_system(url: String) -> Result<(), String> {
    blocking(move || {
        #[cfg(windows)]
        let r = {
            use std::os::windows::process::CommandExt;
            // rundll32 recebe a URL como argumento único (sem passar pelo cmd).
            std::process::Command::new("rundll32")
                .args(["url.dll,FileProtocolHandler", &url])
                .creation_flags(0x0800_0000)
                .spawn()
        };
        #[cfg(target_os = "macos")]
        let r = std::process::Command::new("open").arg(&url).spawn();
        #[cfg(all(unix, not(target_os = "macos")))]
        let r = {
            let mut c = std::process::Command::new("xdg-open");
            argus_core::login_path::clean_child_env(&mut c);
            c.arg(&url).spawn()
        };
        r.map(|_| ()).map_err(|e| format!("Não foi possível abrir {url}: {e}"))
    })
    .await
}

/// Caixa nativa de confirmação Sim/Não. true = Sim.
#[tauri::command]
pub async fn system_confirm(app: AppHandle, title: String, message: String, warn: Option<bool>) -> Result<bool, String> {
    blocking(move || {
        let kind = if warn.unwrap_or(false) { MessageDialogKind::Warning } else { MessageDialogKind::Info };
        Ok(app
            .dialog()
            .message(message)
            .title(title)
            .kind(kind)
            .buttons(MessageDialogButtons::OkCancelCustom("Sim".into(), "Não".into()))
            .blocking_show())
    })
    .await
}

/// Versão do app e onde ficam os dados.
#[tauri::command]
pub async fn app_info(app: AppHandle, ctx: State<'_, AppCtx>) -> Result<AppInfo, String> {
    Ok(AppInfo {
        version: app.package_info().version.to_string(),
        db_path: ctx.db_path.clone(),
        has_db: ctx.orch.db().is_some(),
        data_dir: argus_core::paths::data_dir(),
    })
}

#[cfg(test)]
mod tests {
    use super::is_web_url;

    #[test]
    fn only_web_urls_are_opened() {
        assert!(is_web_url("http://localhost:5173"));
        assert!(is_web_url(" https://exemplo.dev/a?b=1&c=2 "));
        assert!(!is_web_url("file:///C:/Windows/system32/calc.exe"));
        assert!(!is_web_url("calc.exe"));
        assert!(!is_web_url("http://a\" & calc"));
        assert!(!is_web_url("https://a\nb"));
    }
}

/// Estado do plugin do "Apontar" na Prévia neste projeto (ver `argus_core::previa`).
#[tauri::command]
pub async fn preview_plugin_status(project: PathBuf) -> Result<argus_core::previa::EstadoPlugin, String> {
    blocking(move || Ok(argus_core::previa::estado(&project))).await
}

/// Copia o plugin para `.argus/argus-apontar.mjs` do projeto. Só em pasta com
/// `package.json`: é um plugin de Vite, e o caminho vem da interface.
#[tauri::command]
pub async fn preview_plugin_install(project: PathBuf) -> Result<argus_core::previa::EstadoPlugin, String> {
    blocking(move || {
        if !project.join("package.json").is_file() {
            return Err("a pasta não tem package.json; o plugin é para projetos com Vite".into());
        }
        argus_core::previa::instalar(&project).map_err(err)?;
        Ok(argus_core::previa::estado(&project))
    })
    .await
}

/// Mockups gravados em `.argus/mockups/` do projeto (ver `argus_core::previa`).
#[tauri::command]
pub async fn preview_mockups(project: PathBuf) -> Result<Vec<argus_core::previa::Mockup>, String> {
    blocking(move || Ok(argus_core::previa::mockups(&project))).await
}

/// Conteúdo de um mockup, para o `iframe` com `srcdoc` da Prévia, já com o
/// cliente do Apontar (o arquivo no disco fica como o agente gravou).
#[tauri::command]
pub async fn preview_mockup_read(project: PathBuf, name: String) -> Result<String, String> {
    blocking(move || argus_core::previa::ler_mockup(&project, &name).map(|h| argus_core::previa::mockup_apontavel(&h))).await
}

/// Foto da janela do Argus, em PNG (base64), para o "Apontar na tela" mandar o
/// recorte do elemento junto do pedido. O recorte é feito na interface, que
/// sabe onde o elemento está; aqui só sai a janela inteira.
///
/// Sem dependência nova: cada sistema usa a ferramenta que já tem.
/// - Linux/KDE: `spectacle -b -n -a -e` (janela ativa, sem moldura). No
///   Wayland é o único jeito de uma janela se fotografar sem portal: a posição
///   global não é conhecida pelo app.
/// - Linux/X11 sem spectacle: `import` do ImageMagick, pela posição da janela.
/// - Windows: `CopyFromScreen` do .NET pelo PowerShell, na posição da janela.
///
/// A janela é a ativa na hora (o usuário acabou de clicar nela) e não tem
/// moldura do sistema (`decorations: false`), então a foto é só o WebView.
#[tauri::command]
pub async fn window_snapshot(window: tauri::WebviewWindow) -> Result<String, String> {
    use base64::Engine;
    let pos = window.outer_position().map_err(err)?;
    let size = window.outer_size().map_err(err)?;
    blocking(move || {
        let dir = std::env::temp_dir().join("argus-snapshot");
        std::fs::create_dir_all(&dir).map_err(err)?;
        let file = dir.join(format!("janela-{}.png", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let (x, y, w, h) = (pos.x, pos.y, size.width, size.height);
        let ok = capturar(&file, x, y, w, h)?;
        if !ok || !file.exists() {
            return Err("não consegui fotografar a janela".into());
        }
        let bytes = std::fs::read(&file).map_err(err)?;
        let _ = std::fs::remove_file(&file);
        Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
    })
    .await
}

#[cfg(windows)]
fn capturar(file: &std::path::Path, x: i32, y: i32, w: u32, h: u32) -> Result<bool, String> {
    use std::os::windows::process::CommandExt;
    let alvo = file.to_string_lossy().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Drawing; $b = New-Object System.Drawing.Bitmap {w}, {h}; \
         $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen({x}, {y}, 0, 0, $b.Size); \
         $b.Save('{alvo}', [System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $b.Dispose()"
    );
    let st = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .status()
        .map_err(|e| format!("PowerShell não abriu: {e}"))?;
    Ok(st.success())
}

#[cfg(not(windows))]
fn capturar(file: &std::path::Path, x: i32, y: i32, w: u32, h: u32) -> Result<bool, String> {
    let alvo = file.to_string_lossy().to_string();
    if argus_core::agents::provider::which_bin("spectacle").is_some() {
        let st = std::process::Command::new("spectacle")
            .args(["-b", "-n", "-a", "-e", "-o", &alvo])
            .status()
            .map_err(|e| format!("spectacle não abriu: {e}"))?;
        return Ok(st.success());
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_none() && argus_core::agents::provider::which_bin("import").is_some() {
        let st = std::process::Command::new("import")
            .args(["-window", "root", "-crop", &format!("{w}x{h}+{x}+{y}"), "+repage", &alvo])
            .status()
            .map_err(|e| format!("import não abriu: {e}"))?;
        return Ok(st.success());
    }
    Err("para fotografar a janela, instale o spectacle (KDE) ou, no X11, o ImageMagick".into())
}
