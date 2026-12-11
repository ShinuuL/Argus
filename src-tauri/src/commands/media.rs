//! Player de música.
//!
//! Dois modos:
//! - **Sistema:** controla a sessão de mídia ativa do Windows (qualquer app que
//!   publique mídia) via `GlobalSystemMediaTransportControlsSessionManager`.
//! - **Local:** toca arquivos de uma pasta com `rodio`, numa thread própria.
//!   Fim de faixa e erros chegam no evento `media-local`.
//!
//! Nenhuma falha gera panic: erros viram mensagens para a interface.
use super::blocking;
use crate::events::MEDIA_LOCAL;
use crate::state::AppCtx;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

// ---------------------------------------------------------------- mídia do sistema

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SystemMedia {
    pub title: String,
    pub artist: String,
    /// Identificador do app que está tocando.
    pub app: String,
    pub playing: bool,
    /// Posição da faixa em milissegundos; `None` quando o player não informa.
    pub position_ms: Option<i64>,
    /// Duração da faixa em milissegundos; `None` quando o player não informa.
    pub duration_ms: Option<i64>,
    /// Endereço da capa publicado pelo player (MPRIS `mpris:artUrl`), só para a
    /// interface saber quando pedir a capa de novo: o Brave troca o título
    /// antes e publica a miniatura nova um pouco depois.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art_key: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub enum MediaCmd {
    PlayPause,
    Next,
    Previous,
}

/// Teto para a capa do álbum: acima disso a imagem não vale o custo de trafegar em base64.
const MAX_ART_BYTES: u64 = 4 * 1024 * 1024;

#[cfg(windows)]
mod sistema {
    use super::{MediaCmd, SystemMedia, MAX_ART_BYTES};
    use base64::Engine;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    use windows::Storage::Streams::DataReader;

    fn session() -> Result<Option<Session>, String> {
        let mgr = Manager::RequestAsync()
            .and_then(|op| op.get())
            .map_err(|e| format!("mídia do sistema indisponível: {e}"))?;
        Ok(mgr.GetCurrentSession().ok())
    }

    /// Lê a sessão de mídia atual (bloqueante).
    pub fn current() -> Result<Option<SystemMedia>, String> {
        let Some(s) = session()? else { return Ok(None) };
        let mut out = SystemMedia {
            app: s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default(),
            ..Default::default()
        };
        if let Ok(props) = s.TryGetMediaPropertiesAsync().and_then(|op| op.get()) {
            out.title = props.Title().map(|h| h.to_string()).unwrap_or_default();
            out.artist = props.Artist().map(|h| h.to_string()).unwrap_or_default();
        }
        out.playing = s
            .GetPlaybackInfo()
            .and_then(|i| i.PlaybackStatus())
            .map(|st| st == Status::Playing)
            .unwrap_or(false);
        // O SMTC informa tempos em unidades de 100 ns; a interface usa ms.
        if let Ok(t) = s.GetTimelineProperties() {
            let ms = |v: windows::Foundation::TimeSpan| v.Duration / 10_000;
            if let Ok(end) = t.EndTime() {
                if end.Duration > 0 {
                    out.duration_ms = Some(ms(end));
                }
            }
            if let Ok(pos) = t.Position() {
                if pos.Duration >= 0 {
                    out.position_ms = Some(ms(pos));
                }
            }
        }
        Ok(Some(out))
    }

    /// Capa do álbum da sessão atual, como data URL. `None` quando o app não publica miniatura.
    ///
    /// Fica fora de `current` de propósito: a interface consulta a mídia a cada 2 s e a capa só
    /// quando a faixa muda, para não trafegar a imagem inteira em toda consulta.
    pub fn art() -> Result<Option<String>, String> {
        let Some(s) = session()? else { return Ok(None) };
        let Ok(props) = s.TryGetMediaPropertiesAsync().and_then(|op| op.get()) else { return Ok(None) };
        let Ok(stream) = props.Thumbnail().and_then(|t| t.OpenReadAsync()).and_then(|op| op.get()) else {
            return Ok(None);
        };
        let size = stream.Size().unwrap_or(0);
        if size == 0 || size > MAX_ART_BYTES {
            return Ok(None);
        }
        let mime = stream.ContentType().map(|h| h.to_string()).unwrap_or_default();
        let mime = if mime.starts_with("image/") { mime } else { "image/jpeg".into() };
        let reader = DataReader::CreateDataReader(&stream).map_err(|e| e.to_string())?;
        let read = reader
            .LoadAsync(size as u32)
            .and_then(|op| op.get())
            .map_err(|e| format!("falha ao ler a capa: {e}"))?;
        let mut bytes = vec![0u8; read as usize];
        reader.ReadBytes(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.is_empty() {
            return Ok(None);
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(Some(format!("data:{mime};base64,{b64}")))
    }

    pub fn send(cmd: MediaCmd) -> Result<(), String> {
        let Some(s) = session()? else { return Err("nenhuma mídia tocando".into()) };
        let op = match cmd {
            MediaCmd::PlayPause => s.TryTogglePlayPauseAsync(),
            MediaCmd::Next => s.TrySkipNextAsync(),
            MediaCmd::Previous => s.TrySkipPreviousAsync(),
        };
        op.and_then(|o| o.get()).map(|_| ()).map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "linux")]
mod sistema {
    //! MPRIS, o padrão de mídia do Linux (Spotify, navegadores, VLC...).
    //!
    //! A consulta é bloqueante e roda em `spawn_blocking` pelo chamador. Cada
    //! player expõe `Metadata`, `PlaybackStatus` e `Position`; a capa vem de
    //! `mpris:artUrl`, e só é lida quando é arquivo local — URL remota não
    //! entra, porque o Argus é offline.
    use super::{MediaCmd, SystemMedia, MAX_ART_BYTES};
    use base64::Engine;
    use dbus::arg;
    use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
    use dbus::blocking::Connection;
    use std::path::PathBuf;
    use std::time::Duration;

    const BUS: &str = "org.freedesktop.DBus";
    const PREFIXO: &str = "org.mpris.MediaPlayer2.";
    const CAMINHO: &str = "/org/mpris/MediaPlayer2";
    const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
    const ESPERA: Duration = Duration::from_millis(1500);

    fn conexao() -> Result<Connection, String> {
        Connection::new_session().map_err(|e| format!("sessão D-Bus indisponível: {e}"))
    }

    fn players(c: &Connection) -> Result<Vec<String>, String> {
        let p = c.with_proxy(BUS, "/org/freedesktop/DBus", ESPERA);
        let (nomes,): (Vec<String>,) = p.method_call(BUS, "ListNames", ()).map_err(|e| e.to_string())?;
        Ok(nomes.into_iter().filter(|n| n.starts_with(PREFIXO)).collect())
    }

    fn status(c: &Connection, dono: &str) -> Option<String> {
        c.with_proxy(dono, CAMINHO, ESPERA).get::<String>(PLAYER, "PlaybackStatus").ok()
    }

    /// Player preferido: o que está tocando; senão o primeiro que responde.
    fn preferido(c: &Connection, nomes: &[String]) -> Option<String> {
        let mut pausado = None;
        for nome in nomes {
            match status(c, nome).as_deref() {
                Some("Playing") => return Some(nome.clone()),
                Some("Paused") if pausado.is_none() => pausado = Some(nome.clone()),
                Some(_) if pausado.is_none() => pausado = Some(nome.clone()),
                _ => {}
            }
        }
        pausado
    }

    pub fn current() -> Result<Option<SystemMedia>, String> {
        let c = conexao()?;
        let nomes = players(&c)?;
        let Some(dono) = preferido(&c, &nomes) else { return Ok(None) };
        let p = c.with_proxy(dono.as_str(), CAMINHO, ESPERA);
        let meta: Option<arg::PropMap> = p.get(PLAYER, "Metadata").ok();
        let title = meta
            .as_ref()
            .and_then(|m| arg::prop_cast::<String>(m, "xesam:title"))
            .cloned()
            .unwrap_or_default();
        let artist = meta
            .as_ref()
            .and_then(|m| arg::prop_cast::<Vec<String>>(m, "xesam:artist"))
            .map(|v| v.join(", "))
            .unwrap_or_default();
        let duracao_us = meta
            .as_ref()
            .and_then(|m| arg::prop_cast::<i64>(m, "mpris:length"))
            .copied();
        // Data URL pode ser grande: a chave usa só o começo dela.
        let art_key = meta
            .as_ref()
            .and_then(|m| arg::prop_cast::<String>(m, "mpris:artUrl"))
            .map(|u| u.chars().take(256).collect::<String>());
        let posicao_us: Option<i64> = p.get(PLAYER, "Position").ok();
        Ok(Some(SystemMedia {
            title,
            artist,
            app: dono.trim_start_matches(PREFIXO).to_string(),
            playing: status(&c, &dono).as_deref() == Some("Playing"),
            position_ms: posicao_us.map(|us| (us / 1000).max(0)),
            duration_ms: duracao_us.map(|us| (us / 1000).max(0)),
            art_key,
        }))
    }

    /// `/caminho/da/capa` a partir de um `file://` (com %XX); `None` para o resto.
    fn caminho_da_capa(url: &str) -> Option<PathBuf> {
        let resto = url.strip_prefix("file://")?;
        let mut bytes = Vec::with_capacity(resto.len());
        let mut it = resto.as_bytes().iter().copied();
        while let Some(b) = it.next() {
            if b == b'%' {
                let hi = it.next()?;
                let lo = it.next()?;
                let hex = |c: u8| match c {
                    b'0'..=b'9' => Some(c - b'0'),
                    b'a'..=b'f' => Some(c - b'a' + 10),
                    b'A'..=b'F' => Some(c - b'A' + 10),
                    _ => None,
                };
                bytes.push(hex(hi)? * 16 + hex(lo)?);
            } else {
                bytes.push(b);
            }
        }
        let texto = String::from_utf8(bytes).ok()?;
        Some(PathBuf::from(texto))
    }

    /// Tipo pela assinatura do arquivo; a extensão só desempata. O Chromium e
    /// o Brave gravam a capa em `/tmp/.org.chromium.Chromium.XXXXXX`, sem
    /// extensão, e em PNG: pela extensão ela virava `image/jpeg`.
    fn mime_de(caminho: &std::path::Path, bytes: &[u8]) -> &'static str {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return "image/png";
        }
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return "image/jpeg";
        }
        if bytes.starts_with(b"GIF8") {
            return "image/gif";
        }
        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return "image/webp";
        }
        if bytes.starts_with(b"BM") {
            return "image/bmp";
        }
        match caminho.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("png") => "image/png",
            Some("webp") => "image/webp",
            Some("gif") => "image/gif",
            Some("bmp") => "image/bmp",
            _ => "image/jpeg",
        }
    }

    pub fn art() -> Result<Option<String>, String> {
        let c = conexao()?;
        let nomes = players(&c)?;
        let Some(dono) = preferido(&c, &nomes) else { return Ok(None) };
        let p = c.with_proxy(dono.as_str(), CAMINHO, ESPERA);
        let meta: Option<arg::PropMap> = p.get(PLAYER, "Metadata").ok();
        let Some(url) = meta.as_ref().and_then(|m| arg::prop_cast::<String>(m, "mpris:artUrl")) else {
            return Ok(None);
        };
        if let Some(data) = url.strip_prefix("data:image/") {
            if data.len() <= MAX_ART_BYTES as usize {
                return Ok(Some(url.clone()));
            }
            return Ok(None);
        }
        let Some(caminho) = caminho_da_capa(url) else { return Ok(None) };
        let Ok(meta_dados) = std::fs::metadata(&caminho) else { return Ok(None) };
        if meta_dados.len() == 0 || meta_dados.len() > MAX_ART_BYTES {
            return Ok(None);
        }
        let Ok(bytes) = std::fs::read(&caminho) else { return Ok(None) };
        let mime = mime_de(&caminho, &bytes);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(Some(format!("data:{mime};base64,{b64}")))
    }

    pub fn send(cmd: MediaCmd) -> Result<(), String> {
        let c = conexao()?;
        let nomes = players(&c)?;
        let dono = preferido(&c, &nomes).ok_or_else(|| "nenhuma mídia tocando".to_string())?;
        let p = c.with_proxy(dono.as_str(), CAMINHO, ESPERA);
        let metodo = match cmd {
            MediaCmd::PlayPause => "PlayPause",
            MediaCmd::Next => "Next",
            MediaCmd::Previous => "Previous",
        };
        p.method_call::<(), _, _, _>(PLAYER, metodo, ()).map_err(|e| e.to_string())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod sistema {
    use super::{MediaCmd, SystemMedia};
    pub fn current() -> Result<Option<SystemMedia>, String> {
        Err("controle de mídia do sistema não disponível nesta plataforma".into())
    }
    pub fn art() -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn send(_: MediaCmd) -> Result<(), String> {
        Err("controle de mídia do sistema não disponível nesta plataforma".into())
    }
}

// ---------------------------------------------------------------- arquivos locais

const AUDIO_EXT: &[&str] = &["mp3", "wav", "flac", "ogg", "m4a", "aac"];

/// Lista os arquivos de áudio de uma pasta (não recursivo), ordenados.
pub fn scan_folder(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| AUDIO_EXT.contains(&e.to_ascii_lowercase().as_str()))
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

enum LocalCmd {
    Play(PathBuf),
    Toggle,
    Stop,
    Volume(f32),
}

/// Payload do evento `media-local`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum LocalEvent {
    Error { message: String },
    /// A faixa terminou (a interface decide a próxima).
    Finished,
}

/// O que o player local está tocando agora. A playlist vive na interface da
/// janela principal; aqui só fica o suficiente para a ilha mostrar a faixa.
#[derive(Clone, Debug)]
struct LocalStatus {
    path: PathBuf,
    paused: bool,
}

/// Handle para a thread de áudio. `OutputStream` não é `Send`, por isso tudo vive lá.
pub struct LocalAudio {
    tx: mpsc::Sender<LocalCmd>,
    status: Arc<Mutex<Option<LocalStatus>>>,
}

impl LocalAudio {
    fn spawn(app: AppHandle) -> Self {
        let (tx, rx) = mpsc::channel::<LocalCmd>();
        let status = Arc::new(Mutex::new(None));
        let visto = Arc::clone(&status);
        std::thread::Builder::new()
            .name("argus-audio".into())
            .spawn(move || {
                audio_thread(rx, move |ev| {
                    let _ = app.emit(MEDIA_LOCAL, ev);
                }, visto)
            })
            .ok();
        Self { tx, status }
    }
    fn send(&self, c: LocalCmd) {
        let _ = self.tx.send(c);
    }
    /// Faixa local em reprodução, no mesmo formato da mídia do sistema.
    pub fn status(&self) -> Option<SystemMedia> {
        let s = self.status.lock().ok()?;
        let v = s.as_ref()?;
        let nome = v.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let titulo = nome.rsplit_once('.').map(|(n, _)| n).unwrap_or(&nome).to_string();
        Some(SystemMedia {
            title: titulo,
            artist: "Pasta local".into(),
            app: "Argus".into(),
            playing: !v.paused,
            position_ms: None,
            duration_ms: None,
            art_key: None,
        })
    }
}

fn audio_thread(rx: mpsc::Receiver<LocalCmd>, emit: impl Fn(LocalEvent), status: Arc<Mutex<Option<LocalStatus>>>) {
    use rodio::{Decoder, OutputStream, Sink};
    let (_stream, handle) = match OutputStream::try_default() {
        Ok(v) => v,
        Err(e) => {
            let message = format!("sem saída de áudio: {e}");
            emit(LocalEvent::Error { message: message.clone() });
            // Continua drenando comandos para não travar quem envia.
            while let Ok(cmd) = rx.recv() {
                if matches!(cmd, LocalCmd::Play(_)) {
                    emit(LocalEvent::Error { message: message.clone() });
                }
            }
            return;
        }
    };
    let mut sink: Option<Sink> = None;
    let mut volume = 0.7f32;
    let mut active = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(LocalCmd::Play(path)) => {
                if let Some(s) = sink.take() {
                    s.stop();
                }
                let res = std::fs::File::open(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|f| Decoder::new(std::io::BufReader::new(f)).map_err(|e| e.to_string()))
                    .and_then(|src| {
                        let s = Sink::try_new(&handle).map_err(|e| e.to_string())?;
                        s.set_volume(volume);
                        s.append(src);
                        Ok(s)
                    });
                match res {
                    Ok(s) => {
                        sink = Some(s);
                        active = true;
                        if let Ok(mut st) = status.lock() {
                            *st = Some(LocalStatus { path, paused: false });
                        }
                    }
                    Err(e) => {
                        active = false;
                        if let Ok(mut st) = status.lock() {
                            *st = None;
                        }
                        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        emit(LocalEvent::Error { message: format!("não foi possível tocar {name}: {e}") });
                    }
                }
            }
            Ok(LocalCmd::Toggle) => {
                if let Some(s) = &sink {
                    let pausado = !s.is_paused();
                    if pausado {
                        s.pause()
                    } else {
                        s.play()
                    }
                    if let Ok(mut st) = status.lock() {
                        if let Some(v) = st.as_mut() {
                            v.paused = pausado;
                        }
                    }
                }
            }
            Ok(LocalCmd::Stop) => {
                if let Some(s) = sink.take() {
                    s.stop();
                }
                active = false;
                if let Ok(mut st) = status.lock() {
                    *st = None;
                }
            }
            Ok(LocalCmd::Volume(v)) => {
                volume = v.clamp(0.0, 1.0);
                if let Some(s) = &sink {
                    s.set_volume(volume);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if active && sink.as_ref().map(|s| s.empty()).unwrap_or(false) {
            active = false;
            emit(LocalEvent::Finished);
        }
    }
}

/// Thread de áudio, criada no primeiro uso.
fn audio<'a>(app: &AppHandle, ctx: &'a AppCtx) -> &'a LocalAudio {
    ctx.audio.get_or_init(|| LocalAudio::spawn(app.clone()))
}

#[derive(Debug, Clone, Serialize)]
pub struct MusicFolder {
    pub dir: PathBuf,
    pub files: Vec<PathBuf>,
}

// ---------------------------------------------------------------- comandos

/// Mídia que está tocando no sistema (None se nada estiver tocando).
#[tauri::command]
pub async fn media_system_current() -> Result<Option<SystemMedia>, String> {
    blocking(sistema::current).await
}

/// O que a ilha mostra: a mídia do sistema e, sem ela, a faixa do player local
/// (`app` = "Argus"). Não liga a thread de áudio só para perguntar.
#[tauri::command]
pub async fn media_ilha_current(ctx: State<'_, AppCtx>) -> Result<Option<SystemMedia>, String> {
    let sistema = blocking(sistema::current).await.unwrap_or(None);
    if sistema.is_some() {
        return Ok(sistema);
    }
    Ok(ctx.audio.get().and_then(LocalAudio::status))
}

/// Capa do álbum da mídia do sistema, como data URL (None quando o app não publica a imagem).
#[tauri::command]
pub async fn media_system_art() -> Result<Option<String>, String> {
    blocking(sistema::art).await
}

/// Envia tocar/pausar, próxima ou anterior para a mídia do sistema. Devolve o estado novo.
#[tauri::command]
pub async fn media_system_command(cmd: MediaCmd) -> Result<Option<SystemMedia>, String> {
    blocking(move || sistema::send(cmd)).await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    blocking(sistema::current).await
}

/// Abre o seletor de pasta de músicas e lista os áudios dela (None se cancelar).
#[tauri::command]
pub async fn media_pick_folder(app: AppHandle) -> Result<Option<MusicFolder>, String> {
    blocking(move || {
        let Some(dir) = app.dialog().file().set_title("Pasta de músicas").blocking_pick_folder().and_then(|f| f.into_path().ok())
        else {
            return Ok(None);
        };
        let files = scan_folder(&dir);
        Ok(Some(MusicFolder { dir, files }))
    })
    .await
}

/// Lista os arquivos de áudio de uma pasta (mp3, wav, flac, ogg, m4a, aac).
#[tauri::command]
pub async fn media_scan_folder(dir: PathBuf) -> Result<Vec<PathBuf>, String> {
    blocking(move || Ok(scan_folder(&dir))).await
}

/// Toca um arquivo local (substitui a faixa atual).
#[tauri::command]
pub async fn media_local_play(app: AppHandle, ctx: State<'_, AppCtx>, path: PathBuf) -> Result<(), String> {
    audio(&app, &ctx).send(LocalCmd::Play(path));
    Ok(())
}

/// Alterna tocar/pausar da faixa local.
#[tauri::command]
pub async fn media_local_toggle(app: AppHandle, ctx: State<'_, AppCtx>) -> Result<(), String> {
    audio(&app, &ctx).send(LocalCmd::Toggle);
    Ok(())
}

/// Para a faixa local.
#[tauri::command]
pub async fn media_local_stop(app: AppHandle, ctx: State<'_, AppCtx>) -> Result<(), String> {
    audio(&app, &ctx).send(LocalCmd::Stop);
    Ok(())
}

/// Volume da faixa local, de 0.0 a 1.0.
#[tauri::command]
pub async fn media_local_volume(app: AppHandle, ctx: State<'_, AppCtx>, volume: f32) -> Result<(), String> {
    audio(&app, &ctx).send(LocalCmd::Volume(volume));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_filters_audio() {
        let d = tempfile::tempdir().unwrap();
        for f in ["b.MP3", "a.flac", "x.txt"] {
            std::fs::write(d.path().join(f), b"").unwrap();
        }
        let v = scan_folder(d.path());
        let names: Vec<_> = v.iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
        assert_eq!(names, vec!["a.flac", "b.MP3"]);
    }

    #[test]
    fn local_event_json_shape() {
        assert_eq!(serde_json::to_string(&LocalEvent::Finished).unwrap(), r#"{"type":"Finished"}"#);
        assert_eq!(
            serde_json::to_string(&LocalEvent::Error { message: "x".into() }).unwrap(),
            r#"{"type":"Error","message":"x"}"#
        );
    }
}
