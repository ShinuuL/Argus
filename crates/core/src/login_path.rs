//! PATH do shell de login, no Linux.
//!
//! Aberto pelo menu ou pelo gerenciador de arquivos, o Argus herda o PATH da
//! sessão gráfica, sem o que o shell de login acrescenta (`~/.cargo/bin`, por
//! exemplo, costuma vir do `config.fish` ou do `.zprofile`). Os agentes e
//! terminais nascem desse PATH e não acham as ferramentas do usuário. O
//! AppImage ainda põe as pastas dele (`$APPDIR/usr/bin`) na frente.
//!
//! Na partida, o Argus pergunta o PATH ao shell do usuário e monta: primeiro o
//! do shell, depois o que só existia no herdado, e por último as pastas do
//! AppImage. Se o shell demorar ou falhar, o PATH herdado fica como estava.

use std::time::Duration;

/// Marcadores em volta da resposta: o shell interativo pode imprimir saudação
/// ou aviso antes e depois.
const INICIO: &str = "__ARGUS_PATH_INICIO__";
const FIM: &str = "__ARGUS_PATH_FIM__";
const PRAZO: Duration = Duration::from_secs(5);

/// Variáveis que o AppRun aponta para dentro da imagem e que o Argus não usa.
/// `LD_LIBRARY_PATH` e as do GTK ficam: o WebKit precisa delas.
#[cfg(target_os = "linux")]
const ENV_DO_APPIMAGE: [&str; 3] = ["PYTHONHOME", "PYTHONPATH", "PERLLIB"];

/// Alguma das pastas de `valor` (separadas por `:`) fica dentro de `appdir`.
pub fn points_into(valor: &str, appdir: &str) -> bool {
    let a = appdir.trim_end_matches('/');
    !a.is_empty() && valor.split(':').any(|p| p.starts_with(a))
}

/// Troca o PATH do processo pelo do shell de login. Chame antes de criar
/// qualquer thread: `set_var` não é seguro com outras threads lendo o ambiente.
#[cfg(target_os = "linux")]
pub fn apply() {
    let appdir = std::env::var("APPDIR").ok().filter(|v| !v.is_empty());
    // O AppRun do AppImage aponta Python e Perl para dentro da imagem; o
    // `python3` do sistema, chamado por um agente, morre sem achar `encodings`.
    // O Argus não usa nenhum dos dois, então a limpeza vale para o processo.
    if let Some(a) = appdir.as_deref() {
        for var in ENV_DO_APPIMAGE {
            if std::env::var(var).is_ok_and(|v| points_into(&v, a)) {
                std::env::remove_var(var);
            }
        }
    }
    let atual = std::env::var("PATH").unwrap_or_default();
    let Some(login) = read_login_path() else {
        eprintln!("argus: PATH do shell de login indisponível; mantendo o herdado");
        return;
    };
    let novo = merge(&login, &atual, appdir.as_deref());
    if novo != atual {
        std::env::set_var("PATH", novo);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn apply() {}

/// Roda `$SHELL -l -i -c` e devolve o PATH entre os marcadores.
#[cfg(target_os = "linux")]
fn read_login_path() -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
    let script = format!("echo {INICIO}; printenv PATH; echo {FIM}");
    let mut child = Command::new(&shell)
        .args(["-l", "-i", "-c", &script])
        // O PATH do AppImage não pode vazar para o próprio shell.
        .env_remove("LD_LIBRARY_PATH")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let leitor = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    let limite = Instant::now() + PRAZO;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < limite => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    parse(&leitor.join().ok()?)
}

/// O PATH entre os marcadores, se houver um não vazio.
pub fn parse(saida: &str) -> Option<String> {
    let depois = saida.split(INICIO).nth(1)?;
    let path = depois.split(FIM).next()?.trim();
    (!path.is_empty()).then(|| path.to_string())
}

/// Junta os dois PATHs sem repetir pastas: as do shell de login primeiro, as
/// que só existiam no herdado depois, e as do AppImage (`appdir`) por último.
pub fn merge(login: &str, atual: &str, appdir: Option<&str>) -> String {
    let normal = |p: &str| p.trim_end_matches('/').to_string();
    let do_appimage = |p: &str| appdir.is_some_and(|a| !a.is_empty() && p.starts_with(a.trim_end_matches('/')));
    let mut vistos = std::collections::HashSet::new();
    let mut frente = Vec::new();
    let mut fundo = Vec::new();
    for p in login.split(':').chain(atual.split(':')) {
        if p.is_empty() || !vistos.insert(normal(p)) {
            continue;
        }
        if do_appimage(p) {
            fundo.push(p);
        } else {
            frente.push(p);
        }
    }
    frente.extend(fundo);
    frente.join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_first_then_inherited_then_appimage() {
        let atual = "/tmp/.mount_X/usr/bin/:/tmp/.mount_X/bin/:/home/u/.local/bin:/usr/bin";
        let login = "/home/u/.cargo/bin:/usr/bin:/bin";
        assert_eq!(
            merge(login, atual, Some("/tmp/.mount_X")),
            "/home/u/.cargo/bin:/usr/bin:/bin:/home/u/.local/bin:/tmp/.mount_X/usr/bin/:/tmp/.mount_X/bin/"
        );
    }

    #[test]
    fn without_appimage_nothing_goes_last() {
        assert_eq!(merge("/a:/b", "/b/:/c", None), "/a:/b:/c");
        assert_eq!(merge("/a", "/c", Some("")), "/a:/c");
    }

    #[test]
    fn appimage_vars_are_recognized() {
        assert!(points_into("/tmp/.mount_X/usr/share/pyshared/:", "/tmp/.mount_X"));
        assert!(points_into("/usr/lib:/tmp/.mount_X/usr", "/tmp/.mount_X/"));
        assert!(!points_into("/usr/lib/python3", "/tmp/.mount_X"));
        assert!(!points_into("/usr", ""));
    }

    #[test]
    fn parse_ignores_greetings_around_markers() {
        let saida = format!("Olá!\n{INICIO}\n/a:/b\n{FIM}\ntchau\n");
        assert_eq!(parse(&saida).as_deref(), Some("/a:/b"));
        assert_eq!(parse(&format!("{INICIO}\n\n{FIM}")), None);
        assert_eq!(parse("sem marcador"), None);
    }
}
