//! Peso do contexto de um projeto: quantas regras, notas de memória,
//! skills e ferramentas MCP existem. Marca tudo como estimativa: são
//! contagens, não medidas de tokens.

use std::path::Path;

/// Arquivos de regra que costumam ficar na raiz do projeto.
const REGRAS: &[&str] = &["AGENTS.md", "CLAUDE.md", ".cursorrules"];

/// O peso de um projeto, por categoria.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PesoContexto {
    pub regras: usize,
    pub memoria: usize,
    pub skills: usize,
    pub mcp: usize,
}

impl PesoContexto {
    /// A interface marca tudo como estimativa.
    pub fn estimativa(&self) -> bool {
        true
    }
}

/// Conta o que o projeto traz: regras na raiz, nota de memória ligada a
/// ele, skills e servidores MCP no `.mcp.json`.
pub fn peso(raiz: &Path) -> PesoContexto {
    let mut regras = 0;
    for n in REGRAS {
        if raiz.join(n).is_file() {
            regras += 1;
        }
    }
    // A nota de memória do projeto: uma nota ligada conta como uma.
    let memoria = crate::memory::for_project(raiz).map(|( _, _)| 1).unwrap_or(0);
    // Só as skills do projeto: as da máquina são globais, não do projeto.
    let skills = crate::agentdefs::skills_dir(crate::agentdefs::Scope::Project, Some(raiz))
        .map(|dir| contar_skills(&dir))
        .unwrap_or(0);
    let mcp = mcp_do_json(raiz);
    PesoContexto { regras, memoria, skills, mcp }
}

/// Número de skills (pastas com `SKILL.md`) no diretório informado.
fn contar_skills(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries.flatten().filter(|e| e.path().join("SKILL.md").is_file()).count()
}

/// Número de servidores MCP declarados no `.mcp.json` da raiz.
fn mcp_do_json(raiz: &Path) -> usize {
    let Ok(texto) = std::fs::read_to_string(raiz.join(".mcp.json")) else {
        return 0;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&texto) else {
        return 0;
    };
    match v.get("mcpServers") {
        Some(serde_json::Value::Object(o)) => o.len(),
        Some(serde_json::Value::Array(a)) => a.len(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peso_do_projeto() {
        let dir = tempfile::tempdir().unwrap();
        let raiz = dir.path();
        std::fs::write(raiz.join("AGENTS.md"), "# Argus").unwrap();
        std::fs::write(raiz.join(".cursorrules"), "rules").unwrap();
        assert_eq!(peso(raiz), PesoContexto { regras: 2, memoria: 0, skills: 0, mcp: 0 });
        std::fs::write(raiz.join(".mcp.json"), "{\"mcpServers\":{\"um\":{},\"dois\":{}}}".to_string()).unwrap();
        assert_eq!(peso(raiz).mcp, 2);
    }
}
