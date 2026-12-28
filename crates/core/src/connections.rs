//! Conexões com serviços externos (GitHub, Google Cloud, Firebase, Vercel).
//!
//! Só pergunta às próprias CLIs se estão instaladas e logadas. Nunca lê
//! arquivos de config/credenciais, nunca devolve tokens: toda linha que
//! menciona "token" é descartada antes de qualquer parsing.
use crate::agents::provider::{which_bin, CommandSpec};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Connection {
    /// "gh", "gcloud", "firebase", "vercel".
    pub id: String,
    pub label: String,
    pub installed: bool,
    pub logged_in: bool,
    /// Conta/usuário logado, quando a CLI informa.
    pub account: Option<String>,
    /// Mensagem curta de erro (timeout, falha ao executar).
    pub error: Option<String>,
    /// Comando de login para rodar no terminal embutido.
    pub login: CommandSpec,
}

pub const SERVICES: [(&str, &str); 4] = [
    ("gh", "GitHub"),
    ("gcloud", "Google Cloud"),
    ("firebase", "Firebase"),
    ("vercel", "Vercel"),
];

/// Remove toda linha que mencione token (qualquer caixa).
pub fn strip_token_lines(text: &str) -> String {
    text.lines()
        .filter(|l| !l.to_ascii_lowercase().contains("token"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn spec(program: &str, args: &[&str], cwd: Option<&Path>) -> CommandSpec {
    CommandSpec {
        program: program.to_string(),
        args: args.iter().map(|s| s.to_string()).collect(),
        cwd: cwd.map(Path::to_path_buf),
        env: Vec::new(),
        stdin: None,
    }
}

/// Comando de login (rodado pelo usuário no terminal, nunca por aqui).
pub fn login_command(id: &str) -> Option<CommandSpec> {
    Some(match id {
        "gh" => spec("gh", &["auth", "login"], None),
        "gcloud" => spec("gcloud", &["auth", "login"], None),
        "firebase" => spec("firebase", &["login"], None),
        "vercel" => spec("vercel", &["login"], None),
        _ => return None,
    })
}

/// Saída de um comando, já sem linhas de token.
pub(crate) struct Out {
    pub(crate) ok: bool,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

fn read_all<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_string(&mut s);
        }
        s
    })
}

fn run(exe: &Path, args: &[&str], cwd: Option<&Path>) -> Result<Out, String> {
    run_with_timeout(exe, args, cwd, TIMEOUT)
}

/// Como `run`, com prazo próprio (o envio de uma branch passa do prazo das consultas).
pub(crate) fn run_with_timeout(exe: &Path, args: &[&str], cwd: Option<&Path>, timeout: Duration) -> Result<Out, String> {
    let mut out = run_raw_stdout(exe, args, cwd, timeout)?;
    out.stdout = strip_token_lines(&out.stdout);
    Ok(out)
}

/// Como `run_with_timeout`, sem filtrar o stdout: serve para JSON com texto de
/// terceiros, que vem em uma linha só e some inteiro se citar "token".
/// O stderr continua filtrado.
pub(crate) fn run_raw_stdout(exe: &Path, args: &[&str], cwd: Option<&Path>, timeout: Duration) -> Result<Out, String> {
    let mut cmd = Command::new(exe);
    crate::login_path::clean_child_env(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    if let Some(c) = cwd {
        cmd.current_dir(c);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("falha ao executar: {e}"))?;
    let t_out = read_all(child.stdout.take());
    let t_err = read_all(child.stderr.take());
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("tempo esgotado".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    Ok(Out {
        ok: status.success(),
        stdout: t_out.join().unwrap_or_default(),
        stderr: strip_token_lines(&t_err.join().unwrap_or_default()),
    })
}

/// `gh auth status` (stdout ou stderr, conforme a versão).
pub fn parse_gh_status(text: &str) -> Option<String> {
    for line in strip_token_lines(text).lines() {
        let Some(i) = line.find("Logged in to ") else { continue };
        let rest = &line[i..];
        // Novo: "Logged in to github.com account fulano (keyring)"; antigo: "... as fulano (...)".
        for key in [" account ", " as "] {
            if let Some(j) = rest.find(key) {
                let name = rest[j + key.len()..].split_whitespace().next()?;
                return Some(name.to_string());
            }
        }
    }
    None
}

/// `gcloud auth list --filter=status:ACTIVE --format=value(account)`.
pub fn parse_gcloud(text: &str) -> Option<String> {
    strip_token_lines(text)
        .lines()
        .map(str::trim)
        .find(|l| l.contains('@') && !l.contains(' '))
        .map(str::to_string)
}

/// `firebase login:list`.
pub fn parse_firebase(text: &str) -> Option<String> {
    for line in strip_token_lines(text).lines() {
        if let Some(i) = line.find("Logged in as ") {
            let name = line[i + 13..].split_whitespace().next()?;
            return Some(name.to_string());
        }
    }
    None
}

/// `vercel whoami`: o nome sai sozinho no stdout (avisos vão para o stderr).
pub fn parse_vercel(stdout: &str) -> Option<String> {
    strip_token_lines(stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains(' ') && !l.starts_with('>'))
        .last()
        .map(str::to_string)
}

fn check_one(id: &str, label: &str) -> Connection {
    let mut c = Connection {
        id: id.into(),
        label: label.into(),
        installed: false,
        logged_in: false,
        account: None,
        error: None,
        login: login_command(id).unwrap_or_else(|| spec(id, &[], None)),
    };
    let Some(exe) = which_bin(id) else { return c };
    c.installed = true;
    let res = match id {
        "gh" => run(&exe, &["auth", "status"], None).map(|o| parse_gh_status(&format!("{}\n{}", o.stdout, o.stderr))),
        "gcloud" => run(&exe, &["auth", "list", "--filter=status:ACTIVE", "--format=value(account)"], None)
            .map(|o| parse_gcloud(&o.stdout)),
        "firebase" => run(&exe, &["login:list", "--non-interactive"], None)
            .map(|o| parse_firebase(&format!("{}\n{}", o.stdout, o.stderr))),
        "vercel" => run(&exe, &["whoami", "--no-color"], None).map(|o| if o.ok { parse_vercel(&o.stdout) } else { None }),
        _ => Ok(None),
    };
    match res {
        Ok(acc) => {
            c.logged_in = acc.is_some();
            c.account = acc;
        }
        Err(e) => c.error = Some(e),
    }
    c
}

/// Estado de todas as conexões (em paralelo; cada uma com timeout curto).
pub fn check_all() -> Vec<Connection> {
    let handles: Vec<_> = SERVICES
        .iter()
        .map(|&(id, label)| std::thread::spawn(move || check_one(id, label)))
        .collect();
    handles.into_iter().filter_map(|h| h.join().ok()).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoInfo {
    pub name_with_owner: String,
    pub url: String,
    pub default_branch: Option<String>,
    pub pull_requests: Vec<PullRequest>,
    /// A conta do `gh` administra o repositório: é "meu", não um clone de terceiro.
    pub admin: bool,
}

/// `viewerPermission` do mesmo JSON de `parse_repo_view`.
pub fn parse_repo_admin(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json).is_ok_and(|v| v["viewerPermission"] == "ADMIN")
}

/// Interpreta `gh repo view --json nameWithOwner,url,defaultBranchRef,pullRequests`.
///
/// O último campo devolve só `{"totalCount": N}` — não a lista. Mesmo assim ele
/// paga o que custa: com `N == 0` dá para **não** chamar o `gh pr list`, e zero
/// PR aberto é o caso comum.
pub fn parse_repo_view(json: &str) -> Option<(String, String, Option<String>, u64)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let name = v.get("nameWithOwner")?.as_str()?.to_string();
    let url = v.get("url")?.as_str()?.to_string();
    let branch = v
        .get("defaultBranchRef")
        .and_then(|b| b.get("name"))
        .and_then(|n| n.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let prs = v
        .get("pullRequests")
        .and_then(|p| p.get("totalCount"))
        .and_then(serde_json::Value::as_u64)
        // Campo ausente (versão antiga do gh): não dá para afirmar que é zero,
        // então vale perguntar. Errar para o lado de uma chamada a mais.
        .unwrap_or(u64::MAX);
    Some((name, url, branch, prs))
}

/// O remoto `origin` é do GitHub? Lido do git local, sem rede e sem `gh`.
///
/// É a economia que mais rende na varredura da pasta raiz: numa pasta com
/// catorze projetos, os que não são do GitHub (ou nem têm remoto) deixam de
/// custar uma chamada de rede de ~700 ms cada e passam a custar os ~10 ms de
/// um `git remote get-url`.
pub fn is_github_remote(project: &Path) -> bool {
    let Some(git) = which_bin("git") else {
        // Sem git para perguntar, siga o caminho antigo e deixe o `gh` decidir.
        return true;
    };
    match run(&git, &["remote", "get-url", "origin"], Some(project)) {
        Ok(o) if o.ok => {
            let url = o.stdout.to_ascii_lowercase();
            url.contains("github.com") || url.contains("github:")
        }
        // Projeto sem `origin` não tem repositório remoto para mostrar.
        Ok(_) => false,
        Err(_) => true,
    }
}

/// Cartão do repositório GitHub do projeto (None se não for repo do GitHub).
pub fn repo_info(project: &Path) -> Result<Option<RepoInfo>, String> {
    // Pergunta barata primeiro: sem remoto do GitHub, nenhuma chamada de rede.
    if !is_github_remote(project) {
        return Ok(None);
    }
    let exe: PathBuf = which_bin("gh").ok_or("A CLI gh não está instalada.")?;
    let view = run(&exe, &["repo", "view", "--json", "nameWithOwner,url,defaultBranchRef,pullRequests,viewerPermission"], Some(project))?;
    if !view.ok {
        return Ok(None);
    }
    let Some((name_with_owner, url, default_branch, abertos)) = parse_repo_view(&view.stdout) else {
        return Ok(None);
    };
    // Zero PR aberto já veio no `repo view`: a segunda chamada não tem o que buscar.
    let pull_requests = if abertos == 0 {
        Vec::new()
    } else {
        run(&exe, &["pr", "list", "--state", "open", "--json", "number,title", "--limit", "5"], Some(project))
            .ok()
            .filter(|o| o.ok)
            .and_then(|o| serde_json::from_str::<Vec<PullRequest>>(&o.stdout).ok())
            .unwrap_or_default()
    };
    Ok(Some(RepoInfo { name_with_owner, url, default_branch, pull_requests, admin: parse_repo_admin(&view.stdout) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_repositorio_administrado_conta_como_meu() {
        assert!(parse_repo_admin(r#"{"viewerPermission":"ADMIN"}"#));
        assert!(!parse_repo_admin(r#"{"viewerPermission":"READ"}"#));
        assert!(!parse_repo_admin("{}"));
    }

    #[test]
    fn gh_new_format_and_token_dropped() {
        let out = "github.com\n  ✓ Logged in to github.com account fulano (keyring)\n  - Active account: true\n  - Token: gho_************\n  - Token scopes: 'repo'";
        assert_eq!(parse_gh_status(out).as_deref(), Some("fulano"));
        assert!(!strip_token_lines(out).contains("gho_"));
    }

    #[test]
    fn gh_old_format_and_logged_out() {
        assert_eq!(parse_gh_status("  ✓ Logged in to github.com as beltrano (keyring)").as_deref(), Some("beltrano"));
        // Linha que cita token é descartada inteira, por segurança.
        assert_eq!(parse_gh_status("  ✓ Logged in to github.com as beltrano (oauth_token)"), None);
        assert_eq!(parse_gh_status("You are not logged into any GitHub hosts. To log in, run: gh auth login"), None);
    }

    #[test]
    fn gcloud() {
        assert_eq!(parse_gcloud("dev@empresa.com\n").as_deref(), Some("dev@empresa.com"));
        assert_eq!(parse_gcloud(""), None);
        assert_eq!(parse_gcloud("WARNING: No credentialed accounts."), None);
    }

    #[test]
    fn firebase() {
        assert_eq!(parse_firebase("Logged in as dev@empresa.com").as_deref(), Some("dev@empresa.com"));
        assert_eq!(parse_firebase("No authorized accounts, run \"firebase login\""), None);
    }

    #[test]
    fn vercel() {
        assert_eq!(parse_vercel("fulano\n").as_deref(), Some("fulano"));
        assert_eq!(parse_vercel(""), None);
    }

    #[test]
    fn repo_view() {
        let j = r#"{"defaultBranchRef":{"name":"main"},"nameWithOwner":"org/app","url":"https://github.com/org/app","pullRequests":{"totalCount":2}}"#;
        assert_eq!(
            parse_repo_view(j),
            Some(("org/app".into(), "https://github.com/org/app".into(), Some("main".into()), 2))
        );
        let prs: Vec<PullRequest> = serde_json::from_str(r#"[{"number":3,"title":"Fix"}]"#).unwrap();
        assert_eq!(prs[0].number, 3);
    }

    #[test]
    fn repo_view_sem_contagem_manda_perguntar() {
        // `gh` antigo não devolve `pullRequests`: na dúvida, vale a chamada a
        // mais. Zero aqui faria o Argus afirmar "nenhum PR" sem ter olhado.
        let j = r#"{"defaultBranchRef":{"name":"main"},"nameWithOwner":"org/app","url":"https://github.com/org/app"}"#;
        assert_eq!(parse_repo_view(j).unwrap().3, u64::MAX);
    }

    #[test]
    fn repo_view_zero_pr() {
        let j = r#"{"nameWithOwner":"org/app","url":"u","pullRequests":{"totalCount":0}}"#;
        assert_eq!(parse_repo_view(j).unwrap().3, 0);
    }
}
