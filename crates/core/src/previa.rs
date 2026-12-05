//! Plugin Vite do modo "Apontar" na aba Prévia (`assets/preview/argus-apontar.mjs`).
//!
//! O `iframe` da Prévia é de outra origem: o Argus não lê o DOM do app do
//! usuário. Quem lê é um plugin de desenvolvimento rodando **dentro** do app,
//! que conversa com a aba por `postMessage`. Este módulo só põe o arquivo no
//! projeto e diz se o `vite.config` já o liga.
//!
//! O Argus **não edita o `vite.config`** do usuário: o arquivo de configuração
//! é código dele, com formatos demais para uma edição automática segura. A
//! tela mostra as duas linhas a acrescentar.
//!
//! A mesma aba mostra os **mockups** que um agente grava em `.argus/mockups/`
//! (skill `estilos-ui`): HTML de arquivo único, exibido num `iframe` com
//! `srcdoc` e `sandbox` sem `allow-same-origin`, isto é, numa origem opaca que
//! não alcança o Tauri. Não precisa de servidor no ar.

use serde::Serialize;
use std::path::{Path, PathBuf};

/// O plugin, embutido no executável.
pub const PLUGIN: &str = include_str!("../assets/preview/argus-apontar.mjs");

/// Onde o plugin fica no projeto, relativo à raiz.
pub const DESTINO: &str = ".argus/argus-apontar.mjs";

/// Nomes de configuração do Vite, na ordem em que o próprio Vite procura.
const CONFIGS: [&str; 6] = ["vite.config.js", "vite.config.mjs", "vite.config.ts", "vite.config.cjs", "vite.config.mts", "vite.config.cts"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EstadoPlugin {
    /// `.argus/argus-apontar.mjs` existe.
    pub instalado: bool,
    /// O arquivo é igual ao desta versão do Argus.
    pub atualizado: bool,
    /// Arquivo de configuração do Vite encontrado, relativo ao projeto.
    pub config: Option<String>,
    /// A configuração menciona o plugin (importa e, presumivelmente, usa).
    pub ligado: bool,
    /// Linhas a acrescentar no `vite.config`.
    pub trecho: String,
}

/// Linhas que ligam o plugin, para a tela mostrar e copiar.
pub fn trecho() -> String {
    format!("import argusApontar from \"./{DESTINO}\";\n\n// em plugins:\nargusApontar(),")
}

fn config_de(project: &Path) -> Option<PathBuf> {
    CONFIGS.iter().map(|n| project.join(n)).find(|p| p.is_file())
}

pub fn estado(project: &Path) -> EstadoPlugin {
    let arquivo = project.join(DESTINO);
    let atual = std::fs::read_to_string(&arquivo).ok();
    let config = config_de(project);
    let ligado = config
        .as_ref()
        .and_then(|c| std::fs::read_to_string(c).ok())
        .is_some_and(|t| t.contains("argus-apontar"));
    EstadoPlugin {
        instalado: atual.is_some(),
        atualizado: atual.as_deref() == Some(PLUGIN),
        config: config.and_then(|c| c.file_name().map(|n| n.to_string_lossy().into_owned())),
        ligado,
        trecho: trecho(),
    }
}

/// Grava (ou atualiza) o plugin em `.argus/` do projeto. Não toca em mais nada.
pub fn instalar(project: &Path) -> std::io::Result<PathBuf> {
    if !project.is_dir() {
        return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "pasta do projeto não encontrada"));
    }
    let destino = project.join(DESTINO);
    if std::fs::read_to_string(&destino).ok().as_deref() != Some(PLUGIN) {
        if let Some(pai) = destino.parent() {
            std::fs::create_dir_all(pai)?;
        }
        std::fs::write(&destino, PLUGIN)?;
    }
    Ok(destino)
}

/// Pasta dos mockups no projeto, relativa à raiz.
pub const MOCKUPS: &str = ".argus/mockups";
/// Teto de um mockup: é uma tela de exemplo, não um app inteiro.
const MOCKUP_MAX: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mockup {
    /// Nome do arquivo (`tela-inicial.html`).
    pub nome: String,
    /// Última modificação, em milissegundos desde 1970 (a aba recarrega quando muda).
    pub alterado: u64,
    pub bytes: u64,
}

fn nome_de_mockup_valido(nome: &str) -> bool {
    !nome.is_empty()
        && nome.len() <= 120
        && nome.ends_with(".html")
        && !nome.starts_with('.')
        && !nome.contains(['/', '\\', ':'])
        && !nome.contains("..")
}

/// Mockups do projeto, do mais recente para o mais antigo.
pub fn mockups(project: &Path) -> Vec<Mockup> {
    let Ok(dir) = std::fs::read_dir(project.join(MOCKUPS)) else { return Vec::new() };
    let mut lista: Vec<Mockup> = dir
        .flatten()
        .filter_map(|e| {
            let nome = e.file_name().to_string_lossy().into_owned();
            let meta = e.metadata().ok()?;
            if !meta.is_file() || !nome_de_mockup_valido(&nome) {
                return None;
            }
            let alterado = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            Some(Mockup { nome, alterado, bytes: meta.len() })
        })
        .collect();
    lista.sort_by(|a, b| b.alterado.cmp(&a.alterado).then_with(|| a.nome.cmp(&b.nome)));
    lista.truncate(60);
    lista
}

/// Conteúdo de um mockup. Só nome simples dentro de `.argus/mockups/`.
pub fn ler_mockup(project: &Path, nome: &str) -> Result<String, String> {
    if !nome_de_mockup_valido(nome) {
        return Err("nome de mockup inválido".into());
    }
    let caminho = project.join(MOCKUPS).join(nome);
    let meta = std::fs::metadata(&caminho).map_err(|_| format!("mockup não encontrado: {nome}"))?;
    if meta.len() > MOCKUP_MAX {
        return Err(format!("o mockup {nome} passa de 2 MB; deixe imagens fora ou reduza o arquivo"));
    }
    std::fs::read_to_string(&caminho).map_err(|e| format!("não consegui ler {nome}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pasta(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("argus-previa-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn instala_e_reconhece_o_config() {
        let d = pasta("instala");
        let e = estado(&d);
        assert!(!e.instalado && !e.ligado && e.config.is_none());

        instalar(&d).unwrap();
        std::fs::write(d.join("vite.config.ts"), "export default {}").unwrap();
        let e = estado(&d);
        assert!(e.instalado && e.atualizado && !e.ligado);
        assert_eq!(e.config.as_deref(), Some("vite.config.ts"));

        std::fs::write(d.join("vite.config.ts"), format!("{}\nexport default {{ plugins: [argusApontar()] }}", trecho())).unwrap();
        assert!(estado(&d).ligado);

        // Arquivo antigo é reconhecido como desatualizado e regravado.
        std::fs::write(d.join(DESTINO), "velho").unwrap();
        assert!(!estado(&d).atualizado);
        instalar(&d).unwrap();
        assert!(estado(&d).atualizado);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn pasta_inexistente_falha() {
        assert!(instalar(Path::new("/caminho/que/nao/existe/argus")).is_err());
    }

    #[test]
    fn plugin_so_age_em_dev() {
        assert!(PLUGIN.contains("apply: \"serve\""));
        assert!(PLUGIN.contains("e.source !== window.parent"), "o cliente só aceita ordem da janela-mãe");
    }
    #[test]
    fn lista_e_le_mockups_sem_sair_da_pasta() {
        let d = pasta("mockups");
        assert!(mockups(&d).is_empty());
        let m = d.join(MOCKUPS);
        std::fs::create_dir_all(&m).unwrap();
        std::fs::write(m.join("a.html"), "<p>a</p>").unwrap();
        std::fs::write(m.join("notas.txt"), "x").unwrap();
        std::fs::write(m.join(".oculto.html"), "x").unwrap();
        let l = mockups(&d);
        assert_eq!(l.iter().map(|x| x.nome.as_str()).collect::<Vec<_>>(), vec!["a.html"]);
        assert_eq!(ler_mockup(&d, "a.html").unwrap(), "<p>a</p>");
        for ruim in ["../a.html", "x/a.html", "a.txt", "", "..\\a.html", "C:a.html"] {
            assert!(ler_mockup(&d, ruim).is_err(), "{ruim}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
