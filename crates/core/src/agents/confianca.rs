//! Confiança de pasta do Claude Code (o "trust dialog" da CLI).
//!
//! Em pasta ainda não confiada, a CLI em modo `-p` não pergunta nada: ignora o
//! `permissions.allow` do `.claude/settings.json` e avisa no stderr para rodar
//! o modo interativo uma vez ou gravar `projects["<pasta>"].hasTrustDialogAccepted`
//! em `~/.claude.json`. O Argus mostra o pedido como a CLI e grava a resposta
//! nesse mesmo lugar. Só a chave da pasta muda; o resto do arquivo fica igual
//! (a ordem das chaves pode mudar: a própria CLI regrava o arquivo sempre).
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// `~/.claude.json`, ou `$CLAUDE_CONFIG_DIR/.claude.json` quando a variável existe.
pub fn config_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join(".claude.json"));
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".claude.json"))
}

/// Chave de `projects`: a CLI usa barras normais também no Windows.
fn chave(pasta: &str) -> String {
    pasta.trim().replace('\\', "/").trim_end_matches('/').to_string()
}

fn mesma(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// A pasta já foi confiada no arquivo de configuração dado.
pub fn confiada_em(arquivo: &Path, pasta: &str) -> bool {
    let Some(v) = std::fs::read_to_string(arquivo).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
        return false;
    };
    let alvo = chave(pasta);
    v["projects"].as_object().is_some_and(|p| {
        p.iter().any(|(k, cfg)| mesma(&chave(k), &alvo) && cfg["hasTrustDialogAccepted"].as_bool() == Some(true))
    })
}

/// Grava a confiança da pasta. Arquivo inexistente vira um novo só com ela;
/// arquivo ilegível não é tocado (sobrescrever apagaria login e projetos).
pub fn confiar_em(arquivo: &Path, pasta: &str) -> Result<(), String> {
    let mut raiz = match std::fs::read_to_string(arquivo) {
        Ok(s) => serde_json::from_str::<Value>(&s)
            .map_err(|e| format!("{} não é um JSON válido ({e}); nada foi gravado.", arquivo.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Object(Map::new()),
        Err(e) => return Err(format!("Não consegui ler {}: {e}", arquivo.display())),
    };
    let obj = raiz
        .as_object_mut()
        .ok_or_else(|| format!("{} não tem um objeto na raiz; nada foi gravado.", arquivo.display()))?;
    let projetos = obj.entry("projects").or_insert_with(|| Value::Object(Map::new()));
    let projetos = projetos
        .as_object_mut()
        .ok_or_else(|| "A chave \"projects\" não é um objeto; nada foi gravado.".to_string())?;
    let alvo = chave(pasta);
    // Reaproveita a chave existente da pasta (mesma grafia que a CLI gravou).
    let nome = projetos.keys().find(|k| mesma(&chave(k), &alvo)).cloned().unwrap_or(alvo);
    let proj = projetos.entry(nome).or_insert_with(|| Value::Object(Map::new()));
    let proj = proj
        .as_object_mut()
        .ok_or_else(|| "A configuração da pasta não é um objeto; nada foi gravado.".to_string())?;
    proj.insert("hasTrustDialogAccepted".into(), Value::Bool(true));

    let texto = serde_json::to_string_pretty(&raiz).map_err(|e| e.to_string())?;
    // Grava ao lado e troca de nome: um processo da CLI lendo no meio não vê o arquivo pela metade.
    let tmp = arquivo.with_extension("json.argus-tmp");
    gravar_restrito(&tmp, &texto, arquivo).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Não consegui gravar {}: {e}", tmp.display())
    })?;
    std::fs::rename(&tmp, arquivo).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Não consegui substituir {}: {e}", arquivo.display())
    })
}

/// Grava o temporário já com as permissões do original (ou só do dono, se o
/// original não existe). O arquivo guarda dados da conta: com o umask padrão o
/// `rename` deixaria um `600` virar `644`, legível por outros usuários.
fn gravar_restrito(tmp: &Path, texto: &str, original: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut op = std::fs::OpenOptions::new();
    op.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let modo = std::fs::metadata(original).map(|m| m.permissions().mode() & 0o777).unwrap_or(0o600);
        op.mode(modo);
        let mut f = op.open(tmp)?;
        // O `mode` do open passa pelo umask e não vale se o arquivo já existia.
        f.set_permissions(std::fs::Permissions::from_mode(modo))?;
        f.write_all(texto.as_bytes())?;
        return f.sync_all();
    }
    #[cfg(not(unix))]
    {
        let _ = original;
        let mut f = op.open(tmp)?;
        f.write_all(texto.as_bytes())?;
        f.sync_all()
    }
}

/// Extrai a pasta do aviso da CLI (`projects["<pasta>"].hasTrustDialogAccepted`).
pub fn pasta_do_aviso(texto: &str) -> Option<String> {
    if !texto.contains("has not been trusted") {
        return None;
    }
    let ini = texto.find("projects[\"")? + "projects[\"".len();
    let fim = texto[ini..].find("\"]")?;
    let pasta = &texto[ini..ini + fim];
    (!pasta.is_empty()).then(|| pasta.to_string())
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Pasta temporária que some no fim do teste (o guarda vem junto).
    fn tmp(nome: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::Builder::new().prefix(&format!("argus-confianca-{nome}-")).tempdir().unwrap();
        let f = dir.path().join(".claude.json");
        (dir, f)
    }

    #[test]
    fn le_a_pasta_do_aviso_da_cli() {
        let aviso = "Ignoring 2 permissions.allow entries from .claude/settings.json: this workspace has not been trusted. Run Claude Code interactively here once and accept the trust dialog, or set projects[\"D:/DEV/Dev/Mastersys/mini-erp\"].hasTrustDialogAccepted: true in C:\\Users\\X\\.claude.json.";
        assert_eq!(pasta_do_aviso(aviso).as_deref(), Some("D:/DEV/Dev/Mastersys/mini-erp"));
        assert_eq!(pasta_do_aviso("outra coisa"), None);
    }

    #[test]
    fn confia_preservando_o_resto_do_arquivo() {
        let (_d, f) = tmp("preserva");
        std::fs::write(&f, r#"{"oauthAccount":{"x":1},"projects":{"/home/u/p":{"allowedTools":["Bash"]}}}"#).unwrap();
        assert!(!confiada_em(&f, "/home/u/p"));
        confiar_em(&f, "/home/u/p/").unwrap();
        assert!(confiada_em(&f, "/home/u/p"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["oauthAccount"]["x"], 1);
        assert_eq!(v["projects"]["/home/u/p"]["allowedTools"][0], "Bash");
    }

    #[cfg(unix)]
    #[test]
    fn mantem_o_arquivo_restrito_ao_dono() {
        use std::os::unix::fs::PermissionsExt;
        let modo = |f: &Path| std::fs::metadata(f).unwrap().permissions().mode() & 0o777;
        let (_d, f) = tmp("restrito");
        std::fs::write(&f, r#"{"projects":{}}"#).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        confiar_em(&f, "/home/u/p").unwrap();
        assert_eq!(modo(&f), 0o600);
        let (_d2, novo) = tmp("restrito-novo");
        confiar_em(&novo, "/home/u/p").unwrap();
        assert_eq!(modo(&novo), 0o600);
    }

    #[test]
    fn arquivo_inexistente_vira_novo_e_invalido_nao_e_tocado() {
        let (_d, f) = tmp("novo");
        confiar_em(&f, "C:\\proj").unwrap();
        assert!(confiada_em(&f, "C:/proj"));
        std::fs::write(&f, "{ quebrado").unwrap();
        assert!(confiar_em(&f, "C:/proj").is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ quebrado");
    }
}
