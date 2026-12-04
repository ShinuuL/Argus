//! Chat geral: conversa que não pertence a nenhum projeto.
//!
//! Serve para perguntas sobre a máquina, o sistema ou qualquer arquivo fora
//! dos projetos. A conversa roda numa pasta própria, `<pasta de dados>/chat`,
//! sempre em "Direto na pasta" (não é repositório git), e com a raiz do disco
//! liberada para leitura (`--add-dir` no claude, `--include-directories` no
//! gemini; o codex em `--sandbox read-only` já lê o disco todo).
//!
//! Ler o disco inteiro só é aceitável porque a conversa nunca escreve: o
//! orquestrador força o acesso "Planejar" em todo turno (`effective_access`),
//! qualquer que seja o acesso gravado na tarefa. Sem isso, o `acceptEdits` do
//! modo normal valeria para todo diretório liberado, isto é, o sistema inteiro.

use crate::permissions::AccessMode;
use std::path::{Path, PathBuf};

/// Nome da pasta do chat geral dentro da pasta de dados.
pub const DIR: &str = "chat";

/// Aviso de sistema do chat geral (texto fixo, para não regravar o cache).
pub const NOTE: &str = "Chat geral: esta conversa não pertence a nenhum projeto. Responda perguntas sobre o sistema, a máquina e \
qualquer arquivo do computador; a pasta de trabalho é só um lugar neutro, não um projeto. Você pode ler arquivos em qualquer pasta, \
mas não altere, crie nem apague nada: esta conversa é somente leitura. Se o pedido exigir mudança, diga o que fazer em passos curtos.";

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

/// Acesso que vale no turno: no chat geral, sempre Planejar (somente leitura).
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
    fn raiz_liberada_so_para_quem_le_sem_escrever() {
        assert_eq!(read_dirs("claude"), vec![system_root()]);
        assert_eq!(read_dirs("C:\\bin\\gemini.cmd"), vec![system_root()]);
        assert!(read_dirs("codex").is_empty());
        assert!(read_dirs("opencode").is_empty());
        assert!(system_root().is_absolute() || cfg!(windows));
    }
}
