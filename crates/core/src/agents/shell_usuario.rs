//! Comando de shell digitado pelo usuário com "!" no começo da mensagem, como
//! no modo bash da CLI: roda direto na pasta da conversa, sem passar pela IA, e
//! a saída entra no chat como um bloco de comando.
use std::path::Path;
use std::time::Duration;

use super::provider::TOOL_OUTPUT_MAX;

/// Tempo máximo do comando; depois disso o processo é encerrado.
pub const TEMPO_MAX: Duration = Duration::from_secs(120);

/// Nome da ferramenta no chat: o mesmo que o claude usa em cada sistema.
pub fn ferramenta() -> &'static str {
    if cfg!(windows) {
        "PowerShell"
    } else {
        "Bash"
    }
}

/// Resultado: deu certo (código 0) e a saída junta (stdout e stderr), cortada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saida {
    pub ok: bool,
    pub output: String,
}

/// Guarda da árvore de processos do comando. Enquanto armada, soltá-la
/// (tempo esgotado, conferência cancelada, conversa excluída) encerra o shell
/// **e tudo o que ele abriu**: o `kill_on_drop` do tokio mata só o shell, e o
/// `cargo` ou o binário de teste ficavam órfãos (no Windows, prendendo o
/// worktree).
struct Arvore(Option<u32>);

impl Arvore {
    fn desarmar(&mut self) {
        self.0 = None;
    }

    /// Encerra o grupo agora. Diferente do `Drop`, quem chama pode esperar a
    /// saída do shell em seguida: no fim do teste o runtime é desmontado e não
    /// pode ficar preso ao reaper de um processo que continuou vivo.
    fn encerrar(&mut self) {
        if let Some(pid) = self.0.take() {
            matar_grupo(pid);
        }
    }
}

fn matar_grupo(pid: u32) {
    #[cfg(unix)]
    {
        // O shell nasceu líder de um grupo próprio (`process_group(0)`):
        // o sinal no grupo alcança os netos.
        let _ = std::process::Command::new("kill")
            .args(["-KILL", &format!("-{pid}")])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
    }
}

impl Drop for Arvore {
    fn drop(&mut self) {
        self.encerrar();
    }
}

/// Quanto da saída fica na memória enquanto o comando roda: só o fim
/// interessa (`cortar` mostra o fim), e um teste que imprime gigabytes não
/// pode levar o Argus junto.
const GUARDA_BYTES: usize = TOOL_OUTPUT_MAX * 4;

/// Lê um fluxo inteiro guardando só os últimos `GUARDA_BYTES`.
async fn cauda<R: tokio::io::AsyncRead + Unpin>(mut r: R) -> (Vec<u8>, bool) {
    use tokio::io::AsyncReadExt;
    let mut buf = Vec::new();
    let mut cortou = false;
    let mut bloco = [0u8; 8192];
    loop {
        match r.read(&mut bloco).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                buf.extend_from_slice(&bloco[..n]);
                if buf.len() > GUARDA_BYTES * 2 {
                    buf.drain(..buf.len() - GUARDA_BYTES);
                    cortou = true;
                }
            }
        }
    }
    if buf.len() > GUARDA_BYTES {
        buf.drain(..buf.len() - GUARDA_BYTES);
        cortou = true;
    }
    if cortou {
        // O corte pode cair no meio de um caractere: pula os bytes de continuação.
        let pula = buf.iter().take_while(|b| (**b & 0xC0) == 0x80).count();
        buf.drain(..pula);
    }
    (buf, cortou)
}

/// Roda `comando` em `cwd` pelo shell do sistema, com teto de tempo.
pub async fn rodar(cwd: &Path, comando: &str, tempo: Duration) -> Saida {
    let mut cmd = if cfg!(windows) {
        let mut c = tokio::process::Command::new("powershell.exe");
        // Saída em UTF-8: sem isso o PowerShell (e o `powershell -File` que o
        // comando abrir) escreve na página OEM e os acentos chegam como "n�o".
        // O console é um só para o shell e os filhos, então vale para todos.
        let script = format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; $OutputEncoding = [Text.Encoding]::UTF8; {comando}");
        c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script]);
        // A política de execução padrão do Windows (Restricted) recusa qualquer
        // `.ps1`. O escopo Process mora nesta variável e passa para os filhos:
        // o `powershell -File testes/rodar.ps1` da caracterização herda o Bypass,
        // sem mexer na política da máquina.
        c.env("PSExecutionPolicyPreference", "Bypass");
        c
    } else {
        let shell = std::env::var("SHELL").ok().filter(|s| s.ends_with("bash") || s.ends_with("zsh")).unwrap_or_else(|| "bash".into());
        let mut c = tokio::process::Command::new(shell);
        c.args(["-c", comando]);
        c
    };
    cmd.current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        // Sem janela de console piscando.
        cmd.creation_flags(0x0800_0000);
    }
    let mut filho = match cmd.spawn() {
        Ok(f) => f,
        Err(e) => return Saida { ok: false, output: format!("Não consegui iniciar o shell: {e}") },
    };
    let mut arvore = Arvore(filho.id());
    let (Some(out), Some(err)) = (filho.stdout.take(), filho.stderr.take()) else {
        return Saida { ok: false, output: "Não consegui ler a saída do shell.".into() };
    };
    let tudo = async {
        let ((o, co), (e, ce), st) = tokio::join!(cauda(out), cauda(err), filho.wait());
        (o, e, co || ce, st)
    };
    // A espera fica numa variável própria: o futuro de `tudo` segura `filho`
    // emprestado, e o empréstimo precisa terminar antes do encerramento no
    // ramo de tempo esgotado.
    let espera = tokio::time::timeout(tempo, tudo).await;
    let (stdout, stderr, cortou, status) = match espera {
        Err(_) => {
            // Tempo esgotado: encerra a árvore e espera o shell sair aqui, com
            // prazo, em vez de deixar isso para o Drop na desmontagem do runtime.
            arvore.encerrar();
            let _ = tokio::time::timeout(Duration::from_secs(5), filho.wait()).await;
            return Saida { ok: false, output: format!("Tempo esgotado ({} s): o comando foi encerrado.", tempo.as_secs()) };
        }
        Ok((_, _, _, Err(e))) => return Saida { ok: false, output: format!("Falha ao esperar o comando: {e}") },
        Ok((o, e, c, Ok(st))) => (o, e, c, st),
    };
    arvore.desarmar();
    let mut texto = String::from_utf8_lossy(&stdout).into_owned();
    let err = String::from_utf8_lossy(&stderr);
    if !err.trim().is_empty() {
        if !texto.is_empty() && !texto.ends_with('\n') {
            texto.push('\n');
        }
        texto.push_str(&err);
    }
    let mut texto = texto.trim_end().to_string();
    if cortou {
        texto = format!("… (saída longa: o começo foi descartado)\n{texto}");
    }
    if !status.success() {
        let codigo = status.code().map_or("encerrado por sinal".to_string(), |c| format!("código {c}"));
        texto = if texto.is_empty() { format!("(saiu com {codigo})") } else { format!("{texto}\n(saiu com {codigo})") };
    }
    Saida { ok: status.success(), output: cortar(&texto) }
}

/// Corta pelo fim (o fim da saída costuma ter o erro), respeitando caracteres.
fn cortar(texto: &str) -> String {
    let n = texto.chars().count();
    if n <= TOOL_OUTPUT_MAX {
        return texto.to_string();
    }
    let fim: String = texto.chars().skip(n - TOOL_OUTPUT_MAX).collect();
    format!("… ({} caracteres antes cortados)\n{fim}", n - TOOL_OUTPUT_MAX)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn junta_saida_e_erro_e_marca_falha() {
        let dir = std::env::temp_dir();
        let s = rodar(&dir, "echo ola; echo ruim 1>&2; exit 3", TEMPO_MAX).await;
        assert!(!s.ok);
        assert!(s.output.contains("ola"));
        assert!(s.output.contains("ruim"));
        assert!(s.output.ends_with("(saiu com código 3)"));
        let s = rodar(&dir, "echo ok", TEMPO_MAX).await;
        assert_eq!(s, Saida { ok: true, output: "ok".into() });
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn encerra_quando_o_tempo_acaba() {
        let s = rodar(&std::env::temp_dir(), "sleep 5", Duration::from_millis(200)).await;
        assert!(!s.ok);
        assert!(s.output.starts_with("Tempo esgotado"));
    }

    /// Tempo esgotado encerra também o que o shell abriu (o neto `sleep`).
    #[cfg(unix)]
    #[tokio::test]
    async fn tempo_esgotado_encerra_os_netos() {
        let dir = tempfile::tempdir().unwrap();
        let marca = dir.path().join("pid");
        let cmd = format!("sleep 30 & echo $! > {}; wait", marca.display());
        let s = rodar(dir.path(), &cmd, Duration::from_millis(400)).await;
        assert!(s.output.starts_with("Tempo esgotado"));
        let pid = std::fs::read_to_string(&marca).unwrap().trim().to_string();
        // Dá um instante para o sinal chegar.
        let mut vivo = true;
        for _ in 0..20 {
            vivo = std::process::Command::new("kill").args(["-0", &pid]).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
            if !vivo {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!vivo, "o sleep neto continuou rodando");
    }

    /// Saída enorme não fica inteira na memória e o fim aparece.
    #[cfg(unix)]
    #[tokio::test]
    async fn saida_enorme_guarda_so_o_fim() {
        let s = rodar(&std::env::temp_dir(), "yes linha | head -n 2000000; echo FIM", TEMPO_MAX).await;
        assert!(s.ok);
        assert!(s.output.ends_with("FIM"));
        assert!(s.output.chars().count() <= TOOL_OUTPUT_MAX + 80);
    }

    #[test]
    fn corta_pelo_fim() {
        let longo = "a".repeat(TOOL_OUTPUT_MAX + 10) + "FIM";
        let c = cortar(&longo);
        assert!(c.ends_with("FIM"));
        assert!(c.starts_with("… (13 caracteres antes cortados)"));
    }
}
