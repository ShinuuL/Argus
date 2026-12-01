//! Auditoria: leitura, verificação de integridade e exportação da trilha.
//!
//! Só lê. Não existe comando de editar nem de apagar evento — a retenção do
//! 7.5 é `Trail::prune`, que não está exposto aqui de propósito: a interface
//! comum não oferece exclusão.
use super::{blocking, err};
use argus_core::audit::{self, Facets, Filter, Integrity, Page};
use serde::Serialize;
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

/// Teto da exportação. Acima disso o arquivo sai cortado **e avisando**: uma
/// exportação que para calada no meio passa por completa.
const EXPORT_MAX: usize = 50_000;

fn trilha() -> Result<&'static audit::Trail, String> {
    audit::global().ok_or_else(|| "auditoria indisponível: o banco não abriu nesta sessão".to_string())
}

/// Uma página da trilha, do mais novo para o mais velho.
#[tauri::command]
pub async fn audit_list(filter: Filter) -> Result<Page, String> {
    blocking(move || trilha()?.list(&filter).map_err(err)).await
}

/// Valores distintos para montar os seletores de filtro.
#[tauri::command]
pub async fn audit_facets() -> Result<Facets, String> {
    blocking(|| trilha()?.facets().map_err(err)).await
}

/// Refaz a cadeia de hash do começo ao fim.
#[tauri::command]
pub async fn audit_verify() -> Result<Integrity, String> {
    blocking(|| trilha()?.verify().map_err(err)).await
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    /// Caminho escolhido; `None` = o usuário fechou o diálogo.
    pub path: Option<String>,
    pub count: usize,
    /// Bateu no teto: o arquivo tem só os `count` eventos mais novos do filtro.
    pub truncated: bool,
}

/// Puxa todas as páginas que casam com o filtro, até o teto.
fn collect(f: &Filter) -> Result<(Vec<audit::Record>, bool), String> {
    let t = trilha()?;
    let mut rows: Vec<audit::Record> = Vec::new();
    let mut before = f.before;
    loop {
        let page = t
            .list(&Filter { before, limit: Some(audit::PAGE_MAX), ..f.clone() })
            .map_err(err)?;
        let next = page.next;
        rows.extend(page.rows);
        if rows.len() >= EXPORT_MAX {
            rows.truncate(EXPORT_MAX);
            return Ok((rows, true));
        }
        match next {
            Some(n) => before = Some(n),
            None => return Ok((rows, false)),
        }
    }
}

/// Exporta o que casa com o filtro em JSONL ou CSV, no arquivo que o usuário
/// escolher. O conteúdo é o mesmo que a tela mostra, com `details` já redigido:
/// a redação acontece na gravação, não aqui, então não há caminho em que o
/// arquivo saia com mais do que o banco tem.
#[tauri::command]
pub async fn audit_export(app: AppHandle, filter: Filter, format: String) -> Result<ExportResult, String> {
    blocking(move || {
        let csv = format.eq_ignore_ascii_case("csv");
        let (ext, nome) = if csv { ("csv", "auditoria.csv") } else { ("jsonl", "auditoria.jsonl") };
        let Some(path) = app
            .dialog()
            .file()
            .set_title("Exportar auditoria")
            .set_file_name(nome)
            .add_filter(if csv { "CSV" } else { "JSON por linha" }, &[ext])
            .blocking_save_file()
            .and_then(|f| f.into_path().ok())
        else {
            return Ok(ExportResult { path: None, count: 0, truncated: false });
        };
        let (rows, truncated) = collect(&filter)?;
        let body = if csv { audit::to_csv(&rows) } else { audit::to_jsonl(&rows) };
        std::fs::write(&path, body).map_err(err)?;
        Ok(ExportResult { path: Some(path.to_string_lossy().into_owned()), count: rows.len(), truncated })
    })
    .await
}
