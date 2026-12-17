//! Comandos de shell liberados ao agente sem o usuário configurar nada.
//!
//! O claude roda com `--permission-mode acceptEdits`: edições de arquivo passam,
//! mas todo comando de shell é negado, a não ser o que for listado em
//! `--allowedTools`. Sem um conjunto padrão, nem `git status` funcionava. Aqui
//! ficam: o conjunto padrão (git somente leitura e inspeção básica), os níveis
//! com liga/desliga ("Git local", "Git remoto" e "Compilar e testar") e a
//! montagem dos argumentos, somando a lista "Comandos permitidos ao agente" do
//! projeto.
//!
//! Sintaxe conferida no claude 2.1.220 (`claude --help`: `--allowedTools
//! "Bash(git *)"`): `Ferramenta(prefixo:*)` libera o comando e os argumentos;
//! `Ferramenta(comando)` libera só o comando exato. No Windows a CLI tem também a
//! ferramenta `PowerShell` (vista na lista `tools` da inicialização do
//! stream-json): os mesmos padrões valem para ela.

use crate::agents::orchestrator::WorkMode;
use crate::agents::provider::CommandSpec;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Git que só lê. `branch` e `remote` entram só nas formas que não criam nem apagam.
pub const GIT_READ: &[&str] = &[
    "git status:*",
    "git diff:*",
    "git log:*",
    "git show:*",
    "git ls-files:*",
    "git rev-parse:*",
    "git blame:*",
    "git grep:*",
    "git branch",
    "git branch --list:*",
    "git branch --show-current",
    "git branch -a",
    "git branch -r",
    "git branch -v",
    "git branch -vv",
    "git remote",
    "git remote -v",
    "git stash list:*",
];

/// Inspeção básica, que não altera nada.
/// `cd` entra porque o agente costuma escrever `cd <pasta>; git status`: sem ele o
/// comando inteiro era negado (visto numa tarefa real). O que vem depois do `cd`
/// continua precisando estar liberado.
/// Procurar e ler também são inspeção: sem `grep`/`rg`/`find` o agente não
/// consegue nem procurar um texto no projeto (visto numa tarefa real, com o
/// comando negado no meio do trabalho). Só entram formas que leem; `sed` e
/// `awk` ficam de fora porque escrevem arquivo (`sed -i`).
pub const INSPECT: &[&str] = &[
    "cd:*", "ls:*", "dir:*", "pwd", "cat:*", "type:*", "head:*", "tail:*", "wc:*", "which:*", "where:*", "grep:*", "rg:*",
    // `findstr` (Windows) é busca de texto; o `find` do unix fica de fora, porque
    // apaga e executa (`-delete`, `-exec`).
    "findstr:*", "sort:*", "uniq:*", "cut:*", "tr:*", "echo:*", "basename:*", "dirname:*", "stat:*", "file:*",
    "diff:*", "tree:*", "du:*", "df:*", "env", "date",
];

/// As formas do PowerShell para a mesma inspeção (só na ferramenta `PowerShell`).
pub const INSPECT_POWERSHELL: &[&str] = &[
    "Set-Location:*", "Get-ChildItem:*", "Get-Content:*", "Get-Location", "Get-Command:*", "Test-Path:*", "Select-String:*",
    "Select-Object:*", "Measure-Object:*", "Where-Object:*", "Sort-Object:*", "Resolve-Path:*", "Get-Item:*", "Get-Date",
];

/// Só no modo Auto: consultas do sistema e das ferramentas que não alteram
/// nada. Sem elas, cada uma passava pelo classificador do `auto` da CLI, que
/// às vezes negava uma consulta inofensiva (visto: `pacman -Q`, `gh run view`
/// e `ps` negados em sequência numa conversa real). Ficam de fora os que
/// escrevem ou executam código qualquer: `sed`, `awk`, `curl`, `python -c`,
/// `fd` (tem `-x`). O `find` entra, com `-delete`/`-exec` negados em
/// [`AUTO_DENY`].
pub const AUTO_READ: &[&str] = &[
    // Sistema e processos.
    "ps:*", "pgrep:*", "uptime", "uname:*", "hostname", "whoami", "id", "free:*", "lsblk:*", "findmnt:*", "ss:*",
    "ip addr:*", "ip a:*", "ip route:*", "ip link:*", "lsof:*", "journalctl:*", "nproc", "lscpu:*", "lsusb:*", "lspci:*",
    "tasklist:*", "netstat:*", "ipconfig:*", "systeminfo", "where.exe:*",
    // Arquivos: ler, comparar, conferir.
    "find:*", "readlink:*", "realpath:*", "od:*", "xxd:*", "hexdump:*", "nl:*", "column:*", "cmp:*", "jq:*",
    "md5sum:*", "sha1sum:*", "sha256sum:*", "sha512sum:*", "certutil -hashfile:*",
    // Versão e consulta das ferramentas.
    "node --version", "node -v", "npm --version", "npm -v", "npm ls:*", "npm list:*", "npm view:*", "npm outdated:*",
    "npm config get:*", "npx --version", "pnpm --version", "pnpm ls:*", "pnpm list:*", "yarn --version", "bun --version",
    "deno --version", "cargo --version", "cargo -V", "cargo tree:*", "cargo metadata:*", "cargo search:*", "rustc --version",
    "rustc -V", "rustup show:*", "rustup target list:*", "rustup toolchain list:*", "python --version", "python3 --version",
    "python -V", "python3 -V", "pip list:*", "pip show:*", "pip3 list:*", "pip3 show:*", "pip --version", "go version",
    "go env:*", "java -version", "javac -version", "dotnet --info", "dotnet --version", "dotnet --list-sdks",
    "git --version", "gh --version", "docker --version", "claude --version", "opencode --version", "codex --version",
    "gemini --version",
    // Git que só lê (além do conjunto básico).
    "git config --get:*", "git config --list:*", "git config -l:*", "git describe:*", "git shortlog:*", "git cat-file:*",
    "git count-objects:*", "git check-ignore:*", "git worktree list:*", "git tag -l:*", "git tag --list:*", "git rev-list:*",
    "git merge-base:*", "git for-each-ref:*", "git name-rev:*", "git ls-tree:*", "git ls-remote:*", "git reflog show:*",
    // GitHub: só consulta.
    "gh auth status:*", "gh run view:*", "gh run list:*", "gh run watch:*", "gh release view:*", "gh release list:*",
    "gh pr view:*", "gh pr list:*", "gh pr diff:*", "gh pr checks:*", "gh pr status:*", "gh issue view:*", "gh issue list:*",
    "gh repo view:*", "gh workflow list:*", "gh workflow view:*",
    // Pacotes instalados.
    "pacman -Q:*", "pacman -Qi:*", "pacman -Ql:*", "pacman -Qo:*", "pacman -Ss:*", "pacman -Si:*", "apt list:*",
    "apt show:*", "apt-cache policy:*", "dpkg -l:*", "dpkg -L:*", "rpm -q:*", "flatpak list:*", "brew list:*", "brew info:*",
    "winget list:*", "winget show:*", "choco list:*", "scoop list:*",
    // Banco só de leitura e contêineres só de consulta.
    "sqlite3 -readonly:*", "docker ps:*", "docker images:*", "docker logs:*", "docker inspect:*", "docker compose ps:*",
    "docker compose logs:*", "docker stats --no-stream:*",
];

/// Só no modo Auto e fora do Windows: consultas do Linux (serviços, sessão,
/// hardware, áudio, vídeo e rede). Ficam fora do Windows para não pesar a linha
/// de comando, que lá tem limite de 32.767 caracteres.
pub const AUTO_READ_LINUX: &[&str] = &[
    "systemctl status:*", "systemctl list-units:*", "systemctl list-unit-files:*", "systemctl is-active:*",
    "systemctl is-enabled:*", "systemctl is-failed:*", "systemctl show:*", "systemctl cat:*", "systemctl --user status:*",
    "systemctl --user list-units:*", "systemctl --user is-active:*", "systemctl --user show:*", "systemd-analyze:*",
    "loginctl:*", "hostnamectl", "hostnamectl status:*", "timedatectl", "timedatectl status:*", "localectl", "localectl status:*",
    "lsmod", "modinfo:*", "dmesg:*", "sensors:*", "nvidia-smi:*", "inxi:*", "fastfetch:*", "neofetch:*", "vmstat:*",
    "iostat:*", "swapon --show:*", "zramctl:*", "mount", "top -b:*", "w", "who:*", "last:*", "groups:*", "getent:*",
    "printenv:*", "locale:*", "ldd:*", "ldconfig -p:*", "strings:*", "udevadm info:*", "upower:*", "fc-list:*",
    "glxinfo:*", "vulkaninfo:*", "xrandr --listmonitors:*", "xrandr --query:*", "wlr-randr", "pactl list:*", "pactl info:*",
    "wpctl status:*", "wpctl inspect:*", "nmcli device status:*", "nmcli connection show:*", "nmcli general:*",
    "xdg-mime query:*", "gsettings get:*", "dconf read:*", "checkupdates:*", "flatpak info:*", "snap list:*",
    // Rede: diagnóstico sem enviar dado (só cabeçalho no curl).
    "ping -c:*", "dig:*", "nslookup:*", "host:*", "traceroute:*", "tracepath:*", "curl -I:*", "curl -sI:*", "curl --head:*",
];

/// Só no modo Auto: instalação de dependências pelos gerenciadores de pacote
/// das linguagens e pelos que instalam só para o usuário. Fica de fora o que
/// pede `sudo` (pacman, apt, dnf, yay/paru): o `sudo` está na lista de nocivos
/// e, num turno sem terminal, não haveria quem digitasse a senha.
pub const AUTO_INSTALL: &[&str] = &[
    "npm install:*", "npm i:*", "npm ci:*", "npm update:*", "pnpm install:*", "pnpm i:*", "pnpm add:*", "pnpm update:*",
    "yarn install:*", "yarn add:*", "bun install:*", "bun i:*", "bun add:*", "deno install:*", "pip install:*",
    "pip3 install:*", "python -m pip install:*", "python3 -m pip install:*", "python -m venv:*", "python3 -m venv:*",
    "uv pip install:*", "uv add:*", "uv sync:*", "uv venv:*", "pipx install:*", "cargo add:*", "cargo fetch:*",
    "cargo install:*", "cargo update:*", "rustup target add:*", "rustup component add:*", "rustup update:*", "go get:*",
    "go install:*", "go mod download:*", "go mod tidy:*", "dotnet restore:*", "dotnet add:*", "dotnet tool install:*",
    "composer install:*", "composer require:*", "gem install:*", "bundle install:*", "flatpak install --user:*",
    "brew install:*", "winget install:*", "scoop install:*",
];

/// Ferramentas do claude liberadas no modo Auto além do shell: pesquisa e
/// leitura de página na web (sem elas, cada busca passava pelo classificador).
pub const AUTO_TOOLS: &[&str] = &["WebSearch", "WebFetch"];

/// As consultas do PowerShell para o modo Auto (só na ferramenta `PowerShell`).
pub const AUTO_READ_POWERSHELL: &[&str] = &[
    "Get-Process:*", "Get-Service:*", "Get-NetTCPConnection:*", "Get-NetIPAddress:*", "Get-CimInstance:*",
    "Get-ComputerInfo:*", "Get-Volume:*", "Get-Disk:*", "Get-PSDrive:*", "Get-FileHash:*", "Get-Acl:*", "Get-WinEvent:*",
    "Get-EventLog:*", "Get-ItemProperty:*", "Get-Package:*", "Get-Module:*", "Get-Host", "Get-Culture", "Get-TimeZone",
    "Format-Table:*", "Format-List:*", "ConvertTo-Json:*", "ConvertFrom-Json:*", "Out-String:*", "Group-Object:*",
    "Compare-Object:*", "Get-Unique:*",
];

/// Formas do `find` que apagam ou executam: negadas mesmo com o `find:*` do
/// modo Auto (a negação vence a liberação na CLI).
pub const AUTO_DENY: &[&str] = &["find * -delete*", "find * -exec*", "find * -execdir*", "find * -ok*", "find * -fprint*", "find * -fls*"];

/// Nível "Git local": altera o repositório, sem falar com servidor nenhum.
pub const GIT_LOCAL: &[&str] = &[
    "git add:*",
    "git commit:*",
    "git restore:*",
    "git checkout:*",
    "git switch:*",
    "git branch:*",
    "git merge:*",
    "git rebase:*",
    "git stash:*",
    "git tag:*",
];

/// Nível "Git remoto": fala com o servidor.
pub const GIT_REMOTE: &[&str] = &["git push:*", "git pull:*", "git fetch:*", "git clone:*"];

/// Com o "Git remoto" ligado, o push forçado continua negado.
pub const FORCE_PUSH: &[&str] = &["git push --force:*", "git push -f:*", "git push --force-with-lease:*", "git push * --force*", "git push * -f"];

/// Nível "Compilar e testar": o que o agente roda para conferir o próprio
/// trabalho (build, testes, tipos, formatação). Nada que instale dependência,
/// publique pacote ou fale com servidor de produção — isso continua de fora.
/// O `pnpm`/`yarn`/`bun` aceitam o nome do script direto (`pnpm build` em vez de
/// `pnpm run build`), e é assim que o agente escreve. Sem estes, o comando de
/// build do projeto continuava negado.
pub const BUILD: &[&str] = &[
    "npm run:*",
    "npm test:*",
    "npm exec:*",
    "pnpm build:*",
    "pnpm dev:*",
    "pnpm test:*",
    "pnpm lint:*",
    "pnpm typecheck:*",
    "pnpm check:*",
    "pnpm format:*",
    "pnpm preview:*",
    "pnpm -r:*",
    "yarn build:*",
    "yarn dev:*",
    "yarn lint:*",
    "yarn typecheck:*",
    "corepack pnpm:*",
    "corepack yarn:*",
    "corepack enable:*",
    "corepack --version",
    "bun run:*",
    "bun test:*",
    "deno task:*",
    "deno test:*",
    // O agente roda script do próprio projeto (teste, gerador, verificação).
    // Não é um poder novo: `npm run` já executa o que estiver no package.json.
    "node:*",
    "tsx:*",
    "vitest:*",
    "jest:*",
    "eslint:*",
    "prettier:*",
    "npx tsc:*",
    "npx vitest:*",
    "npx jest:*",
    "npx eslint:*",
    "npx prettier:*",
    "pnpm run:*",
    "pnpm test:*",
    "yarn run:*",
    "yarn test:*",
    "cargo build:*",
    "cargo check:*",
    "cargo test:*",
    "cargo clippy:*",
    "cargo fmt:*",
    "go build:*",
    "go test:*",
    "go vet:*",
    "dotnet build:*",
    "dotnet test:*",
    "mvn -B test:*",
    "mvn -B package:*",
    "gradle build:*",
    "gradlew build:*",
    "./gradlew build:*",
    "make:*",
    "pytest:*",
    "python -m pytest:*",
    "python -m unittest:*",
    "ruff check:*",
    "tsc:*",
];

/// Nunca entram no padrão (só pela lista do projeto, por decisão do usuário).
pub const NEVER_BY_DEFAULT: &[&str] = &["git push --force", "git reset --hard", "git clean", "shell genérico (qualquer comando)"];

/// Os níveis que o usuário liga e desliga: os dois de git que alteram o
/// repositório e o de compilar e testar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitLevels {
    pub local: bool,
    pub remote: bool,
    /// Build, testes e checagem de tipos (`BUILD`).
    pub build: bool,
}

impl GitLevels {
    /// Padrão sem nenhuma preferência gravada: "Git local" ligado na cópia isolada
    /// (o usuário revisa antes de aplicar) e desligado direto na pasta; "Git
    /// remoto" desligado nos dois; "Compilar e testar" ligado, para o agente
    /// conferir o próprio trabalho sem precisar pedir.
    pub fn defaults(mode: WorkMode) -> Self {
        Self { local: mode == WorkMode::Isolated, remote: false, build: true }
    }
}

/// O conjunto padrão, para a interface mostrar o que está liberado.
#[derive(Debug, Clone, Serialize)]
pub struct DefaultSet {
    pub git_read: Vec<String>,
    pub inspect: Vec<String>,
    pub inspect_powershell: Vec<String>,
    pub git_local: Vec<String>,
    pub git_remote: Vec<String>,
    pub build: Vec<String>,
    pub never: Vec<String>,
}

pub fn default_set() -> DefaultSet {
    let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
    DefaultSet {
        git_read: v(GIT_READ),
        inspect: v(INSPECT),
        inspect_powershell: v(INSPECT_POWERSHELL),
        git_local: v(GIT_LOCAL),
        git_remote: v(GIT_REMOTE),
        build: v(BUILD),
        never: v(NEVER_BY_DEFAULT),
    }
}

/// Padrões de shell liberados para os níveis dados (sem a lista do projeto).
fn shell_patterns(levels: GitLevels) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = GIT_READ.iter().chain(INSPECT).copied().collect();
    if levels.local {
        v.extend(GIT_LOCAL);
    }
    if levels.remote {
        v.extend(GIT_REMOTE);
    }
    if levels.build {
        v.extend(BUILD);
    }
    v
}

/// Entradas de `--allowedTools`: o padrão dos níveis (para `Bash` e `PowerShell`)
/// mais a lista do projeto. Entradas do projeto já no formato `Ferramenta(...)`
/// passam direto; o resto vira `Bash(<cmd>)`.
pub fn allowed_tools(project_cmds: &[String], levels: GitLevels) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !out.contains(&s) {
            out.push(s);
        }
    };
    for tool in ["Bash", "PowerShell"] {
        for p in shell_patterns(levels) {
            push(format!("{tool}({p})"));
        }
    }
    for p in INSPECT_POWERSHELL {
        push(format!("PowerShell({p})"));
    }
    for c in project_cmds.iter().map(|c| c.trim()).filter(|c| !c.is_empty()) {
        push(if c.ends_with(')') && c.contains('(') { c.to_string() } else { format!("Bash({c})") });
    }
    out
}

/// Entradas de `--disallowedTools`: com o "Git remoto" ligado, o push forçado
/// segue negado, a não ser que a lista do projeto o libere de propósito.
pub fn disallowed_tools(project_cmds: &[String], levels: GitLevels) -> Vec<String> {
    let user_forces = project_cmds.iter().any(|c| c.contains("--force") || c.contains("push -f"));
    if !levels.remote || user_forces {
        return Vec::new();
    }
    ["Bash", "PowerShell"].iter().flat_map(|t| FORCE_PUSH.iter().map(move |p| format!("{t}({p})"))).collect()
}

/// Padrões de shell liberados no opencode, no formato de wildcard dele. Vale
/// para a config V1 e para as regras V2 gravadas na sessão do serviço.
pub fn opencode_shell_allow_patterns(project_cmds: &[String], levels: GitLevels) -> Vec<String> {
    let mut v = Vec::new();
    let mut push = |p: &str| {
        let p = p.trim();
        if p.is_empty() || v.iter().any(|s| s == p) {
            return;
        }
        v.push(p.to_string());
    };
    for p in shell_patterns(levels).into_iter().chain(INSPECT_POWERSHELL.iter().copied()) {
        match p.strip_suffix(":*") {
            Some(base) => {
                push(base);
                push(&format!("{base} *"));
            }
            None => push(p),
        }
    }
    for c in project_cmds {
        // `Bash(npm test:*)` e afins: só o que está dentro dos parênteses.
        let c = c.trim();
        let inner = c.find('(').filter(|_| c.ends_with(')')).map(|i| &c[i + 1..c.len() - 1]).unwrap_or(c);
        match inner.strip_suffix(":*") {
            Some(base) => {
                push(base);
                push(&format!("{base} *"));
            }
            None => push(inner),
        }
    }
    v
}

/// Política do opencode no modo Restrito: edição liberada, shell só nos padrões
/// liberados (os mesmos do claude) e o resto negado. Sem regra "ask": num `run`
/// não há quem aprove (a CLI nega sozinha).
pub fn opencode_restricted_config(project_cmds: &[String], levels: GitLevels) -> String {
    let mut bash = serde_json::Map::new();
    bash.insert("*".into(), "deny".into());
    for p in opencode_shell_allow_patterns(project_cmds, levels) {
        bash.insert(p, "allow".into());
    }
    if levels.remote {
        for p in FORCE_PUSH {
            bash.insert(p.trim_end_matches(":*").to_string() + "*", "deny".into());
        }
    }
    serde_json::json!({ "permission": { "edit": "allow", "bash": bash, "external_directory": "deny" } }).to_string()
}

/// Regras V2 do opencode para a sessão criada no serviço compartilhado.
///
/// Num `opencode run` não-interativo uma regra `ask` é auto-rejeitada pela CLI;
/// por isso as regras do Argus chegam como `allow`/`deny` no `POST /api/session`
/// (ou no `PATCH` da sessão, nos turnos seguintes). A ordem importa: a última
/// regra que casa vence.
///
/// Fora da pasta (`external_directory`, que vale para `cd`, leitura e escrita):
/// - Auto: liberado. O Auto confia no agente e só barra os nocivos; negar fora
///   da pasta bloqueava até `cd /tmp/...` e consultas no resto da máquina;
/// - Restrito: negado, exceto a pasta de dados do Argus (anexos) e a pasta
///   temporária, sem as quais o agente não lê o anexo que a própria IDE mandou;
/// - Planejar no chat geral: liberado, porque o agente `plan` não escreve e a
///   conversa existe para ler o computador.
pub fn opencode_session_rules(project: &Path, levels: GitLevels, mode: PermissionMode, access: AccessMode) -> serde_json::Value {
    let rule = |action: &str, resource: &str, effect: &str| {
        serde_json::json!({ "action": action, "resource": resource, "effect": effect })
    };
    let mut rules = Vec::new();
    match access {
        // A política é desligada de propósito nesta conversa.
        AccessMode::Bypass => rules.push(rule("*", "*", "allow")),
        // O agente `plan` da própria CLI já traz as regras de só leitura.
        AccessMode::Plan => {
            if crate::chat_geral::is(project) {
                rules.push(rule("external_directory", "*", "allow"));
            }
        }
        AccessMode::Normal => {
            if mode == PermissionMode::Auto {
                rules.push(rule("*", "*", "allow"));
                for p in crate::harmful::opencode_session_deny_patterns() {
                    rules.push(rule("shell", &p, "deny"));
                }
            } else {
                rules.push(rule("shell", "*", "deny"));
                let cmds = crate::procs::allowed_commands(project);
                for p in opencode_shell_allow_patterns(&cmds, levels) {
                    rules.push(rule("shell", &p, "allow"));
                }
                if levels.remote {
                    for p in FORCE_PUSH {
                        rules.push(rule("shell", &format!("{}*", p.trim_end_matches(":*")), "deny"));
                    }
                }
                rules.push(rule("edit", "*", "allow"));
                rules.push(rule("external_directory", "*", "deny"));
                for dir in opencode_restricted_external_dirs() {
                    rules.push(rule("external_directory", &dir, "allow"));
                }
            }
        }
    }
    serde_json::Value::Array(rules)
}

/// Pastas fora do projeto que o Restrito do opencode ainda libera: a pasta de
/// dados do Argus (anexos) e a temporária. Formato do recurso do opencode:
/// `<pasta>/*`, com `/` (o `*` dele casa subpastas também).
fn opencode_restricted_external_dirs() -> Vec<String> {
    let mut v = Vec::new();
    for d in [crate::paths::data_dir(), Some(std::env::temp_dir())].into_iter().flatten() {
        let d = d.to_string_lossy().replace('\\', "/");
        let p = format!("{}/*", d.trim_end_matches('/'));
        if !v.contains(&p) {
            v.push(p);
        }
    }
    v
}

/// Argumentos de permissão para a linha de comando do claude.
pub fn args(project_cmds: &[String], levels: GitLevels) -> Vec<String> {
    let mut v = vec!["--allowedTools".to_string()];
    v.extend(allowed_tools(project_cmds, levels));
    let deny = disallowed_tools(project_cmds, levels);
    if !deny.is_empty() {
        v.push("--disallowedTools".to_string());
        v.extend(deny);
    }
    v
}

/// Modo de permissão dos agentes. "Auto" (padrão): o agente roda comandos sem
/// pedir e só os nocivos (`crate::harmful`) ficam bloqueados. "Restrito": o
/// comportamento anterior (no claude, só edições e a lista liberada).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PermissionMode {
    #[default]
    Auto,
    Restricted,
}

impl PermissionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Restricted => "restricted",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "restricted" => Some(Self::Restricted),
            _ => None,
        }
    }
}

/// Modo de acesso de uma conversa (por tarefa, escolhido no composer).
/// - Planejar: o agente só lê e propõe; nada é alterado.
/// - Normal: vale o modo de permissão (Auto/Restrito) e a política de shell.
/// - Bypass: o agente roda sem pedir aprovação e sem a política do Argus. Nunca é
///   o padrão; vale só para a conversa onde foi ligado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccessMode {
    Plan,
    #[default]
    Normal,
    Bypass,
}

impl AccessMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Normal => "normal",
            Self::Bypass => "bypass",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "plan" => Some(Self::Plan),
            "normal" => Some(Self::Normal),
            "bypass" => Some(Self::Bypass),
            _ => None,
        }
    }
}

fn program_is(spec: &CommandSpec, name: &str) -> bool {
    Path::new(&spec.program).file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(name))
}

fn replace_after(args: &mut [String], flag: &str, value: &str) {
    if let Some(i) = args.iter().position(|a| a == flag) {
        if let Some(v) = args.get_mut(i + 1) {
            *v = value.to_string();
        }
    }
}

/// Arquivo de política do gemini para o modo Auto (conteúdo fixo, regravado a
/// cada turno numa pasta temporária do Argus; nunca no `~/.gemini`).
fn gemini_policy_file() -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join("argus");
    std::fs::create_dir_all(&dir).ok()?;
    let f = dir.join("gemini-auto-policy.toml");
    std::fs::write(&f, crate::harmful::gemini_policy_toml()).ok()?;
    Some(f)
}

/// Acrescenta as permissões a um comando de agente, conforme o modo:
/// - claude: Restrito = `acceptEdits` + `--allowedTools` (padrão + níveis + lista
///   do projeto); Auto = `--permission-mode auto` (classificador da CLI), a mesma
///   lista liberada e os nocivos em `--disallowedTools`;
/// - codex (Auto): rede liberada dentro do sandbox `workspace-write`;
/// - gemini (Auto): `--approval-mode yolo` com a política de nocivos (`--admin-policy`);
/// - opencode: nada aqui. No serviço compartilhado as regras vão na sessão
///   (`opencode_session_rules`), gravadas por `agents::opencode_session`.
pub fn apply(mut spec: CommandSpec, project: &Path, levels: GitLevels, mode: PermissionMode) -> CommandSpec {
    let auto = mode == PermissionMode::Auto;
    if program_is(&spec, "claude") {
        let cmds = crate::procs::allowed_commands(project);
        spec.args.extend(args(&cmds, levels));
        if auto {
            // O classificador do modo `auto` não atende o Haiku: com ele a CLI
            // cai em "pedir permissão" e, em `-p`, nega até o Edit (visto no
            // claude 2.1.220). Para o Haiku fica `acceptEdits` com o shell
            // liberado e só a lista de nocivos negada.
            let haiku = spec.args.windows(2).any(|w| w[0] == "--model" && w[1].to_lowercase().contains("haiku"));
            if haiku {
                if let Some(i) = spec.args.iter().position(|a| a == "--allowedTools") {
                    let at = i + 1;
                    let web = AUTO_TOOLS.iter().map(|t| t.to_string());
                    spec.args.splice(at..at, ["Bash".to_string(), "PowerShell".to_string()].into_iter().chain(web));
                }
            } else {
                replace_after(&mut spec.args, "--permission-mode", "auto");
            }
            // Consultas comuns que só leem: liberadas sem passar pelo
            // classificador, que às vezes negava uma delas sem motivo.
            // No Haiku o shell inteiro já está liberado (acima).
            if let Some(i) = spec.args.iter().position(|a| a == "--allowedTools").filter(|_| !haiku) {
                let extra = auto_read_tools();
                let at = i + 1;
                spec.args.splice(at..at, extra);
            }
            let mut deny = crate::harmful::claude_disallowed();
            for tool in ["Bash", "PowerShell"] {
                deny.extend(AUTO_DENY.iter().map(|p| format!("{tool}({p})")));
            }
            // Quem liberou algo de propósito na lista do projeto não é contrariado.
            deny.retain(|d| !cmds.iter().any(|c| d.contains(c.trim_end_matches(":*").trim_end_matches('*'))));
            if !spec.args.iter().any(|a| a == "--disallowedTools") {
                spec.args.push("--disallowedTools".into());
            }
            spec.args.extend(deny);
        }
    } else if auto && program_is(&spec, "codex") {
        let at = spec.args.iter().position(|a| a == "approval_policy=never").map(|i| i + 1).unwrap_or(spec.args.len().min(1));
        spec.args.insert(at, "sandbox_workspace_write.network_access=true".into());
        spec.args.insert(at, "-c".into());
    } else if auto && program_is(&spec, "gemini") {
        if let Some(f) = gemini_policy_file() {
            replace_after(&mut spec.args, "--approval-mode", "yolo");
            spec.args.push("--admin-policy".into());
            spec.args.push(f.to_string_lossy().into_owned());
        }
    }
    spec
}

/// Entradas do `--allowedTools` que o modo Auto acrescenta: [`AUTO_TOOLS`] (web),
/// [`AUTO_READ`] e [`AUTO_INSTALL`] para o shell; no Windows também para o
/// `PowerShell`, com [`AUTO_READ_POWERSHELL`]; fora dele, [`AUTO_READ_LINUX`].
pub fn auto_read_tools() -> Vec<String> {
    auto_read_tools_for(cfg!(windows))
}

/// [`auto_read_tools`] para um sistema escolhido. A ferramenta `PowerShell` só
/// existe no Windows; as consultas do Linux só fazem sentido fora dele.
fn auto_read_tools_for(windows: bool) -> Vec<String> {
    let mut v: Vec<String> = AUTO_TOOLS.iter().map(|t| t.to_string()).collect();
    let common = || AUTO_READ.iter().chain(AUTO_INSTALL);
    if windows {
        for tool in ["Bash", "PowerShell"] {
            v.extend(common().map(|p| format!("{tool}({p})")));
        }
        v.extend(AUTO_READ_POWERSHELL.iter().map(|p| format!("PowerShell({p})")));
    } else {
        v.extend(common().chain(AUTO_READ_LINUX).map(|p| format!("Bash({p})")));
    }
    v
}

/// Consultas do sistema que só leem, para o Planejar: [`AUTO_READ`] (sem o
/// `find`, cujas formas que apagam e executam só são negadas no Auto) e, fora
/// do Windows, [`AUTO_READ_LINUX`]. Nada que instale nem que vá à web.
///
/// O chat geral roda sempre em Planejar (`chat_geral::effective_access`) e é
/// justamente para perguntas sobre a máquina: sem isto `lsblk`, `flatpak list`
/// e `grep /proc/mounts` foram negados em sequência numa conversa real
/// (04/12/2026).
pub fn system_read_tools() -> Vec<String> {
    system_read_tools_for(cfg!(windows))
}

fn system_read_tools_for(windows: bool) -> Vec<String> {
    let leitura = || AUTO_READ.iter().filter(|p| !p.starts_with("find:"));
    let mut v: Vec<String> = Vec::new();
    if windows {
        for tool in ["Bash", "PowerShell"] {
            v.extend(leitura().map(|p| format!("{tool}({p})")));
        }
        v.extend(AUTO_READ_POWERSHELL.iter().map(|p| format!("PowerShell({p})")));
    } else {
        v.extend(leitura().chain(AUTO_READ_LINUX).map(|p| format!("Bash({p})")));
    }
    v
}

/// Argumentos do claude em Planejar: shell só de leitura (git de leitura e
/// inspeção) e as ferramentas de escrita negadas.
pub fn plan_args() -> Vec<String> {
    let mut v = vec!["--allowedTools".to_string()];
    v.extend(plan_allowed());
    v.push("--disallowedTools".into());
    v.extend(["Write", "Edit", "MultiEdit", "NotebookEdit"].map(String::from));
    v
}

/// O que o Planejar libera no claude, sem as flags: git de leitura, inspeção
/// e consultas do sistema. O chat geral parte disto (`chat_geral::claude_args`).
pub fn plan_allowed() -> Vec<String> {
    let mut v = Vec::new();
    for tool in ["Bash", "PowerShell"] {
        v.extend(GIT_READ.iter().chain(INSPECT).map(|p| format!("{tool}({p})")));
    }
    v.extend(INSPECT_POWERSHELL.iter().map(|p| format!("PowerShell({p})")));
    v.extend(system_read_tools());
    v
}

/// Como `apply`, considerando o modo de acesso da conversa: em Planejar e em
/// Bypass os argumentos já vêm do provedor (`TurnOptions::access`) e a política
/// de shell do Argus não entra (Planejar não altera nada; Bypass a desliga).
pub fn apply_for(spec: CommandSpec, project: &Path, levels: GitLevels, mode: PermissionMode, access: AccessMode) -> CommandSpec {
    let spec = match access {
        AccessMode::Normal => apply(spec, project, levels, mode),
        AccessMode::Plan | AccessMode::Bypass => spec,
    };
    // Só o Windows tem o teto curto; no Linux e no macOS a linha aguenta megabytes.
    if !cfg!(windows) {
        return spec;
    }
    compactar(spec, crate::paths::data_dir().map(|d| d.join("permissoes")).as_deref(), LINHA_MAX)
}

/// Acima disto as listas de permissão saem da linha de comando para um arquivo.
///
/// O Windows recusa linha de comando acima de 32.767 caracteres com o erro 206
/// ("O nome do arquivo ou a extensão é muito grande"), e o turno nem começa.
/// Só as listas do Auto no Windows somam ~24,6 mil (medido em 04/12/2026);
/// com o aviso de sistema, as pastas e os comandos liberados do projeto,
/// passou do teto numa conversa real.
const LINHA_MAX: usize = 16_000;

/// Se os argumentos do claude passarem de `limite` caracteres, move todos os
/// `--allowedTools`/`--disallowedTools` para um arquivo de configuração
/// (`{"permissions": {"allow": [...], "deny": [...]}}`) passado em
/// `--settings`, que a CLI soma às outras configurações com as mesmas regras.
/// O nome do arquivo é o hash do conteúdo: a mesma política reusa o mesmo
/// arquivo. Sem pasta para gravar, deixa como estava.
pub fn compactar(mut spec: CommandSpec, pasta: Option<&Path>, limite: usize) -> CommandSpec {
    if !program_is(&spec, "claude") {
        return spec;
    }
    let total: usize = spec.args.iter().map(|a| a.len() + 3).sum();
    let Some(pasta) = pasta.filter(|_| total > limite) else { return spec };
    let mut allow: Vec<String> = Vec::new();
    let mut deny: Vec<String> = Vec::new();
    let mut resto: Vec<String> = Vec::with_capacity(spec.args.len());
    let mut alvo: Option<bool> = None; // Some(true) = allow, Some(false) = deny
    for a in std::mem::take(&mut spec.args) {
        if a == "--allowedTools" || a == "--allowed-tools" {
            alvo = Some(true);
        } else if a == "--disallowedTools" || a == "--disallowed-tools" {
            alvo = Some(false);
        } else if a.starts_with("--") {
            alvo = None;
            resto.push(a);
        } else {
            match alvo {
                Some(true) => allow.push(a),
                Some(false) => deny.push(a),
                None => resto.push(a),
            }
        }
    }
    let json = serde_json::json!({ "permissions": { "allow": allow, "deny": deny } }).to_string();
    use sha2::Digest;
    let hash: String = sha2::Sha256::digest(json.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    let arquivo = pasta.join(format!("permissoes-{hash}.json"));
    let gravado = arquivo.exists() || (std::fs::create_dir_all(pasta).is_ok() && std::fs::write(&arquivo, &json).is_ok());
    if !gravado {
        // Sem arquivo, a linha longa pelo menos tenta; perder as permissões seria pior.
        let mut v = resto;
        if !allow.is_empty() {
            v.push("--allowedTools".into());
            v.extend(allow);
        }
        if !deny.is_empty() {
            v.push("--disallowedTools".into());
            v.extend(deny);
        }
        spec.args = v;
        return spec;
    }
    resto.push("--settings".into());
    resto.push(arquivo.to_string_lossy().into_owned());
    spec.args = resto;
    spec
}

/// Padrão que libera exatamente o comando negado (para o atalho "Liberar este
/// comando neste projeto"). None quando a ferramenta não é de shell.
pub fn pattern_for_denied(tool: &str, command: &str) -> Option<String> {
    let cmd = command.trim();
    if cmd.is_empty() || cmd.contains('\n') {
        return None;
    }
    match tool {
        "Bash" => Some(cmd.to_string()),
        "PowerShell" => Some(format!("PowerShell({cmd})")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_mode_parse_and_skip_policy() {
        for m in [AccessMode::Plan, AccessMode::Normal, AccessMode::Bypass] {
            assert_eq!(AccessMode::parse(m.as_str()), Some(m));
        }
        assert_eq!(AccessMode::default(), AccessMode::Normal);
        assert_eq!(AccessMode::parse("yolo"), None);
        let spec = CommandSpec::new("claude").arg("-p").arg("--permission-mode").arg("bypassPermissions");
        let lv = GitLevels::defaults(WorkMode::Isolated);
        let out = apply_for(spec.clone(), Path::new("."), lv, PermissionMode::Auto, AccessMode::Bypass);
        assert_eq!(out.args, spec.args, "Bypass não recebe a política do Argus");
        let out = apply_for(spec.clone(), Path::new("."), lv, PermissionMode::Auto, AccessMode::Normal);
        // No Windows, com muitos comandos permitidos, a lista vai para um arquivo
        // de configuração (`--settings`) em vez da linha de comando. O que importa
        // é a política do Argus chegar à CLI.
        assert!(out.args.iter().any(|a| a == "--allowedTools" || a == "--settings"));
    }

    fn has(v: &[String], s: &str) -> bool {
        v.iter().any(|x| x == s)
    }

    #[test]
    fn defaults_by_mode() {
        assert_eq!(GitLevels::defaults(WorkMode::Isolated), GitLevels { local: true, remote: false, build: true });
        assert_eq!(GitLevels::defaults(WorkMode::Direct), GitLevels { local: false, remote: false, build: true });
    }

    /// Linha longa: as listas vão para um arquivo `--settings`; curta, fica igual.
    #[test]
    fn listas_longas_vao_para_arquivo_de_configuracao() {
        let pasta = std::env::temp_dir().join(format!("argus-perm-{}", std::process::id()));
        let curta = { let mut c = CommandSpec::new("claude"); c.args = vec!["-p".into(), "--allowedTools".into(), "Bash(ls:*)".into()]; c };
        assert_eq!(compactar(curta.clone(), Some(&pasta), LINHA_MAX).args, curta.args);

        let mut args = vec!["-p".to_string(), "--model".into(), "opus".into(), "--allowedTools".into()];
        args.extend((0..2000).map(|i| format!("Bash(cmd{i}:*)")));
        args.extend(["--disallowedTools".to_string(), "Bash(sudo:*)".into(), "--verbose".into()]);
        let longa = { let mut c = CommandSpec::new("/usr/bin/claude"); c.args = args; c };
        let c = compactar(longa, Some(&pasta), LINHA_MAX);
        assert!(!c.args.iter().any(|a| a.starts_with("Bash(")), "{:?}", &c.args[..6]);
        assert!(c.args.windows(2).any(|w| w[0] == "--model" && w[1] == "opus"));
        assert!(c.args.iter().any(|a| a == "--verbose"));
        let i = c.args.iter().position(|a| a == "--settings").unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&c.args[i + 1]).unwrap()).unwrap();
        assert_eq!(v["permissions"]["allow"].as_array().unwrap().len(), 2000);
        assert_eq!(v["permissions"]["deny"][0], "Bash(sudo:*)");
        let _ = std::fs::remove_dir_all(&pasta);
    }

    /// Consultas do sistema entram no Planejar (chat geral), sem `find`,
    /// instalação nem web.
    #[test]
    fn consultas_do_sistema_em_qualquer_modo() {
        let linux = system_read_tools_for(false);
        for ok in ["Bash(lsblk:*)", "Bash(flatpak list:*)", "Bash(findmnt:*)", "Bash(pacman -Q:*)", "Bash(systemctl status:*)"] {
            assert!(linux.iter().any(|x| x == ok), "{ok}");
        }
        for no in ["find:", "install", "WebFetch", "WebSearch", "Bash(*)"] {
            assert!(!linux.iter().any(|x| x.contains(no)), "{no} não devia estar: {linux:?}");
        }
        let win = system_read_tools_for(true);
        assert!(win.iter().any(|x| x == "PowerShell(Get-Process:*)"));
        assert!(!win.iter().any(|x| x.contains("systemctl")));
        let plan = plan_args();
        let fim = plan.iter().position(|a| a == "--disallowedTools").unwrap();
        assert!(plan[..fim].iter().any(|a| a == "Bash(lsblk:*)" || a == "PowerShell(Get-Process:*)"));
    }

    /// Sem nível nenhum (o padrão de "Direto na pasta"): leitura e inspeção, nada que altere.
    #[test]
    fn read_only_set() {
        let t = allowed_tools(&[], GitLevels { local: false, remote: false, build: true });
        for ok in [
            "Bash(git status:*)",
            "Bash(git log:*)",
            "Bash(git diff:*)",
            "Bash(git branch)",
            "Bash(git remote -v)",
            "Bash(git stash list:*)",
            "Bash(ls:*)",
            "Bash(pwd)",
            // Procurar é inspeção: sem isto o agente não acha texto no projeto.
            "Bash(grep:*)",
            "Bash(rg:*)",
            "PowerShell(git status:*)",
            "PowerShell(Get-ChildItem:*)",
            "PowerShell(Select-String:*)",
        ] {
            assert!(has(&t, ok), "{ok}");
        }
        for no in ["git add", "git commit", "git push", "git pull", "git reset", "git clean", "git branch:*", "git stash:*", "Bash(*)", "Bash(git:*)", "Bash(git *)"] {
            assert!(!t.iter().any(|x| x.contains(no)), "{no} não devia estar liberado: {t:?}");
        }
        assert!(!t.iter().any(|x| x == "Bash" || x == "PowerShell"), "nunca o shell genérico");
        assert!(disallowed_tools(&[], GitLevels { local: false, remote: false, build: true }).is_empty());
    }

    /// "Git local" (padrão da cópia isolada): altera o repositório, sem rede.
    #[test]
    fn local_level() {
        let t = allowed_tools(&[], GitLevels::defaults(WorkMode::Isolated));
        for ok in ["Bash(git add:*)", "Bash(git commit:*)", "Bash(git checkout:*)", "Bash(git stash:*)", "Bash(git tag:*)", "PowerShell(git commit:*)"] {
            assert!(has(&t, ok), "{ok}");
        }
        for no in ["git push", "git pull", "git fetch", "git clone", "git reset", "git clean"] {
            assert!(!t.iter().any(|x| x.contains(no)), "{no}");
        }
    }

    /// "Git remoto": push/pull/fetch/clone, com o push forçado negado.
    #[test]
    fn remote_level_keeps_force_push_denied() {
        let lv = GitLevels { local: false, remote: true, build: true };
        let t = allowed_tools(&[], lv);
        assert!(has(&t, "Bash(git push:*)") && has(&t, "Bash(git fetch:*)") && has(&t, "PowerShell(git pull:*)"));
        assert!(!t.iter().any(|x| x.contains("git commit")));
        let d = disallowed_tools(&[], lv);
        assert!(has(&d, "Bash(git push --force:*)") && has(&d, "Bash(git push -f:*)") && has(&d, "PowerShell(git push --force:*)"));
        let a = args(&[], lv);
        assert_eq!(a[0], "--allowedTools");
        let cut = a.iter().position(|x| x == "--disallowedTools").unwrap();
        assert!(a[..cut].iter().any(|x| x == "Bash(git push:*)") && a[cut..].iter().any(|x| x == "Bash(git push --force:*)"));
        // Quem liberou o push forçado na lista do projeto, de propósito, não é contrariado.
        assert!(disallowed_tools(&["git push --force:*".into()], lv).is_empty());
    }

    /// "Compilar e testar" (ligado por padrão): build, testes e tipos passam;
    /// instalar dependência e publicar, não.
    #[test]
    fn build_level() {
        let on = allowed_tools(&[], GitLevels { local: false, remote: false, build: true });
        for ok in [
            "Bash(npm run:*)",
            "Bash(cargo test:*)",
            "Bash(npx tsc:*)",
            "Bash(pytest:*)",
            "PowerShell(npm run:*)",
            // Atalho do pnpm/yarn (o jeito que o agente escreve) e o node de script.
            "Bash(pnpm build:*)",
            "Bash(pnpm test:*)",
            "Bash(yarn build:*)",
            "Bash(corepack pnpm:*)",
            "Bash(node:*)",
            "PowerShell(pnpm build:*)",
        ] {
            assert!(has(&on, ok), "{ok}");
        }
        for no in ["npm install", "npm publish", "cargo publish", "pip install", "pnpm install", "pnpm add"] {
            assert!(!on.iter().any(|x| x.contains(no)), "{no} não devia entrar: {on:?}");
        }
        let off = allowed_tools(&[], GitLevels { local: false, remote: false, build: false });
        assert!(!off.iter().any(|x| x.contains("npm run") || x.contains("cargo test")));
        // O padrão de qualquer modo de trabalho já vem com o nível ligado.
        assert!(GitLevels::defaults(WorkMode::Direct).build && GitLevels::defaults(WorkMode::Isolated).build);
    }

    /// A lista do projeto soma ao padrão, sem repetir.
    #[test]
    fn project_list_is_added() {
        let cmds = vec!["npm run dev:*".to_string(), " ".to_string(), "Read(//c/dados/**)".to_string(), "git status:*".to_string()];
        let t = allowed_tools(&cmds, GitLevels { local: false, remote: false, build: true });
        assert!(has(&t, "Bash(npm run dev:*)") && has(&t, "Read(//c/dados/**)"));
        assert_eq!(t.iter().filter(|x| *x == "Bash(git status:*)").count(), 1);
        assert!(!args(&cmds, GitLevels { local: false, remote: false, build: true }).contains(&"--disallowedTools".to_string()));
    }

    #[test]
    fn only_claude_gets_the_arguments() {
        let dir = Path::new("projeto-que-nao-existe");
        let lv = GitLevels::defaults(WorkMode::Direct);
        let r = PermissionMode::Restricted;
        let c = apply(CommandSpec::new("claude").arg("-p"), dir, lv, r);
        assert_eq!(c.args[1], "--allowedTools");
        assert!(c.args.contains(&"Bash(git status:*)".to_string()));
        let o = apply(CommandSpec::new("opencode").arg("run"), dir, lv, r);
        assert_eq!(o.args, ["run"]);
        assert!(o.env.is_empty()); // regras V2 vão na sessão, não no env do processo
        let g = CommandSpec::new("gemini").arg("--approval-mode").arg("auto_edit");
        assert_eq!(apply(g, dir, lv, r).args, ["--approval-mode", "auto_edit"]);
    }

    fn sp(p: &str, a: &[&str]) -> CommandSpec {
        let mut s = CommandSpec::new(p);
        s.args = a.iter().map(|x| x.to_string()).collect();
        s
    }

    #[test]
    fn auto_mode_per_cli() {
        let dir = Path::new("projeto-que-nao-existe");
        let lv = GitLevels::defaults(WorkMode::Direct);
        let a = PermissionMode::Auto;
        let c = apply(CommandSpec::new("claude").arg("-p").arg("--permission-mode").arg("acceptEdits"), dir, lv, a);
        assert_eq!(c.args[2], "auto");
        assert!(!c.args.iter().any(|x| x.contains("bypass") || x.contains("dangerously")));
        let cut = c.args.iter().position(|x| x == "--disallowedTools").unwrap();
        assert!(c.args[cut..].iter().any(|x| x == "Bash(git reset --hard:*)"));
        assert!(c.args[..cut].iter().any(|x| x == "Bash(git status:*)"));
        // Haiku: o classificador do `auto` não o atende; fica acceptEdits + shell liberado.
        let h = apply(CommandSpec::new("claude").arg("-p").arg("--model").arg("haiku").arg("--permission-mode").arg("acceptEdits"), dir, lv, a);
        assert_eq!(h.args[4], "acceptEdits");
        let i = h.args.iter().position(|x| x == "--allowedTools").unwrap();
        assert_eq!(&h.args[i + 1..i + 3], ["Bash", "PowerShell"]);
        assert!(h.args.iter().any(|x| x == "Bash(git reset --hard:*)"));
        let x = apply(sp("codex", &["exec", "--sandbox", "workspace-write", "-c", "approval_policy=never", "-"]), dir, lv, a);
        assert_eq!(x.args, ["exec", "--sandbox", "workspace-write", "-c", "approval_policy=never", "-c", "sandbox_workspace_write.network_access=true", "-"]);
        let g = apply(sp("gemini", &["--approval-mode", "auto_edit"]), dir, lv, a);
        assert_eq!(&g.args[..3], ["--approval-mode", "yolo", "--admin-policy"]);
        assert!(std::fs::read_to_string(&g.args[3]).unwrap().contains("decision = \"deny\""));
        let o = apply(CommandSpec::new("opencode").arg("run"), dir, lv, a);
        assert_eq!(o.args, ["run"]);
        assert!(o.env.is_empty());
    }

    /// As consultas que a conversa 64 viu negadas passam direto no Auto; o
    /// `find` que apaga ou executa continua negado; o Restrito não ganha nada.
    #[test]
    fn auto_libera_consultas_comuns_e_nega_find_que_apaga() {
        let dir = Path::new("projeto-que-nao-existe");
        let lv = GitLevels::defaults(WorkMode::Direct);
        let base = || CommandSpec::new("claude").arg("-p").arg("--permission-mode").arg("acceptEdits");
        let c = apply(base(), dir, lv, PermissionMode::Auto);
        let cut = c.args.iter().position(|x| x == "--disallowedTools").unwrap();
        let (allow, deny) = c.args.split_at(cut);
        for x in ["Bash(pacman -Q:*)", "Bash(gh run view:*)", "Bash(ps:*)", "Bash(find:*)", "Bash(sqlite3 -readonly:*)"] {
            assert!(allow.iter().any(|a| a == x), "faltou {x}");
        }
        let win = auto_read_tools_for(true);
        for x in ["PowerShell(Get-Process:*)", "PowerShell(ps:*)", "PowerShell(npm install:*)"] {
            assert!(win.iter().any(|a| a == x), "faltou no Windows {x}");
        }
        assert!(!win.iter().any(|a| a.contains("systemctl")), "consulta do Linux não vai para o Windows");
        let lin = auto_read_tools_for(false);
        assert!(lin.iter().any(|a| a == "Bash(systemctl status:*)") && !lin.iter().any(|a| a.starts_with("PowerShell(")));
        for x in ["Bash(find * -delete*)", "Bash(find * -exec*)", "PowerShell(find * -exec*)"] {
            assert!(deny.iter().any(|a| a == x), "faltou negar {x}");
        }
        // Nada que escreva ou execute código qualquer.
        for x in ["Bash(sed:*)", "Bash(awk:*)", "Bash(curl:*)", "Bash(python:*)", "Bash(fd:*)"] {
            assert!(!allow.iter().any(|a| a == x), "{x} não pode entrar");
        }
        // Web, instalação de dependências.
        for x in ["WebSearch", "WebFetch", "Bash(npm install:*)", "Bash(cargo add:*)", "Bash(pip install:*)"] {
            assert!(allow.iter().any(|a| a == x), "faltou {x}");
        }
        // `curl -I` é consulta do Linux (AUTO_READ_LINUX): no Windows não entra.
        #[cfg(unix)]
        assert!(allow.iter().any(|a| a == "Bash(curl -I:*)"), "faltou Bash(curl -I:*)");
        // Instalação do sistema (com sudo) e o que altera serviço continuam de fora.
        for x in ["Bash(sudo:*)", "Bash(pacman -S:*)", "Bash(apt install:*)", "Bash(systemctl start:*)", "Bash(systemctl:*)"] {
            assert!(!allow.iter().any(|a| a == x), "{x} não pode entrar");
        }
        let r = apply(base(), dir, lv, PermissionMode::Restricted);
        assert!(!r.args.iter().any(|a| a == "Bash(pacman -Q:*)" || a == "Bash(find:*)" || a == "WebSearch" || a == "Bash(npm install:*)"));
        // Toda entrada do Auto é uma regra bem formada (sem espaço sobrando).
        for windows in [true, false] {
            let t = auto_read_tools_for(windows);
            assert!(t.iter().all(|t| AUTO_TOOLS.contains(&t.as_str()) || (t.ends_with(')') && !t.contains("( ") && !t.contains(" )"))));
            // Sem entrada repetida.
            let mut u = t.clone();
            u.sort();
            u.dedup();
            assert_eq!(u.len(), t.len(), "entrada repetida no Auto (windows={windows})");
        }
        // No Windows a linha de comando inteira tem limite de 32.767 caracteres;
        // conta a linha deste sistema trocando a parte do Auto pela do Windows.
        let len = |v: &[String]| v.iter().map(|a| a.len() + 3).sum::<usize>();
        let total = len(&c.args) - len(&auto_read_tools()) + len(&auto_read_tools_for(true));
        eprintln!("linha do Auto no Windows: {total} caracteres");
        // O pedido vai pelo stdin; somam-se só o aviso de sistema, o modelo e as
        // pastas extras (poucos milhares). 26 mil deixa folga para eles.
        assert!(total < 26_000, "linha do Auto grande demais para o Windows: {total}");
    }

    /// Regras V2 gravadas na sessão do serviço compartilhado. Nunca `ask`: num
    /// `opencode run` não-interativo a CLI rejeita a si mesma.
    #[test]
    fn opencode_rules_v2_by_access_mode() {
        use super::{opencode_session_rules, AccessMode};
        let dir = Path::new("projeto-que-nao-existe");
        let lv = GitLevels::defaults(WorkMode::Direct);
        let rule = |action: &str, resource: &str, effect: &str| serde_json::json!({ "action": action, "resource": resource, "effect": effect });
        let has = |rules: &serde_json::Value, r: &serde_json::Value| rules.as_array().unwrap().iter().any(|x| x == r);

        // Auto: libera tudo, depois nega os nocivos e o fora da pasta.
        let auto = opencode_session_rules(dir, lv, PermissionMode::Auto, AccessMode::Normal);
        assert_eq!(auto[0], rule("*", "*", "allow"));
        assert!(has(&auto, &rule("shell", "rm -rf /*", "deny")));
        // `cd` e leitura fora da pasta passam no Auto (antes eram negados).
        assert!(!auto.to_string().contains("external_directory"));
        assert!(!auto.to_string().contains("\"ask\""));
        // Regras V2 viajam como argumento de `opencode api --data`; no Windows
        // um JSON grande estoura a linha de comando (issue vista em 24/11).
        assert!(auto.to_string().len() < 16_000);

        // Restrito: shell negado, padrões de leitura liberados depois.
        let r = opencode_session_rules(dir, lv, PermissionMode::Restricted, AccessMode::Normal);
        assert_eq!(r[0], rule("shell", "*", "deny"));
        assert!(has(&r, &rule("shell", "git status *", "allow")));
        assert!(has(&r, &rule("edit", "*", "allow")));
        assert!(has(&r, &rule("external_directory", "*", "deny")));
        // Os anexos do Argus e a pasta temporária continuam legíveis, depois da negação.
        let deny_at = r.as_array().unwrap().iter().position(|x| x == &rule("external_directory", "*", "deny")).unwrap();
        let tmp = format!("{}/*", std::env::temp_dir().to_string_lossy().replace('\\', "/").trim_end_matches('/'));
        let tmp_at = r.as_array().unwrap().iter().position(|x| x == &rule("external_directory", &tmp, "allow")).unwrap();
        assert!(tmp_at > deny_at, "a última regra que casa vence");

        // Bypass libera tudo; Planejar não grava regra (o agente `plan` da CLI já limita).
        let b = opencode_session_rules(dir, lv, PermissionMode::Auto, AccessMode::Bypass);
        assert_eq!(b, serde_json::json!([rule("*", "*", "allow")]));
        let p = opencode_session_rules(dir, lv, PermissionMode::Auto, AccessMode::Plan);
        assert_eq!(p, serde_json::json!([]));
        // No chat geral o `plan` lê fora da pasta (não escreve em lugar nenhum).
        let c = opencode_session_rules(&crate::chat_geral::dir(), lv, PermissionMode::Restricted, AccessMode::Plan);
        assert_eq!(c, serde_json::json!([rule("external_directory", "*", "allow")]));
    }

    #[test]
    fn pattern_for_a_denied_command() {
        assert_eq!(pattern_for_denied("Bash", " git push origin main ").as_deref(), Some("git push origin main"));
        assert_eq!(pattern_for_denied("PowerShell", "npm test").as_deref(), Some("PowerShell(npm test)"));
        assert_eq!(pattern_for_denied("Read", "x"), None);
        assert_eq!(pattern_for_denied("Bash", "a\nb"), None);
    }
}
