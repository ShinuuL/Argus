//! Lixeira: acha e apaga saída de build, caches de ferramentas e logs.
//!
//! A procura é conservadora. Um item só entra na lista se o nome bate com uma
//! regra conhecida e, quando o nome é ambíguo (`build`, `dist`, `out`,
//! `target`, `coverage`), se há um manifesto ao lado que explica a pasta
//! (`package.json`, `Cargo.toml`, `build.gradle`…). Nada que o git rastreia
//! entra. Na hora de apagar, cada caminho é conferido de novo pelas mesmas
//! regras e precisa estar dentro da pasta varrida: a interface não consegue
//! mandar apagar outra coisa.
use serde::Serialize;
use std::path::{Path, PathBuf};

pub const TIPO_BUILD: &str = "build";
pub const TIPO_CACHE: &str = "cache";
pub const TIPO_LOG: &str = "log";

/// Profundidade máxima da procura (monorepo com `apps/x/src-tauri/target`).
const PROFUNDIDADE: usize = 7;
/// Teto de itens listados; o resto fica para a próxima limpeza.
const MAX_ITENS: usize = 500;

/// Pastas em que a procura não entra (e que nunca são apagadas).
const NAO_ENTRA: &[&str] = &[".git", ".hg", ".svn", "_Argus", ".argus", ".claude", ".agents", ".opencode", ".idea", ".vscode"];

/// Caches com nome inequívoco: sempre regeneráveis.
const CACHES: &[&str] = &[
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".parcel-cache",
    ".angular",
    ".vite",
];

/// Pastas de saída cujo nome é comum demais: só valem com o manifesto ao lado.
const BUILDS: &[(&str, &[&str])] = &[
    ("target", &["Cargo.toml", "pom.xml"]),
    ("dist", &["package.json", "pyproject.toml", "setup.py", "vite.config.ts", "vite.config.js"]),
    ("build", &["package.json", "build.gradle", "build.gradle.kts", "pyproject.toml", "setup.py", "CMakeLists.txt"]),
    ("out", &["package.json", "build.gradle", "build.gradle.kts"]),
    ("coverage", &["package.json", "pyproject.toml"]),
    (".gradle", &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"]),
];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Item {
    /// Caminho absoluto (o que volta para `limpar`).
    pub caminho: String,
    /// Caminho relativo à pasta varrida, com `/`.
    pub rel: String,
    pub tipo: String,
    pub bytes: u64,
    pub arquivos: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Lixo {
    pub pasta: String,
    pub itens: Vec<Item>,
    pub bytes: u64,
    /// A lista bateu no teto de itens.
    pub cortado: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct Limpo {
    pub removidos: usize,
    pub bytes: u64,
    pub erros: Vec<String>,
}

/// Regra que o item satisfaz, sem olhar o git. None = não é lixo.
fn classificar(p: &Path) -> Option<&'static str> {
    let nome = p.file_name()?.to_str()?;
    let meta = std::fs::symlink_metadata(p).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    if meta.is_file() {
        let baixo = nome.to_ascii_lowercase();
        let e_log = baixo.ends_with(".log") || baixo.starts_with("npm-debug.log") || baixo.starts_with("yarn-error.log");
        return e_log.then_some(TIPO_LOG);
    }
    if !meta.is_dir() {
        return None;
    }
    if CACHES.contains(&nome) {
        return Some(TIPO_CACHE);
    }
    // `node_modules/.cache`: cache do bundler dentro das dependências.
    if nome == ".cache" && p.parent().and_then(|x| x.file_name()).map(|n| n == "node_modules").unwrap_or(false) {
        return Some(TIPO_CACHE);
    }
    let pai = p.parent()?;
    for (n, manifestos) in BUILDS {
        if *n == nome && manifestos.iter().any(|m| pai.join(m).is_file()) {
            return Some(if nome == ".gradle" { TIPO_CACHE } else { TIPO_BUILD });
        }
    }
    None
}

/// O git rastreia algo dentro de `p`? Fora de repositório, não.
fn rastreado(p: &Path) -> bool {
    let (Some(pai), Some(nome)) = (p.parent(), p.file_name().and_then(|n| n.to_str())) else {
        return true;
    };
    match crate::isolation::git(pai, &["ls-files", "-z", "--", nome]) {
        Some(saida) => !saida.is_empty(),
        None => false,
    }
}

/// Tamanho e número de arquivos de `p`, sem seguir links.
fn medir(p: &Path) -> (u64, u64) {
    let Ok(meta) = std::fs::symlink_metadata(p) else { return (0, 0) };
    if !meta.is_dir() {
        return (meta.len(), 1);
    }
    let mut pilha = vec![p.to_path_buf()];
    let (mut bytes, mut arquivos) = (0u64, 0u64);
    while let Some(d) = pilha.pop() {
        let Ok(ler) = std::fs::read_dir(&d) else { continue };
        for e in ler.flatten() {
            let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
            if m.is_dir() {
                pilha.push(e.path());
            } else {
                bytes += m.len();
                arquivos += 1;
            }
        }
    }
    (bytes, arquivos)
}

fn rel(base: &Path, p: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// Procura o lixo dentro de `raiz`.
pub fn varrer(raiz: &Path) -> Lixo {
    let mut candidatos = Vec::new();
    let mut cortado = false;
    procurar(raiz, 0, &mut candidatos, &mut cortado);
    let mut itens: Vec<Item> = candidatos
        .into_iter()
        .filter(|(p, _)| !rastreado(p))
        .map(|(p, tipo)| {
            let (bytes, arquivos) = medir(&p);
            Item { caminho: p.to_string_lossy().into_owned(), rel: rel(raiz, &p), tipo: tipo.into(), bytes, arquivos }
        })
        .collect();
    itens.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.rel.cmp(&b.rel)));
    Lixo { pasta: raiz.to_string_lossy().into_owned(), bytes: itens.iter().map(|i| i.bytes).sum(), itens, cortado }
}

fn procurar(dir: &Path, nivel: usize, out: &mut Vec<(PathBuf, &'static str)>, cortado: &mut bool) {
    if nivel > PROFUNDIDADE {
        return;
    }
    let Ok(ler) = std::fs::read_dir(dir) else { return };
    let mut itens: Vec<_> = ler.flatten().collect();
    itens.sort_by_key(|e| e.file_name());
    for e in itens {
        if out.len() >= MAX_ITENS {
            *cortado = true;
            return;
        }
        let p = e.path();
        let nome = e.file_name().to_string_lossy().into_owned();
        if NAO_ENTRA.contains(&nome.as_str()) {
            continue;
        }
        if let Some(tipo) = classificar(&p) {
            out.push((p, tipo));
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        if nome == "node_modules" {
            // Dependências não são lixo; só o cache do bundler lá dentro.
            let cache = p.join(".cache");
            if classificar(&cache).is_some() {
                out.push((cache, TIPO_CACHE));
            }
            continue;
        }
        procurar(&p, nivel + 1, out, cortado);
    }
}

/// Apaga os `caminhos` pedidos, conferindo cada um de novo: dentro de
/// `raiz`, ainda é lixo pelas regras e o git não rastreia.
pub fn limpar(raiz: &Path, caminhos: &[String]) -> Limpo {
    let mut r = Limpo::default();
    let Ok(base) = raiz.canonicalize() else {
        r.erros.push(format!("Pasta não encontrada: {}", raiz.display()));
        return r;
    };
    for c in caminhos {
        let p = PathBuf::from(c);
        let mostra = rel(raiz, &p);
        let dentro = p
            .parent()
            .and_then(|pai| pai.canonicalize().ok())
            .map(|pai| pai.starts_with(&base))
            .unwrap_or(false);
        if !dentro || p.components().any(|x| matches!(x, std::path::Component::ParentDir)) {
            r.erros.push(format!("{mostra}: fora da pasta varrida"));
            continue;
        }
        if !p.exists() && std::fs::symlink_metadata(&p).is_err() {
            continue; // já sumiu
        }
        let Some(tipo) = classificar(&p) else {
            r.erros.push(format!("{mostra}: não é build, cache nem log"));
            continue;
        };
        if rastreado(&p) {
            r.erros.push(format!("{mostra}: o git rastreia arquivos aí"));
            continue;
        }
        let (bytes, _) = medir(&p);
        let feito = if tipo == TIPO_LOG { std::fs::remove_file(&p) } else { std::fs::remove_dir_all(&p) };
        match feito {
            Ok(()) => {
                r.removidos += 1;
                r.bytes += bytes;
            }
            Err(e) => r.erros.push(format!("{mostra}: {e}")),
        }
    }
    r
}

#[cfg(test)]
mod testes {
    use super::*;

    fn pasta() -> tempfile::TempDir {
        tempfile::Builder::new().prefix("argus-lixo-").tempdir().unwrap()
    }

    fn escrever(p: &Path, texto: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, texto).unwrap();
    }

    #[test]
    fn acha_build_cache_e_log_sem_tocar_no_ambiguo() {
        let g = pasta();
        let r = g.path();
        escrever(&r.join("Cargo.toml"), "[package]");
        escrever(&r.join("target/debug/app"), "binario");
        escrever(&r.join("web/package.json"), "{}");
        escrever(&r.join("web/dist/index.js"), "x");
        escrever(&r.join("web/node_modules/lib/index.js"), "dep");
        escrever(&r.join("web/node_modules/.cache/vite/a"), "c");
        escrever(&r.join("py/__pycache__/m.pyc"), "c");
        escrever(&r.join("logs/servidor.log"), "linha");
        // `build` sem manifesto ao lado é código de alguém: fica.
        escrever(&r.join("docs/build/guia.md"), "texto");
        escrever(&r.join(".git/objects/x.log"), "nao");

        let l = varrer(r);
        let rels: Vec<&str> = l.itens.iter().map(|i| i.rel.as_str()).collect();
        for esperado in ["target", "web/dist", "web/node_modules/.cache", "py/__pycache__", "logs/servidor.log"] {
            assert!(rels.contains(&esperado), "faltou {esperado}: {rels:?}");
        }
        assert!(!rels.iter().any(|x| x.starts_with("docs") || x.starts_with(".git") || *x == "web/node_modules"), "{rels:?}");
        assert_eq!(l.bytes, l.itens.iter().map(|i| i.bytes).sum::<u64>());
    }

    #[test]
    fn limpar_reconfere_e_recusa_o_que_nao_e_lixo() {
        let g = pasta();
        let r = g.path();
        escrever(&r.join("Cargo.toml"), "[package]");
        escrever(&r.join("target/debug/app"), "binario");
        escrever(&r.join("app.log"), "log");
        escrever(&r.join("src/main.rs"), "fn main() {}");
        let fora = pasta();
        escrever(&fora.path().join("x.log"), "de fora");

        let pedidos = vec![
            r.join("target").to_string_lossy().into_owned(),
            r.join("app.log").to_string_lossy().into_owned(),
            r.join("src").to_string_lossy().into_owned(),
            fora.path().join("x.log").to_string_lossy().into_owned(),
            r.join("src/../target").to_string_lossy().into_owned(),
        ];
        let feito = limpar(r, &pedidos);
        assert_eq!(feito.removidos, 2, "{feito:?}");
        assert!(!r.join("target").exists() && !r.join("app.log").exists());
        assert!(r.join("src/main.rs").exists());
        assert!(fora.path().join("x.log").exists());
        assert_eq!(feito.erros.len(), 3, "{feito:?}");
    }
}
