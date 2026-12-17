//! Varredura da pasta raiz e detecção de projetos.
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ProjectKind {
    Rust,
    Node,
    Python,
    Go,
    Java,
    Git,
}

#[derive(Debug, Clone, Serialize)]
pub struct Project {
    pub name: String,
    pub path: PathBuf,
    pub kinds: Vec<ProjectKind>,
    /// A pasta não existe mais no disco, mas o projeto ainda tem sessões.
    #[serde(default)]
    pub missing: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    #[error("pasta raiz inválida: {0}")]
    InvalidRoot(PathBuf),
    #[error("nome de projeto inválido: {0}")]
    InvalidProjectName(String),
    #[error("já existe uma pasta chamada \"{0}\" na pasta raiz")]
    ProjectExists(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

const MARKERS: &[(&str, ProjectKind)] = &[
    ("Cargo.toml", ProjectKind::Rust),
    ("package.json", ProjectKind::Node),
    ("pyproject.toml", ProjectKind::Python),
    ("requirements.txt", ProjectKind::Python),
    ("go.mod", ProjectKind::Go),
    ("pom.xml", ProjectKind::Java),
    ("build.gradle", ProjectKind::Java),
    (".git", ProjectKind::Git),
];

/// Detecta os tipos de projeto de uma pasta (vazio = não é projeto).
pub fn detect_kinds(dir: &Path) -> Vec<ProjectKind> {
    let mut kinds = Vec::new();
    for (file, kind) in MARKERS {
        if dir.join(file).exists() && !kinds.contains(kind) {
            kinds.push(kind.clone());
        }
    }
    kinds
}

/// Lista as subpastas diretas da pasta raiz, ordenadas por nome. Toda pasta
/// visível conta como projeto, mesmo sem marcador (`kinds` vazio).
pub fn scan(root: &Path) -> Result<Vec<Project>, WorkspaceError> {
    if !root.is_dir() {
        return Err(WorkspaceError::InvalidRoot(root.to_path_buf()));
    }
    let mut projects = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // `_Argus` é a pasta de preferências e memória (crate::memory), não um projeto.
        if !path.is_dir() || name.starts_with('.') || name == "node_modules" || name == crate::memory::DIR {
            continue;
        }
        let kinds = detect_kinds(&path);
        projects.push(Project { name, path, kinds, missing: false });
    }
    projects.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(projects)
}

/// Cria uma pasta de projeto nova dentro da raiz. A pasta nasce vazia (sem
/// inventar arquivos nem `git init`); os marcadores que existirem depois são
/// detectados como em qualquer outro projeto.
pub fn create_project(root: &Path, name: &str) -> Result<Project, WorkspaceError> {
    if !root.is_dir() {
        return Err(WorkspaceError::InvalidRoot(root.to_path_buf()));
    }
    let name = name.trim();
    let invalido = name.is_empty()
        || name == "."
        || name == ".."
        || name.starts_with('.')
        || name == "node_modules"
        || name == crate::memory::DIR
        || name.chars().any(|c| c == '/' || c == '\\' || c == '\0' || c.is_control());
    if invalido {
        return Err(WorkspaceError::InvalidProjectName(name.to_string()));
    }
    let path = root.join(name);
    if path.exists() {
        return Err(WorkspaceError::ProjectExists(name.to_string()));
    }
    std::fs::create_dir(&path)?;
    Ok(Project { name: name.to_string(), path: path.clone(), kinds: detect_kinds(&path), missing: false })
}

/// Forma comparável de um caminho (barras iguais; no Windows, sem caixa).
fn key(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

/// Junta aos projetos varridos os de `with_sessions` (projetos que têm sessões)
/// que são filhos diretos de `root` e não apareceram na varredura: a pasta foi
/// apagada (ou deixou de ser projeto). Eles continuam na lista, marcados como
/// `missing` quando a pasta não existe, para as sessões não sumirem junto.
pub fn with_session_projects(root: &Path, mut projects: Vec<Project>, with_sessions: impl IntoIterator<Item = PathBuf>) -> Vec<Project> {
    let root_key = key(root);
    let mut seen: std::collections::HashSet<String> = projects.iter().map(|p| key(&p.path)).collect();
    for path in with_sessions {
        let k = key(&path);
        let child_of_root = path.parent().map(|p| key(p) == root_key).unwrap_or(false);
        if !child_of_root || !seen.insert(k) {
            continue;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let missing = !path.is_dir();
        let kinds = if missing { Vec::new() } else { detect_kinds(&path) };
        projects.push(Project { name, path, kinds, missing });
    }
    projects.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    projects
}

/// Chave em `settings` da última pasta raiz escolhida pelo usuário.
pub const LAST_ROOT_KEY: &str = "workspace.last_root";

/// Grava `dir` como a última pasta raiz escolhida (reaberta no próximo início).
pub fn save_last_root(db: &crate::db::Db, dir: &Path) -> rusqlite::Result<()> {
    db.set_setting(LAST_ROOT_KEY, Some(&dir.to_string_lossy()))
}

/// Última pasta raiz gravada, se ainda existir como pasta. None quando nunca
/// foi gravada, quando o valor está vazio ou quando a pasta sumiu: nesses
/// casos o app abre sem raiz, como antes.
pub fn last_root(db: &crate::db::Db) -> Option<PathBuf> {
    let v = db.get_setting(LAST_ROOT_KEY).ok().flatten()?;
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    Some(PathBuf::from(v)).filter(|d| d.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn scans_projects() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        fs::create_dir_all(r.join("api/.git")).unwrap();
        fs::write(r.join("api/Cargo.toml"), "").unwrap();
        fs::create_dir(r.join("web")).unwrap();
        fs::write(r.join("web/package.json"), "{}").unwrap();
        fs::create_dir(r.join("vazio")).unwrap();
        fs::create_dir(r.join(".oculto")).unwrap();
        fs::write(r.join(".oculto/Cargo.toml"), "").unwrap();

        let p = scan(r).unwrap();
        assert_eq!(p.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["api", "vazio", "web"]);
        assert!(p[1].kinds.is_empty());
        assert_eq!(p[0].kinds, vec![ProjectKind::Rust, ProjectKind::Git]);
    }

    #[test]
    fn invalid_root() {
        assert!(scan(Path::new("Z:/nao/existe")).is_err());
    }

    #[test]
    fn creates_project_folder_inside_root() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let p = create_project(r, "  meu-projeto  ").unwrap();
        assert_eq!(p.name, "meu-projeto");
        assert_eq!(p.path, r.join("meu-projeto"));
        assert!(p.path.is_dir());
        assert!(p.kinds.is_empty());
        // A varredura seguinte encontra o projeto novo.
        assert!(scan(r).unwrap().iter().any(|x| x.name == "meu-projeto"));
        // Repetir recusa em vez de reaproveitar a pasta existente.
        assert!(matches!(create_project(r, "meu-projeto"), Err(WorkspaceError::ProjectExists(_))));
        for nome in ["", "  ", ".", "..", ".oculto", "_Argus", "node_modules", "a/b", "a\\b"] {
            assert!(matches!(create_project(r, nome), Err(WorkspaceError::InvalidProjectName(_))), "aceitou {nome:?}");
        }
    }

    #[test]
    fn keeps_projects_with_sessions_when_folder_is_gone() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        fs::create_dir(r.join("web")).unwrap();
        fs::write(r.join("web/package.json"), "{}").unwrap();
        let scanned = scan(r).unwrap();
        assert_eq!(scanned.len(), 1);
        let p = with_session_projects(
            r,
            scanned,
            [r.join("web"), r.join("apagado"), Path::new("Z:/fora/da/raiz").to_path_buf()],
        );
        let names: Vec<(&str, bool)> = p.iter().map(|p| (p.name.as_str(), p.missing)).collect();
        assert_eq!(names, [("apagado", true), ("web", false)]);
    }

    #[test]
    fn last_root_round_trip() {
        let db = crate::db::Db::open_in_memory().unwrap();
        assert_eq!(last_root(&db), None);
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        save_last_root(&db, a.path()).unwrap();
        assert_eq!(last_root(&db).as_deref(), Some(a.path()));
        // Trocar de raiz substitui a gravada.
        save_last_root(&db, b.path()).unwrap();
        assert_eq!(last_root(&db).as_deref(), Some(b.path()));
    }

    #[test]
    fn last_root_ignores_missing_folder() {
        let db = crate::db::Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_path_buf();
        save_last_root(&db, &path).unwrap();
        drop(dir);
        assert!(!path.exists());
        assert_eq!(last_root(&db), None);
        // Valor vazio (ou só espaços) também não vira raiz.
        db.set_setting(LAST_ROOT_KEY, Some("  ")).unwrap();
        assert_eq!(last_root(&db), None);
    }
}
