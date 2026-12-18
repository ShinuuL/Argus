//! Scripts de desenvolvimento embutidos no executável e instalados em
//! `<dados>/scripts/`, para uma instalação sem o repositório ainda ter as
//! consultas: trilha do banco, pendências, logs, mapa de qualidade, diff da
//! caracterização, resumo git, gates, leitor da memória e validador da skill.
//!
//! Mesma regra da skill `estilos-ui`: grava só o que mudou, e a pasta é do app
//! (uma cópia editada ali é refeita no próximo boot; o original é o do repo).

use std::path::{Path, PathBuf};

/// Os scripts embutidos: nome do arquivo e conteúdo. Mantenha junto o
/// `argus_comum.py`, de que os `.py` dependem.
pub const SCRIPTS: &[(&str, &str)] = &[
    ("LEIA.md", LEIA),
    ("argus_comum.py", include_str!("../../../scripts/argus_comum.py")),
    ("gates.py", include_str!("../../../scripts/gates.py")),
    ("pendencias.py", include_str!("../../../scripts/pendencias.py")),
    ("trilha.py", include_str!("../../../scripts/trilha.py")),
    ("conversas.py", include_str!("../../../scripts/conversas.py")),
    ("logs_resumo.py", include_str!("../../../scripts/logs_resumo.py")),
    ("mapa_consultar.py", include_str!("../../../scripts/mapa_consultar.py")),
    ("caracterizacao_diff.py", include_str!("../../../scripts/caracterizacao_diff.py")),
    ("git_resumo.py", include_str!("../../../scripts/git_resumo.py")),
    ("memoria-indice.mjs", include_str!("../../../scripts/memoria-indice.mjs")),
    ("validar-estilos-ui.py", include_str!("../../../scripts/validar-estilos-ui.py")),
];

const LEIA: &str = "\
# Scripts do Argus

Cópia dos scripts de desenvolvimento do Argus, instalada pelo app. São de
consulta: o banco abre em `query_only` e nada é gravado por eles.
Requisitos: Python 3.10+ para os `.py` e Node 20+ para o `memoria-indice.mjs`.

- `trilha.py`: panorama do `argus.db`; `--tarefa`, `--erros`, `--tabelas`, `--sql`.
- `conversas.py`: busca um assunto no histórico de conversas.
- `pendencias.py`: lista os checkboxes de `PENDENCIAS.md`/`PROXIMOS_PASSOS.md`.
- `logs_resumo.py`: agrega os logs por provedor, tipo e latência.
- `mapa_consultar.py`: consulta o JSON do mapa de qualidade (`--mapa`).
- `caracterizacao_diff.py`: diff do `esperado.txt` x `atual.txt`.
- `git_resumo.py`: estado de vários repositórios de uma pasta.
- `gates.py`: roda os gates do projeto (precisa do repositório e das ferramentas).
- `memoria-indice.mjs`: índice da memória; `--nota`, `--conferir`, `--corrigir`.
- `validar-estilos-ui.py`: valida a skill `estilos-ui` e as páginas do catálogo.
- `argus_comum.py`: ajuda importada pelos `.py` acima (mantenha junto).

O app regrava esta pasta quando o conteúdo muda; edite no repositório, não aqui.
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instalacao {
    Instalada,
    Atualizada,
    EmDia,
}

/// Instala ou atualiza os scripts em `pasta` (cria se não existir).
pub fn instalar_em(pasta: &Path) -> std::io::Result<Instalacao> {
    std::fs::create_dir_all(pasta)?;
    let (mut novos, mut mudados) = (0, 0);
    for &(nome, conteudo) in SCRIPTS {
        let p = pasta.join(nome);
        match std::fs::read_to_string(&p) {
            Ok(atual) if atual.as_str() == conteudo => continue,
            Ok(_) => mudados += 1,
            Err(_) => novos += 1,
        }
        std::fs::write(&p, conteudo)?;
        #[cfg(unix)]
        if nome.ends_with(".py") || nome.ends_with(".mjs") {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
        }
    }
    Ok(match (novos, mudados) {
        (0, 0) => Instalacao::EmDia,
        (0, _) => Instalacao::Atualizada,
        _ => Instalacao::Instalada,
    })
}

/// Instala em `<pasta de dados do Argus>/scripts`, quando há pasta de dados.
pub fn instalar() -> Option<(PathBuf, std::io::Result<Instalacao>)> {
    let pasta = crate::paths::data_dir()?.join("scripts");
    Some((pasta.clone(), instalar_em(&pasta)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instala_atualiza_e_fica_em_dia() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        assert_eq!(instalar_em(p).unwrap(), Instalacao::Instalada);
        assert_eq!(instalar_em(p).unwrap(), Instalacao::EmDia);
        assert!(p.join("trilha.py").is_file() && p.join("memoria-indice.mjs").is_file() && p.join("LEIA.md").is_file());
        // Cópia editada é refeita: a pasta é do app.
        std::fs::write(p.join("trilha.py"), "velho").unwrap();
        assert_eq!(instalar_em(p).unwrap(), Instalacao::Atualizada);
        assert_eq!(std::fs::read_to_string(p.join("trilha.py")).unwrap(), SCRIPTS.iter().find(|(n, _)| *n == "trilha.py").unwrap().1);
    }

    /// O embutido é o mesmo arquivo do repositório: script novo ou editado
    /// entra no app sem virar uma cópia velha.
    #[test]
    fn embutido_bate_com_o_repositorio() {
        let pasta = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts");
        for &(nome, conteudo) in SCRIPTS.iter().filter(|(n, _)| *n != "LEIA.md") {
            let repo = std::fs::read_to_string(pasta.join(nome)).unwrap();
            assert_eq!(repo.replace("\r\n", "\n"), conteudo.replace("\r\n", "\n"), "{nome} difere do repositório");
        }
    }
}
