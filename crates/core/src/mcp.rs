//! Servidores MCP da CLI do Claude: listar (`claude mcp list`), adicionar e
//! remover. O login (OAuth) é interativo e roda num terminal do Argus.
//!
//! Formato de `claude mcp list` (2.1.220), uma linha por servidor depois de
//! "Checking MCP server health…":
//!   `nome: alvo - ✔ Connected` / `- ! Needs authentication` / `- ✘ Failed to connect`

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::agents::provider::{run_capture, strip_ansi, which_bin};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpStatus {
    Connected,
    NeedsAuth,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServer {
    pub name: String,
    /// Comando (stdio) ou URL (http/sse).
    pub target: String,
    pub status: McpStatus,
    /// Texto do estado como a CLI escreveu.
    pub status_text: String,
    /// Vem do claude.ai (conector da conta): não se remove pela CLI.
    pub remote: bool,
    /// "global", "project" ou vazio quando a CLI não diz de onde veio.
    #[serde(default)]
    pub scope: String,
}

pub fn parse_list(out: &str) -> Vec<McpServer> {
    let out = strip_ansi(out);
    out.lines()
        .filter_map(|l| {
            let l = l.trim();
            let (head, status_text) = l.rsplit_once(" - ")?;
            let (name, target) = head.split_once(": ")?;
            let st = status_text.trim();
            let low = st.to_lowercase();
            let status = if low.contains("connected") && !low.contains("not") {
                McpStatus::Connected
            } else if low.contains("auth") {
                McpStatus::NeedsAuth
            } else if low.contains("fail") || low.contains("error") || st.starts_with('✘') {
                McpStatus::Failed
            } else {
                McpStatus::Unknown
            };
            let name = name.trim().to_string();
            Some(McpServer {
                remote: name.starts_with("claude.ai "),
                name,
                target: target.trim().to_string(),
                status,
                status_text: st.trim_start_matches(['✔', '✘', '!', ' ']).to_string(),
                scope: String::new(),
            })
        })
        .collect()
}

fn claude() -> Result<std::path::PathBuf, String> {
    which_bin("claude").ok_or_else(|| "A CLI claude não foi achada no PATH.".to_string())
}

fn run(args: &[&str]) -> Result<String, String> {
    let (ok, out) = run_capture(&claude()?, args).ok_or("Não consegui rodar a CLI claude.")?;
    let out = strip_ansi(&out).trim().to_string();
    if ok { Ok(out) } else { Err(if out.is_empty() { "A CLI devolveu erro.".into() } else { out }) }
}

/// Roda uma CLI em `dir` (o projeto, para o escopo de projeto) e devolve a saída.
fn run_em(dir: Option<&Path>, program: &Path, args: &[&str]) -> Result<String, String> {
    run_em_env(dir, program, args, &[])
}

/// Como `run_em`, com variáveis de ambiente extras no processo filho.
fn run_em_env(dir: Option<&Path>, program: &Path, args: &[&str], envs: &[(&str, &str)]) -> Result<String, String> {
    let mut cmd = std::process::Command::new(program);
    crate::login_path::clean_child_env(&mut cmd);
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    cmd.envs(envs.iter().copied()).args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("não consegui rodar {}: {e}", program.display()))?;
    let texto = strip_ansi(&format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    ))
    .trim()
    .to_string();
    if out.status.success() {
        Ok(texto)
    } else {
        Err(if texto.is_empty() { "A CLI devolveu erro.".into() } else { texto })
    }
}

/// Lista (confere a saúde de cada servidor: pode levar alguns segundos).
pub fn list() -> Result<Vec<McpServer>, String> {
    Ok(parse_list(&run(&["mcp", "list"])?))
}

/// Nome aceito: letras, números, `-`, `_` e `.`.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn valid_scope(s: &str) -> bool {
    matches!(s, "local" | "user" | "project")
}

/// Adiciona na CLI do Claude. `transport`: "stdio", "http" ou "sse". Em stdio,
/// `target` é o comando e `args` os argumentos; em http/sse, `target` é a URL.
/// `scope` "global" vira `user`; "project" grava no projeto (cwd).
#[allow(clippy::too_many_arguments)]
fn add_claude(
    dir: Option<&std::path::Path>,
    name: &str,
    transport: &str,
    target: &str,
    args: &[String],
    scope: &str,
    env: &[String],
    headers: &[String],
) -> Result<String, String> {
    if !valid_name(name) {
        return Err("Nome inválido: use letras, números, - _ ou .".into());
    }
    let escopo = match scope {
        "global" | "user" => "user",
        "project" => "project",
        "local" => "local",
        s => return Err(format!("escopo desconhecido: {s}")),
    };
    let target = target.trim();
    if target.is_empty() {
        return Err("Informe o comando ou a URL.".into());
    }
    let mut a: Vec<String> = vec!["mcp".into(), "add".into(), "--scope".into(), escopo.into()];
    match transport {
        "http" | "sse" => {
            if !(target.starts_with("http://") || target.starts_with("https://")) {
                return Err("A URL precisa começar com http:// ou https://".into());
            }
            a.extend(["--transport".into(), transport.into()]);
        }
        "stdio" => {}
        t => return Err(format!("transporte desconhecido: {t}")),
    }
    for e in env {
        if !e.contains('=') {
            return Err(format!("variável sem '=': {e}"));
        }
        a.extend(["-e".into(), e.clone()]);
    }
    for h in headers {
        if !h.contains(':') {
            return Err(format!("cabeçalho sem ':': {h}"));
        }
        a.extend(["-H".into(), h.clone()]);
    }
    a.push(name.into());
    if transport == "stdio" {
        a.push("--".into());
    }
    a.push(target.into());
    a.extend(args.iter().cloned());
    let refs: Vec<&str> = a.iter().map(String::as_str).collect();
    run_em(dir, &claude()?, &refs)
}

fn remove_claude(dir: Option<&std::path::Path>, name: &str, scope: &str) -> Result<String, String> {
    if !valid_name(name) {
        return Err("Nome inválido.".into());
    }
    let escopo = match scope {
        "global" | "user" => Some("user"),
        "project" => Some("project"),
        "local" => Some("local"),
        _ => None,
    };
    let mut a = vec!["mcp", "remove", name];
    if let Some(e) = escopo {
        a.extend(["-s", e]);
    }
    run_em(dir, &claude()?, &a)
}

// -------------------------------------------------- todos os provedores

/// Provedores com servidor MCP configurável, na ordem da tela. O id é o nome
/// do binário da CLI e o mesmo que a interface manda de volta.
pub const PROVEDORES: [(&str, &str); 4] = [
    ("claude", "Claude Code"),
    ("opencode", "OpenCode"),
    ("codex", "Codex"),
    ("gemini", "Gemini"),
];

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

/// Servidores de um provedor, com o estado da CLI.
#[derive(Debug, Clone, Serialize)]
pub struct McpDoProvedor {
    pub provider: String,
    pub label: String,
    /// A CLI foi achada no PATH: adicionar e remover funcionam.
    pub disponivel: bool,
    pub erro: Option<String>,
    pub servidores: Vec<McpServer>,
}

/// Pedido de servidor novo, do formulário da tela.
#[derive(Debug, Clone)]
pub struct NovoMcp {
    pub provider: String,
    /// Pasta do projeto para o escopo "project".
    pub project: Option<PathBuf>,
    /// "global" ou "project".
    pub scope: String,
    pub name: String,
    /// "stdio", "http" ou "sse".
    pub transport: String,
    /// Comando (stdio) ou URL (http/sse).
    pub target: String,
    pub args: Vec<String>,
    /// KEY=VALUE (stdio).
    pub env: Vec<String>,
    /// Nome: valor (http/sse).
    pub headers: Vec<String>,
}

fn servidor(nome: &str, alvo: &str, texto: &str, escopo: &str) -> McpServer {
    McpServer {
        name: nome.to_string(),
        target: alvo.to_string(),
        status: McpStatus::Unknown,
        status_text: texto.to_string(),
        remote: false,
        scope: escopo.to_string(),
    }
}

fn alvo_json(cfg: &serde_json::Value) -> String {
    if let Some(u) = cfg.get("url").and_then(|x| x.as_str()).or_else(|| cfg.get("httpUrl").and_then(|x| x.as_str())) {
        return u.to_string();
    }
    let mut v: Vec<&str> = match cfg.get("command") {
        Some(serde_json::Value::String(s)) => vec![s.as_str()],
        Some(serde_json::Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).collect(),
        _ => Vec::new(),
    };
    if let Some(args) = cfg.get("args").and_then(|x| x.as_array()) {
        v.extend(args.iter().filter_map(|x| x.as_str()));
    }
    v.join(" ")
}

/// Servidores do `opencode.json` (global ou do projeto). O formato mudou de
/// lugar já: `mcp.servers` (v2) e `mcp.<nome>` (docs antigos).
fn opencode_do_arquivo(arquivo: &Path, escopo: &str) -> Vec<McpServer> {
    let Ok(txt) = std::fs::read_to_string(arquivo) else { return Vec::new() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else { return Vec::new() };
    let Some(m) = v.get("mcp") else { return Vec::new() };
    let Some(mapa) = m.get("servers").and_then(|s| s.as_object()).or_else(|| m.as_object()) else {
        return Vec::new();
    };
    mapa.iter()
        .filter(|(_, c)| c.is_object())
        .map(|(nome, c)| {
            let tipo = c.get("type").and_then(|x| x.as_str()).unwrap_or("");
            let desligado = c.get("enabled").and_then(|x| x.as_bool()) == Some(false);
            let texto = if desligado { "desativado".to_string() } else { tipo.to_string() };
            servidor(nome, &alvo_json(c), &texto, escopo)
        })
        .collect()
}

/// Servidores do `settings.json` do Gemini (`mcpServers`).
fn gemini_do_arquivo(arquivo: &Path, escopo: &str) -> Vec<McpServer> {
    let Ok(txt) = std::fs::read_to_string(arquivo) else { return Vec::new() };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else { return Vec::new() };
    let Some(mapa) = v.get("mcpServers").and_then(|s| s.as_object()) else { return Vec::new() };
    mapa.iter()
        .filter(|(_, c)| c.is_object())
        .map(|(nome, c)| {
            let tipo = if c.get("url").is_some() || c.get("httpUrl").is_some() { "http" } else { "stdio" };
            let texto = if c.get("trust").and_then(|x| x.as_bool()) == Some(true) { format!("{tipo} · confiável") } else { tipo.to_string() };
            servidor(nome, &alvo_json(c), &texto, escopo)
        })
        .collect()
}

/// Servidores do `config.toml` do Codex, lido por linhas: só os nomes das
/// seções `[mcp_servers.<nome>]` e o `command`/`url` de cada uma.
fn codex_do_arquivo(arquivo: &Path) -> Vec<McpServer> {
    let Ok(txt) = std::fs::read_to_string(arquivo) else { return Vec::new() };
    let mut lista: Vec<(String, String)> = Vec::new();
    let mut atual: Option<usize> = None;
    for linha in txt.lines() {
        let l = linha.trim();
        if l.starts_with('[') && l.ends_with(']') {
            let secao = &l[1..l.len() - 1];
            atual = secao.strip_prefix("mcp_servers.").and_then(|resto| {
                let nome = resto.split('.').next().unwrap_or(resto).trim().trim_matches('"');
                if nome.is_empty() {
                    return None;
                }
                if let Some(i) = lista.iter().position(|(n, _)| n == nome) {
                    Some(i)
                } else {
                    lista.push((nome.to_string(), String::new()));
                    Some(lista.len() - 1)
                }
            });
            continue;
        }
        if let Some(i) = atual {
            if let Some((k, v)) = l.split_once('=') {
                let k = k.trim();
                let v = v.trim().trim_matches('"');
                if (k == "command" || k == "url") && lista[i].1.is_empty() {
                    lista[i].1 = v.to_string();
                }
            }
        }
    }
    lista.into_iter().map(|(n, t)| servidor(&n, &t, "config do Codex", "global")).collect()
}

/// Estado de cada servidor do OpenCode, quando a CLI responde (`✓ nome …`).
fn status_opencode(dir: Option<&Path>) -> HashMap<String, (McpStatus, String)> {
    let mut mapa = HashMap::new();
    let Some(bin) = which_bin("opencode") else { return mapa };
    let mut cmd = std::process::Command::new(bin);
    crate::login_path::clean_child_env(&mut cmd);
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    let Ok(out) = cmd.args(["mcp", "list"]).stdin(std::process::Stdio::null()).output() else { return mapa };
    let texto = strip_ansi(&format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)));
    for linha in texto.lines() {
        let l = linha.trim();
        if l.contains("level=") || l.is_empty() {
            continue;
        }
        let Some(marca) = l.chars().next().filter(|c| matches!(c, '✓' | '✗' | '!')) else { continue };
        let resto = l[marca.len_utf8()..].trim();
        let (nome, texto) = resto.split_once(char::is_whitespace).unwrap_or((resto, ""));
        let status = match marca {
            '✓' => McpStatus::Connected,
            '✗' => McpStatus::Failed,
            '!' => McpStatus::NeedsAuth,
            _ => McpStatus::Unknown,
        };
        mapa.insert(nome.trim().to_string(), (status, texto.trim().to_string()));
    }
    mapa
}

/// Todos os servidores de todos os provedores registrados. `project` é a
/// pasta aberta na IDE (para os escopos de projeto e para o cwd das CLIs).
pub fn list_all(project: Option<&Path>) -> Vec<McpDoProvedor> {
    let mut out = Vec::new();
    for (id, label) in PROVEDORES {
        let disponivel = which_bin(id).is_some();
        let mut erro = if disponivel { None } else { Some(format!("A CLI {id} não foi achada no PATH.")) };
        let servidores: Vec<McpServer> = match id {
            "claude" => match which_bin(id) {
                Some(bin) => match run_em(project, &bin, &["mcp", "list"]) {
                    Ok(txt) => parse_list(&txt),
                    Err(e) => {
                        erro = Some(e);
                        Vec::new()
                    }
                },
                None => Vec::new(),
            },
            "opencode" => {
                let mut v = Vec::new();
                if let Some(h) = home() {
                    v.extend(opencode_do_arquivo(&h.join(".config/opencode/opencode.json"), "global"));
                }
                if let Some(p) = project {
                    v.extend(opencode_do_arquivo(&p.join("opencode.json"), "project"));
                }
                let estado = status_opencode(project);
                for s in &mut v {
                    if let Some((st, txt)) = estado.get(&s.name) {
                        s.status = st.clone();
                        s.status_text = txt.clone();
                    }
                }
                v
            }
            "gemini" => {
                let mut v = Vec::new();
                if let Some(h) = home() {
                    v.extend(gemini_do_arquivo(&h.join(".gemini/settings.json"), "global"));
                }
                if let Some(p) = project {
                    v.extend(gemini_do_arquivo(&p.join(".gemini/settings.json"), "project"));
                }
                v
            }
            _ => match home() {
                Some(h) => codex_do_arquivo(&h.join(".codex/config.toml")),
                None => Vec::new(),
            },
        };
        out.push(McpDoProvedor {
            provider: id.to_string(),
            label: label.to_string(),
            disponivel,
            erro,
            servidores,
        });
    }
    out
}

fn checar_pedido(n: &NovoMcp) -> Result<(), String> {
    if !PROVEDORES.iter().any(|(id, _)| *id == n.provider) {
        return Err(format!("provedor desconhecido: {}", n.provider));
    }
    if !valid_name(&n.name) {
        return Err("Nome inválido: use letras, números, - _ ou .".into());
    }
    if !matches!(n.scope.as_str(), "global" | "project") {
        return Err(format!("escopo desconhecido: {}", n.scope));
    }
    if n.scope == "project" && n.project.is_none() {
        return Err("Escolha um projeto para o escopo de projeto.".into());
    }
    if n.target.trim().is_empty() {
        return Err("Informe o comando ou a URL.".into());
    }
    if !matches!(n.transport.as_str(), "stdio" | "http" | "sse") {
        return Err(format!("transporte desconhecido: {}", n.transport));
    }
    for e in &n.env {
        if !e.contains('=') {
            return Err(format!("variável sem '=': {e}"));
        }
    }
    for h in &n.headers {
        if !h.contains(':') {
            return Err(format!("cabeçalho sem ':': {h}"));
        }
    }
    Ok(())
}

/// Adiciona num provedor, no escopo pedido.
pub fn adicionar(n: &NovoMcp) -> Result<String, String> {
    checar_pedido(n)?;
    let dir = if n.scope == "project" { n.project.as_deref() } else { None };
    let bin = which_bin(&n.provider).ok_or_else(|| format!("A CLI {} não foi achada no PATH.", n.provider))?;
    let alvo = n.target.trim();
    match n.provider.as_str() {
        "claude" => add_claude(dir, &n.name, &n.transport, alvo, &n.args, &n.scope, &n.env, &n.headers),
        "gemini" => {
            let mut a: Vec<String> = vec![
                "mcp".into(),
                "add".into(),
                "-s".into(),
                if n.scope == "project" { "project".into() } else { "user".into() },
                "-t".into(),
                n.transport.clone(),
            ];
            for e in &n.env {
                a.extend(["-e".into(), e.clone()]);
            }
            for h in &n.headers {
                a.extend(["-H".into(), h.clone()]);
            }
            a.push(n.name.clone());
            a.push(alvo.into());
            a.extend(n.args.iter().cloned());
            let refs: Vec<&str> = a.iter().map(String::as_str).collect();
            // No projeto, a CLI do Gemini só grava numa pasta que considera
            // confiável. O usuário escolheu aquele projeto na tela; a variável
            // vale só para esta ação.
            let envs: &[(&str, &str)] = if n.scope == "project" { &[("GEMINI_CLI_TRUST_WORKSPACE", "true")] } else { &[] };
            run_em_env(dir, &bin, &refs, envs)
        }
        "opencode" => {
            let mut a: Vec<String> = vec!["mcp".into(), "add".into(), n.name.clone()];
            if n.scope == "global" {
                a.push("--global".into());
            }
            if matches!(n.transport.as_str(), "http" | "sse") {
                if !(alvo.starts_with("http://") || alvo.starts_with("https://")) {
                    return Err("A URL precisa começar com http:// ou https://".into());
                }
                a.extend(["--url".into(), alvo.into()]);
                for h in &n.headers {
                    a.extend(["--header".into(), h.clone()]);
                }
            } else {
                for e in &n.env {
                    a.extend(["--env".into(), e.clone()]);
                }
                a.push("--".into());
                a.push(alvo.into());
                a.extend(n.args.iter().cloned());
            }
            let refs: Vec<&str> = a.iter().map(String::as_str).collect();
            run_em(dir, &bin, &refs)
        }
        _ => {
            // Codex: só configuração global nesta interface.
            if n.scope == "project" {
                return Err("O Codex só tem configuração MCP global.".into());
            }
            if !n.headers.is_empty() {
                return Err("O Codex não recebe cabeçalhos por este formulário.".into());
            }
            let mut a: Vec<String> = vec!["mcp".into(), "add".into(), n.name.clone()];
            for e in &n.env {
                a.extend(["--env".into(), e.clone()]);
            }
            if matches!(n.transport.as_str(), "http" | "sse") {
                a.extend(["--url".into(), alvo.into()]);
            } else {
                a.push("--".into());
                a.push(alvo.into());
                a.extend(n.args.iter().cloned());
            }
            let refs: Vec<&str> = a.iter().map(String::as_str).collect();
            run_em(None, &bin, &refs)
        }
    }
}

/// O mapa de servidores dentro do `opencode.json`, seja `mcp.servers` ou `mcp`.
fn mapa_mcp(v: &mut serde_json::Value) -> Option<&mut serde_json::Map<String, serde_json::Value>> {
    let m = v.get_mut("mcp")?.as_object_mut()?;
    if m.contains_key("servers") {
        m.get_mut("servers")?.as_object_mut()
    } else {
        Some(m)
    }
}

/// Tira um servidor do arquivo do OpenCode. false quando o arquivo ou o nome
/// não existe.
fn remover_do_opencode(arquivo: &Path, name: &str) -> Result<bool, String> {
    if !arquivo.is_file() {
        return Ok(false);
    }
    let txt = std::fs::read_to_string(arquivo).map_err(|e| format!("{}: {e}", arquivo.display()))?;
    let mut v: serde_json::Value = serde_json::from_str(&txt).map_err(|e| format!("{} ilegível: {e}", arquivo.display()))?;
    let removido = mapa_mcp(&mut v).is_some_and(|m| m.remove(name).is_some());
    if !removido {
        return Ok(false);
    }
    let novo = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    std::fs::write(arquivo, format!("{novo}\n")).map_err(|e| format!("{}: {e}", arquivo.display()))?;
    Ok(true)
}

/// Remove um servidor do provedor, no escopo pedido.
pub fn remover(provider: &str, project: Option<&Path>, scope: &str, name: &str) -> Result<String, String> {
    if !PROVEDORES.iter().any(|(id, _)| *id == provider) {
        return Err(format!("provedor desconhecido: {provider}"));
    }
    if !valid_name(name) {
        return Err("Nome inválido.".into());
    }
    // "" = a CLI não informou o escopo (lista do Claude): tenta no projeto.
    if !matches!(scope, "" | "global" | "project") {
        return Err(format!("escopo desconhecido: {scope}"));
    }
    if scope == "project" && project.is_none() {
        return Err("Escolha um projeto para o escopo de projeto.".into());
    }
    let dir = if scope == "global" { None } else { project };
    match provider {
        "claude" => remove_claude(dir, name, scope),
        "gemini" => {
            let bin = which_bin(provider).ok_or_else(|| format!("A CLI {provider} não foi achada no PATH."))?;
            let mut a = vec!["mcp", "remove"];
            if !scope.is_empty() {
                a.extend(["-s", if scope == "project" { "project" } else { "user" }]);
            }
            a.push(name);
            let envs: &[(&str, &str)] = if scope == "project" { &[("GEMINI_CLI_TRUST_WORKSPACE", "true")] } else { &[] };
            run_em_env(dir, &bin, &a, envs)
        }
        "codex" => {
            if scope == "project" {
                return Err("O Codex só tem configuração MCP global.".into());
            }
            let bin = which_bin(provider).ok_or_else(|| format!("A CLI {provider} não foi achada no PATH."))?;
            run_em(None, &bin, &["mcp", "remove", name])
        }
        _ => {
            // OpenCode não tem `mcp remove` na CLI: tira do arquivo.
            let mut arquivos = Vec::new();
            if scope == "global" {
                if let Some(h) = home() {
                    arquivos.push(h.join(".config/opencode/opencode.json"));
                }
            } else if let Some(p) = project {
                arquivos.push(p.join("opencode.json"));
                arquivos.push(p.join(".opencode/opencode.json"));
            }
            for arquivo in &arquivos {
                if remover_do_opencode(arquivo, name)? {
                    return Ok(format!("Removido {name} de {}", arquivo.display()));
                }
            }
            Err(format!("Servidor {name} não encontrado no opencode.json do escopo {scope}."))
        }
    }
}

// ------------------------------------------------------------ plugins

/// Plugin instalado na CLI (`claude plugin list --json`, conferido no 2.1.220).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    /// "nome@marketplace".
    pub id: String,
    pub version: String,
    pub scope: String,
    pub enabled: bool,
    /// Servidores MCP que o plugin traz (só os nomes).
    pub mcp_servers: Vec<String>,
}

pub fn parse_plugins(json: &str) -> Result<Vec<Plugin>, String> {
    let v: serde_json::Value = serde_json::from_str(json.trim()).map_err(|e| format!("lista de plugins ilegível: {e}"))?;
    let arr = v.as_array().ok_or("lista de plugins ilegível")?;
    Ok(arr
        .iter()
        .filter_map(|p| {
            Some(Plugin {
                id: p.get("id")?.as_str()?.to_string(),
                version: p.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                scope: p.get("scope").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                enabled: p.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false),
                mcp_servers: p.get("mcpServers").and_then(|m| m.as_object()).map(|m| m.keys().cloned().collect()).unwrap_or_default(),
            })
        })
        .collect())
}

pub fn plugins() -> Result<Vec<Plugin>, String> {
    let claude = claude()?;
    // Só a saída padrão: avisos no stderr quebrariam o JSON.
    let (ok, out) = crate::agents::provider::run_capture_stdout(&claude, &["plugin", "list", "--json"]).ok_or("Não consegui rodar a CLI claude.")?;
    if !ok {
        return Err("A CLI não listou os plugins.".into());
    }
    parse_plugins(&out)
}

/// Id aceito: "nome" ou "nome@marketplace", com as regras de `valid_name`.
pub fn valid_plugin_id(id: &str) -> bool {
    match id.split_once('@') {
        Some((n, m)) => valid_name(n) && valid_name(m),
        None => valid_name(id),
    }
}

pub fn set_plugin(id: &str, enabled: bool) -> Result<String, String> {
    if !valid_plugin_id(id) {
        return Err("Plugin inválido.".into());
    }
    run(&["plugin", if enabled { "enable" } else { "disable" }, id])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_list() {
        let out = "Checking MCP server health…\n\nclaude.ai Gmail: https://gmailmcp.googleapis.com/mcp/v1 - ✔ Connected\nclaude.ai Slack: https://mcp.slack.com/mcp - ! Needs authentication\nsentry: npx -y @sentry/mcp - ✘ Failed to connect\n";
        let l = parse_list(out);
        assert_eq!(l.len(), 3);
        assert_eq!((l[0].name.as_str(), &l[0].status, l[0].remote), ("claude.ai Gmail", &McpStatus::Connected, true));
        assert_eq!(l[1].status, McpStatus::NeedsAuth);
        assert_eq!((l[2].target.as_str(), &l[2].status, l[2].remote), ("npx -y @sentry/mcp", &McpStatus::Failed, false));
        assert_eq!(l[1].status_text, "Needs authentication");
    }

    #[test]
    fn parses_real_plugin_list() {
        let j = r#"[{"id":"vercel-plugin@vercel","version":"0.45.1","scope":"user","enabled":true,"installPath":"C:\\x","mcpServers":{"vercel":{"type":"http","url":"https://mcp.vercel.com"}}}]"#;
        let l = parse_plugins(j).unwrap();
        assert_eq!(l, vec![Plugin { id: "vercel-plugin@vercel".into(), version: "0.45.1".into(), scope: "user".into(), enabled: true, mcp_servers: vec!["vercel".into()] }]);
        assert!(parse_plugins("oi").is_err());
        assert!(valid_plugin_id("vercel-plugin@vercel") && !valid_plugin_id("a@b@c") && !valid_plugin_id("x; rm"));
    }

    #[test]
    fn validates_input() {
        assert!(valid_name("my-server.1") && !valid_name("a b") && !valid_name(""));
        assert!(add_claude(None, "x", "http", "ftp://a", &[], "local", &[], &[]).unwrap_err().contains("http"));
        assert!(add_claude(None, "x", "stdio", "npx", &[], "outro", &[], &[]).unwrap_err().contains("escopo"));
        assert!(add_claude(None, "x", "stdio", "npx", &[], "local", &["SEMIGUAL".into()], &[]).unwrap_err().contains("'='"));
        assert!(add_claude(None, "x", "stdio", "npx", &[], "local", &[], &["sem dois pontos".into()]).unwrap_err().contains("':'"));
    }

    #[test]
    fn pedido_de_mcp_novo_e_conferido_antes_de_rodar() {
        let base = NovoMcp {
            provider: "gemini".into(),
            project: None,
            scope: "global".into(),
            name: "x".into(),
            transport: "http".into(),
            target: "https://a/mcp".into(),
            args: Vec::new(),
            env: Vec::new(),
            headers: Vec::new(),
        };
        assert!(checar_pedido(&base).is_ok());
        assert!(checar_pedido(&NovoMcp { provider: "nada".into(), ..base.clone() }).unwrap_err().contains("provedor"));
        assert!(checar_pedido(&NovoMcp { scope: "project".into(), ..base.clone() }).unwrap_err().contains("projeto"));
        assert!(checar_pedido(&NovoMcp { name: "a b".into(), ..base.clone() }).unwrap_err().contains("Nome"));
        assert!(checar_pedido(&NovoMcp { transport: "ws".into(), ..base.clone() }).unwrap_err().contains("transporte"));
        assert!(checar_pedido(&NovoMcp { headers: vec!["sem dois pontos".into()], ..base.clone() }).unwrap_err().contains("':'"));
    }

    #[test]
    fn le_configs_dos_outros_provedores() {
        let d = std::env::temp_dir().join(format!("argus-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();

        // OpenCode: formato novo (`mcp.servers`) e antigo (`mcp.<nome>`).
        let oc = d.join("opencode.json");
        std::fs::write(&oc, r#"{"mcp":{"servers":{"a":{"type":"remote","url":"https://a/mcp"},"b":{"type":"local","command":["npx","-y","x"]},"c":{"type":"remote","url":"https://c","enabled":false}}}}"#).unwrap();
        let l = opencode_do_arquivo(&oc, "global");
        assert_eq!(l.len(), 3);
        assert_eq!(l.iter().find(|s| s.name == "a").unwrap().target, "https://a/mcp");
        assert_eq!(l.iter().find(|s| s.name == "b").unwrap().target, "npx -y x");
        assert_eq!(l.iter().find(|s| s.name == "c").unwrap().status_text, "desativado");
        std::fs::write(&oc, r#"{"mcp":{"velho":{"type":"remote","url":"https://v"}}}"#).unwrap();
        assert_eq!(opencode_do_arquivo(&oc, "project")[0].name, "velho");

        // Gemini.
        let ge = d.join("settings.json");
        std::fs::write(&ge, r#"{"mcpServers":{"g":{"command":"node","args":["s.js"],"trust":true},"h":{"httpUrl":"https://h/mcp"}}}"#).unwrap();
        let l = gemini_do_arquivo(&ge, "global");
        assert_eq!(l.len(), 2);
        assert_eq!(l.iter().find(|s| s.name == "g").unwrap().target, "node s.js");
        assert_eq!(l.iter().find(|s| s.name == "h").unwrap().target, "https://h/mcp");

        // Codex (TOML por linhas).
        let cx = d.join("config.toml");
        std::fs::write(&cx, "model = \"x\"\n[mcp_servers.um]\ncommand = \"npx\"\nargs = [\"-y\", \"a\"]\n[mcp_servers.um.env]\nK = \"v\"\n[mcp_servers.dois]\nurl = \"https://d/mcp\"\n").unwrap();
        let l = codex_do_arquivo(&cx);
        assert_eq!(l.len(), 2);
        assert_eq!(l.iter().find(|s| s.name == "um").unwrap().target, "npx");
        assert_eq!(l.iter().find(|s| s.name == "dois").unwrap().target, "https://d/mcp");

        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn remove_do_opencode_sem_estragar_o_resto() {
        let d = std::env::temp_dir().join(format!("argus-mcp-rm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("opencode.json");
        std::fs::write(&f, r#"{"$schema":"x","mcp":{"servers":{"a":{"url":"u"},"b":{"url":"v"}}}}"#).unwrap();
        assert!(remover_do_opencode(&f, "a").unwrap());
        assert!(!remover_do_opencode(&f, "a").unwrap());
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["$schema"], "x");
        assert!(v["mcp"]["servers"].get("a").is_none());
        assert!(v["mcp"]["servers"].get("b").is_some());
        let _ = std::fs::remove_dir_all(&d);
    }
}
