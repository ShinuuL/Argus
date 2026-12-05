//! Chat geral: conversa que não pertence a nenhum projeto.
//!
//! Serve para perguntas sobre a máquina, o sistema ou qualquer arquivo fora
//! dos projetos. A conversa roda numa pasta própria, `<pasta de dados>/chat`,
//! sempre em "Direto na pasta" (não é repositório git), e com a raiz do disco
//! liberada para leitura (`--add-dir` no claude, `--include-directories` no
//! gemini; o codex em `--sandbox read-only` já lê o disco todo).
//!
//! O orquestrador força o acesso "Planejar" em todo turno (`effective_access`),
//! qualquer que seja o acesso gravado na tarefa. Sem isso, o `acceptEdits` do
//! modo normal valeria para todo diretório liberado, isto é, o sistema inteiro.
//!
//! No claude, o Planejar do chat geral é mais largo que o dos projetos
//! (`claude_args`, pedido do usuário em 05/12/2026): web, gravar arquivos só
//! dentro da pasta pessoal (fora das pastas de chaves, de configuração dos
//! agentes e de inicialização do shell), abrir arquivos e programas, avisos
//! na área de trabalho e parar processos e serviços do próprio usuário. Nada
//! com sudo: comando de administrador continua virando cartão para o usuário.
//! Codex, Gemini e OpenCode seguem só leitura.

use crate::permissions::AccessMode;
use std::path::{Path, PathBuf};

/// Nome da pasta do chat geral dentro da pasta de dados.
pub const DIR: &str = "chat";

/// Começo do aviso de sistema do chat geral, comum a todos os provedores.
#[cfg(test)]
const NOTE_BASE: &str = "Chat geral: esta conversa não pertence a nenhum projeto. Responda perguntas sobre o sistema, a máquina e \
qualquer arquivo do computador; a pasta de trabalho é só um lugar neutro, não um projeto. Você pode ler arquivos em qualquer pasta, \
e pesquisar e ler páginas na web quando a resposta depender de algo atual ou de documentação.";

/// Aviso do claude, que tem as permissões de [`claude_args`] (texto fixo,
/// para não regravar o cache).
pub const NOTE: &str = concat!(
    "Chat geral: esta conversa não pertence a nenhum projeto. Responda perguntas sobre o sistema, a máquina e ",
    "qualquer arquivo do computador; a pasta de trabalho é só um lugar neutro, não um projeto. Você pode ler arquivos em qualquer pasta, ",
    "e pesquisar e ler páginas na web quando a resposta depender de algo atual ou de documentação.",
    " Quando o pedido for para isso, você pode criar e editar arquivos dentro da pasta pessoal do usuário (fora de pastas de chaves, ",
    "de configuração de agentes e de inicialização do shell), abrir arquivos e programas, mandar avisos na área de trabalho e parar ",
    "processos ou serviços do próprio usuário. Fora da pasta pessoal, nada se altera; não apague arquivos sem o usuário pedir. ",
    "Comando que precisa de administrador você não roda: mostre-o para o usuário. Se uma ferramenta for negada, diga o que fazer em passos curtos."
);

/// Aviso dos outros provedores, que no chat geral continuam só leitura.
pub const NOTE_LEITURA: &str = concat!(
    "Chat geral: esta conversa não pertence a nenhum projeto. Responda perguntas sobre o sistema, a máquina e ",
    "qualquer arquivo do computador; a pasta de trabalho é só um lugar neutro, não um projeto. Você pode ler arquivos em qualquer pasta, ",
    "e pesquisar e ler páginas na web quando a resposta depender de algo atual ou de documentação.",
    " Não altere, crie nem apague nada: com este agente a conversa é somente leitura. Se o pedido exigir mudança, diga o que fazer em passos curtos."
);

/// Aviso do chat geral para o provedor (`claude`, `codex`...).
pub fn note_for(provider: &str) -> &'static str {
    if provider == "claude" {
        NOTE
    } else {
        NOTE_LEITURA
    }
}

/// Ferramentas que o chat geral soma ao Planejar no claude: busca e leitura
/// de página na web. Nenhuma das duas grava no disco.
pub const EXTRA_TOOLS: &[&str] = &["WebSearch", "WebFetch"];

/// Comandos de shell que o chat geral libera no claude fora do Windows: abrir
/// arquivo ou programa, aviso na área de trabalho, parar processo próprio
/// (sem root, o sistema recusa processo de outro usuário) e serviços `--user`.
pub const PC_LINUX: &[&str] = &[
    "xdg-open:*",
    "gio open:*",
    "gtk-launch:*",
    "flatpak run:*",
    "notify-send:*",
    "kill:*",
    "pkill:*",
    "killall:*",
    "systemctl --user start:*",
    "systemctl --user stop:*",
    "systemctl --user restart:*",
    "systemctl --user reload:*",
    "systemctl --user enable:*",
    "systemctl --user disable:*",
    "systemctl --user status:*",
    "systemctl --user daemon-reload:*",
];

/// O mesmo para o PowerShell do Windows. `Start-Process` fica de fora: aceita
/// `-Verb RunAs` e qualquer executável, o que vira shell genérico.
pub const PC_POWERSHELL: &[&str] = &[
    "Invoke-Item:*",
    "explorer:*",
    "explorer.exe:*",
    "Stop-Process:*",
    "Start-Service:*",
    "Stop-Service:*",
    "Restart-Service:*",
];

/// Pastas da pasta pessoal que o chat geral não grava mesmo podendo gravar no
/// resto dela: chaves, configuração dos agentes (de onde viriam permissões
/// mais largas) e o que roda sozinho ao abrir o shell ou a sessão.
pub const HOME_DENY: &[&str] = &[
    "~/.ssh/**",
    "~/.gnupg/**",
    "~/.claude/**",
    "~/.claude.json",
    "~/.codex/**",
    "~/.gemini/**",
    "~/.config/opencode/**",
    "~/.config/autostart/**",
    "~/.config/fish/**",
    "~/.bashrc",
    "~/.bash_profile",
    "~/.profile",
    "~/.zshrc",
    "~/.zprofile",
    "~/.config/argus/**",
    "~/.local/share/argus/**",
];

/// Argumentos de permissão do claude no chat geral (vão depois de
/// `--permission-mode default`; no `-p`, o que não está liberado é negado).
/// Escrita só pela regra `Edit(~/**)`, que vale para Write, Edit e
/// NotebookEdit; as pastas de [`HOME_DENY`] e a pasta de dados do Argus
/// ficam negadas, e negar vence liberar.
pub fn claude_args() -> Vec<String> {
    claude_args_for(cfg!(windows), crate::paths::data_dir().as_deref())
}

fn claude_args_for(windows: bool, data: Option<&Path>) -> Vec<String> {
    let mut v = vec!["--allowedTools".to_string()];
    v.extend(crate::permissions::plan_allowed());
    v.extend(EXTRA_TOOLS.iter().map(|t| t.to_string()));
    v.push("Edit(~/**)".into());
    if windows {
        v.extend(PC_POWERSHELL.iter().map(|p| format!("PowerShell({p})")));
    } else {
        v.extend(PC_LINUX.iter().map(|p| format!("Bash({p})")));
    }
    v.push("--disallowedTools".into());
    v.extend(HOME_DENY.iter().map(|p| format!("Edit({p})")));
    // A pasta de dados do Argus (banco, anexos, listas de permissão), onde quer
    // que ela esteja: `//` marca caminho absoluto nas regras do claude, que no
    // Windows escreve `C:\Users` como `/c/Users`.
    if let Some(d) = data {
        let d = d.to_string_lossy().replace('\\', "/");
        let d = d.trim_start_matches('/').trim_end_matches('/');
        let d = match d.as_bytes() {
            [l, b':', rest @ ..] if l.is_ascii_alphabetic() => {
                format!("{}{}", (*l as char).to_ascii_lowercase(), String::from_utf8_lossy(rest))
            }
            _ => d.to_string(),
        };
        v.push(format!("Edit(//{d}/**)"));
    }
    v
}

/// `<pasta de dados>/chat` (ou a pasta temporária, se não houver pasta pessoal).
pub fn dir() -> PathBuf {
    crate::paths::data_dir()
        .unwrap_or_else(|| std::env::temp_dir().join(crate::paths::dir_name()))
        .join(DIR)
}

/// Cria a pasta do chat geral se faltar e devolve o caminho.
pub fn ensure() -> std::io::Result<PathBuf> {
    let d = dir();
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

/// Forma comparável: barras iguais, sem barra final e, no Windows, sem caixa.
fn norm(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// `project` é a pasta do chat geral?
pub fn is(project: &Path) -> bool {
    is_in(&dir(), project)
}

fn is_in(chat: &Path, project: &Path) -> bool {
    norm(chat) == norm(project)
}

/// Acesso que vale no turno: no chat geral, sempre Planejar (o que ele libera
/// a mais no claude está em [`claude_args`]).
pub fn effective_access(project: &Path, access: AccessMode) -> AccessMode {
    if is(project) {
        AccessMode::Plan
    } else {
        access
    }
}

/// Raiz do sistema de arquivos liberada para leitura: `/` fora do Windows; no
/// Windows, a unidade do sistema (`%SystemDrive%`, normalmente `C:`).
pub fn system_root() -> PathBuf {
    if cfg!(windows) {
        let drive = std::env::var("SystemDrive").ok().filter(|d| d.len() == 2 && d.ends_with(':')).unwrap_or_else(|| "C:".into());
        PathBuf::from(format!("{drive}\\"))
    } else {
        PathBuf::from("/")
    }
}

/// Pastas a liberar para leitura no turno do chat geral, por programa. O codex
/// fica de fora: o `--add-dir` dele dá escrita, e o `read-only` já lê tudo.
pub fn read_dirs(program: &str) -> Vec<PathBuf> {
    // Nome do programa sem pasta nem extensão, com barra invertida ou `/` (o caminho
    // pode vir no formato do Windows mesmo nos testes do Linux).
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    match stem.as_str() {
        "claude" | "gemini" => vec![system_root()],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconhece_a_pasta_do_chat_geral() {
        let chat = Path::new("/dados/argus/chat");
        assert!(is_in(chat, Path::new("/dados/argus/chat/")));
        assert!(!is_in(chat, Path::new("/dados/argus/chat/sub")));
        assert!(!is_in(chat, Path::new("/projetos/argus")));
    }

    #[test]
    fn chat_geral_e_sempre_somente_leitura() {
        let chat = dir();
        for a in [AccessMode::Normal, AccessMode::Bypass, AccessMode::Plan] {
            assert_eq!(effective_access(&chat, a), AccessMode::Plan);
        }
        assert_eq!(effective_access(Path::new("/outro/projeto"), AccessMode::Bypass), AccessMode::Bypass);
    }

    #[test]
    fn claude_grava_so_na_pasta_pessoal() {
        let a = claude_args_for(false, Some(Path::new("/home/u/.local/share/argus")));
        let fim = a.iter().position(|x| x == "--disallowedTools").unwrap();
        let (allow, deny) = (&a[..fim], &a[fim..]);
        for t in ["WebSearch", "WebFetch", "Edit(~/**)", "Bash(xdg-open:*)", "Bash(notify-send:*)", "Bash(pkill:*)", "Bash(systemctl --user restart:*)"] {
            assert!(allow.iter().any(|x| x == t), "{t}");
        }
        // Nada de escrita sem caminho, nem sudo, nem systemctl do sistema.
        for t in ["Write", "Edit", "MultiEdit", "Bash(sudo:*)", "Bash(systemctl start:*)", "Bash(rm:*)"] {
            assert!(!allow.iter().any(|x| x == t), "{t}");
        }
        for t in ["Edit(~/.ssh/**)", "Edit(~/.claude/**)", "Edit(~/.bashrc)", "Edit(//home/u/.local/share/argus/**)"] {
            assert!(deny.iter().any(|x| x == t), "{t}");
        }
        // As escritas negadas sem caminho dos projetos não podem vir junto:
        // um `Write` negado venceria o `Edit(~/**)` liberado.
        assert!(!deny.iter().any(|x| x == "Write" || x == "Edit"));
    }

    #[test]
    fn aviso_por_provedor() {
        assert!(note_for("claude").starts_with(NOTE_BASE) && note_for("claude").contains("pasta pessoal"));
        assert!(note_for("codex").starts_with(NOTE_BASE) && note_for("codex").contains("somente leitura"));
    }

    #[test]
    fn claude_no_windows_usa_powershell() {
        let a = claude_args_for(true, Some(Path::new("C:\\Users\\u\\AppData\\Roaming\\argus")));
        assert!(a.iter().any(|x| x == "PowerShell(Stop-Process:*)"));
        assert!(!a.iter().any(|x| x.starts_with("PowerShell(Start-Process")));
        assert!(!a.iter().any(|x| x == "Bash(xdg-open:*)"));
        assert!(a.iter().any(|x| x == "Edit(//c/Users/u/AppData/Roaming/argus/**)"));
    }

    #[test]
    fn raiz_liberada_so_para_quem_le_sem_escrever() {
        assert_eq!(read_dirs("claude"), vec![system_root()]);
        assert_eq!(read_dirs("C:\\bin\\gemini.cmd"), vec![system_root()]);
        assert!(read_dirs("codex").is_empty());
        assert!(read_dirs("opencode").is_empty());
        assert!(system_root().is_absolute() || cfg!(windows));
    }
}
