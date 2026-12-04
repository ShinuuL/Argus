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

/// Variáveis que só existem porque o Argus roda de dentro de um AppImage.
const SO_DO_APPIMAGE: [&str; 4] = ["APPDIR", "APPIMAGE", "ARGV0", "OWD"];

/// Ajustes de ambiente para os processos filhos (terminal, agentes, git,
/// servidores). O processo do Argus precisa do `LD_LIBRARY_PATH` e das
/// variáveis do GTK apontando para dentro da imagem, porque o WebKit carrega
/// as bibliotecas embutidas. Um filho que herda isso carrega as mesmas
/// bibliotecas no lugar das do sistema: o `pacman` morre com "undefined
/// symbol" (libnghttp2 antiga) e o `git` reclama da libpcre2.
///
/// Cada variável que aponta para dentro de `appdir` perde essas pastas. Se não
/// sobrar nada, ela sai do ambiente. Sem AppImage, a lista vem vazia.
pub fn child_overrides<I>(vars: I, appdir: &str) -> Vec<(String, Option<String>)>
where
    I: IntoIterator<Item = (String, String)>,
{
    let a = appdir.trim_end_matches('/');
    if a.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (k, v) in vars {
        if SO_DO_APPIMAGE.contains(&k.as_str()) {
            out.push((k, None));
        } else if points_into(&v, a) {
            let resto: Vec<&str> = v.split(':').filter(|p| !p.is_empty() && !p.starts_with(a)).collect();
            out.push((k, if resto.is_empty() { None } else { Some(resto.join(":")) }));
        }
    }
    out.sort();
    out
}

/// Os ajustes do processo atual, calculados uma vez. Chamado depois de
/// [`apply`], então o PATH já é o do shell de login.
fn overrides() -> &'static [(String, Option<String>)] {
    static CACHE: std::sync::OnceLock<Vec<(String, Option<String>)>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| match std::env::var("APPDIR") {
        Ok(appdir) if !appdir.is_empty() => child_overrides(std::env::vars(), &appdir),
        _ => Vec::new(),
    })
}

/// Algo que recebe variáveis de ambiente: `Command` do std e do tokio e o
/// `CommandBuilder` do portable-pty.
pub trait EnvDoFilho {
    fn definir(&mut self, chave: &str, valor: &str);
    fn remover(&mut self, chave: &str);
}

impl EnvDoFilho for std::process::Command {
    fn definir(&mut self, chave: &str, valor: &str) {
        self.env(chave, valor);
    }
    fn remover(&mut self, chave: &str) {
        self.env_remove(chave);
    }
}

impl EnvDoFilho for tokio::process::Command {
    fn definir(&mut self, chave: &str, valor: &str) {
        self.env(chave, valor);
    }
    fn remover(&mut self, chave: &str) {
        self.env_remove(chave);
    }
}

impl EnvDoFilho for portable_pty::CommandBuilder {
    fn definir(&mut self, chave: &str, valor: &str) {
        self.env(chave, valor);
    }
    fn remover(&mut self, chave: &str) {
        self.env_remove(chave);
    }
}

/// Tira do ambiente do filho o que aponta para dentro do AppImage. Fora do
/// AppImage (e fora do Linux) não faz nada.
pub fn clean_child_env<C: EnvDoFilho>(cmd: &mut C) {
    for (k, v) in overrides() {
        match v {
            Some(v) => cmd.definir(k, v),
            None => cmd.remover(k),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_env_drops_appimage_dirs_and_keeps_the_rest() {
        let vars = [
            ("LD_LIBRARY_PATH", "/tmp/.mount_X/usr/lib/:/tmp/.mount_X/usr/lib32/:"),
            ("XDG_DATA_DIRS", "/tmp/.mount_X/usr/share/:/usr/share:/var/lib/flatpak/exports/share"),
            ("PATH", "/home/u/.cargo/bin:/usr/bin:/tmp/.mount_X/usr/bin/"),
            ("GTK_DATA_PREFIX", "/tmp/.mount_X"),
            ("APPDIR", "/tmp/.mount_X"),
            ("APPIMAGE", "/home/u/Argus.AppImage"),
            ("HOME", "/home/u"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let got = child_overrides(vars, "/tmp/.mount_X/");
        let esperado: Vec<(String, Option<String>)> = [
            ("APPDIR", None),
            ("APPIMAGE", None),
            ("GTK_DATA_PREFIX", None),
            ("LD_LIBRARY_PATH", None),
            ("PATH", Some("/home/u/.cargo/bin:/usr/bin")),
            ("XDG_DATA_DIRS", Some("/usr/share:/var/lib/flatpak/exports/share")),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
        .collect();
        assert_eq!(got, esperado);
    }

    #[test]
    fn child_env_without_appimage_changes_nothing() {
        let vars = vec![("LD_LIBRARY_PATH".to_string(), "/opt/x/lib".to_string())];
        assert!(child_overrides(vars.clone(), "").is_empty());
        assert!(child_overrides(vars, "/tmp/.mount_X").is_empty());
    }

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
