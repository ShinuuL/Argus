//! Conexões (gh, gcloud, firebase, vercel) e cartão do repositório GitHub.
//! Só consulta as CLIs; o login roda no terminal embutido, pela interface.
use super::blocking;
use argus_core::github;
use argus_core::connections::{self, Connection, RepoInfo};
use std::path::PathBuf;

/// Estado de login de cada CLI (instalada, logada, conta).
#[tauri::command]
pub async fn connections_status() -> Result<Vec<Connection>, String> {
    blocking(|| Ok(connections::check_all())).await
}

/// Repositório GitHub do projeto e até 5 PRs abertos (null se não for repo do GitHub).
#[tauri::command]
pub async fn connections_repo(project: PathBuf) -> Result<Option<RepoInfo>, String> {
    blocking(move || connections::repo_info(&project)).await
}

/// Issues abertas, cada uma já com o pedido pronto da conversa.
#[tauri::command]
pub async fn github_issues(project: PathBuf) -> Result<Vec<IssueComPedido>, String> {
    blocking(move || {
        Ok(github::list_issues(&project)?
            .into_iter()
            .map(|i| IssueComPedido { number: i.number, pedido: github::issue_prompt(&i), title: i.title, url: i.url })
            .collect())
    })
    .await
}

#[derive(serde::Serialize)]
pub struct IssueComPedido {
    number: u64,
    title: String,
    url: String,
    pedido: String,
}
