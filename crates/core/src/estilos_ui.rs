//! Skill `estilos-ui`, embutida no executável e instalada nas pastas de skills
//! das CLIs (`assets/skills/estilos-ui/`).
//!
//! Ela leva aos agentes o catálogo de estilos de <https://www.uistyleguide.com/>
//! e o roteiro "perguntar o estilo, mostrar mockup, validar, implementar". Os
//! mockups vão para `.argus/mockups/` do projeto, que a aba Prévia mostra
//! (`crate::previa::mockups`).
//!
//! A instalação é conservadora:
//! - só grava onde a pasta da CLI já existe (`~/.claude`, `~/.agents`): não
//!   cria pasta de ferramenta que o usuário não usa;
//! - só sobrescreve arquivo que tem a marca do Argus na primeira linha depois
//!   do cabeçalho. Quem apagou a marca para editar fica com a própria versão.

use std::path::{Path, PathBuf};

pub const NOME: &str = "estilos-ui";
pub const SKILL: &str = include_str!("../assets/skills/estilos-ui/SKILL.md");
pub const CATALOGO: &str = include_str!("../assets/skills/estilos-ui/catalogo.md");
const MARCA: &str = "<!-- argus-estilos-ui";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instalacao {
    Instalada,
    Atualizada,
    EmDia,
    /// Existe uma `estilos-ui` sem a marca do Argus: é do usuário, não mexe.
    DoUsuario,
}

/// Instala ou atualiza a skill em `<skills>/estilos-ui/`.
pub fn instalar_em(skills: &Path) -> std::io::Result<Instalacao> {
    let dir = skills.join(NOME);
    let skill = dir.join("SKILL.md");
    let catalogo = dir.join("catalogo.md");
    let atual = std::fs::read_to_string(&skill).ok();
    let estado = match atual.as_deref() {
        None => Instalacao::Instalada,
        Some(t) if !t.contains(MARCA) => return Ok(Instalacao::DoUsuario),
        Some(t) if t == SKILL && std::fs::read_to_string(&catalogo).ok().as_deref() == Some(CATALOGO) => {
            return Ok(Instalacao::EmDia)
        }
        Some(_) => Instalacao::Atualizada,
    };
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&skill, SKILL)?;
    std::fs::write(&catalogo, CATALOGO)?;
    Ok(estado)
}

/// Pastas de skills onde instalar: Claude Code (lida também pelo OpenCode) e a
/// pasta comum de agentes. Só as que já têm a pasta da ferramenta.
fn destinos(home: &Path) -> Vec<PathBuf> {
    [".claude", ".agents"]
        .iter()
        .map(|d| home.join(d))
        .filter(|d| d.is_dir())
        .map(|d| d.join("skills"))
        .collect()
}

/// Instala nas pastas existentes e devolve o resultado de cada uma (para log).
pub fn instalar() -> Vec<(PathBuf, Result<Instalacao, String>)> {
    let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) else {
        return Vec::new();
    };
    destinos(&home)
        .into_iter()
        .map(|d| {
            let r = instalar_em(&d).map_err(|e| e.to_string());
            (d, r)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pasta(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("argus-estilos-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn instala_atualiza_e_respeita_a_versao_do_usuario() {
        let d = pasta("ciclo");
        assert_eq!(instalar_em(&d).unwrap(), Instalacao::Instalada);
        assert_eq!(instalar_em(&d).unwrap(), Instalacao::EmDia);
        // Versão antiga do Argus (com a marca) é atualizada.
        std::fs::write(d.join(NOME).join("SKILL.md"), format!("{MARCA} v0 -->\nvelho")).unwrap();
        assert_eq!(instalar_em(&d).unwrap(), Instalacao::Atualizada);
        assert_eq!(std::fs::read_to_string(d.join(NOME).join("SKILL.md")).unwrap(), SKILL);
        // Sem a marca, é do usuário: nada muda.
        std::fs::write(d.join(NOME).join("SKILL.md"), "minha versão").unwrap();
        assert_eq!(instalar_em(&d).unwrap(), Instalacao::DoUsuario);
        assert_eq!(std::fs::read_to_string(d.join(NOME).join("SKILL.md")).unwrap(), "minha versão");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn so_instala_onde_a_ferramenta_existe() {
        let home = pasta("home");
        assert!(destinos(&home).is_empty());
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        assert_eq!(destinos(&home), vec![home.join(".claude").join("skills")]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn skill_tem_cabecalho_marca_e_catalogo_completo() {
        assert!(SKILL.starts_with("---\nname: estilos-ui\ndescription: "));
        assert!(SKILL.contains(MARCA));
        assert!(SKILL.contains(".argus/mockups/"));
        // O índice de fontes de elementos acompanha o catálogo.
        for fonte in ["polyhaven.com", "svgrepo.com", "kenney.nl", "pvfx-foundry", "unsplash.com", "pexels.com", "recursos.design", "Awesome-Design-Tools"] {
            assert!(CATALOGO.contains(fonte), "fonte de elemento sumiu do catálogo: {fonte}");
        }
        // 67 estilos: uma linha de tabela por slug (cabeçalho e régua não contam).
        let linhas = CATALOGO.lines().filter(|l| l.starts_with("| ") && !l.starts_with("| slug")).count();
        assert_eq!(linhas, 67);
    }
}
