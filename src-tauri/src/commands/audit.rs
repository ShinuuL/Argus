//! Auditoria: leitura, verificação de integridade e exportação da trilha.
//!
//! Só lê. Não existe comando de editar nem de apagar evento. A retenção do 7.5
//! (`Trail::retain`) roda sozinha na abertura do app, pelo prazo escolhido em
//! Configurações, e sempre grava em arquivo antes de cortar.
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

/// Refaz a cadeia de hash do começo ao fim. Cadeia quebrada abre o alerta.
#[tauri::command]
pub async fn audit_verify() -> Result<Integrity, String> {
    blocking(|| {
        trilha()?;
        audit::verificar().map_err(err)
    })
    .await
}

/// Alertas de falhas repetidas (autenticação, gravação, integridade) ainda
/// não dispensados. A barra de status consulta de tempos em tempos.
#[tauri::command]
pub fn audit_alerts() -> Vec<audit::Alerta> {
    audit::alertas()
}

/// Dispensa os alertas e zera as contagens.
#[tauri::command]
pub fn audit_alerts_dismiss() {
    audit::dispensar_alertas();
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

// ------------------------------------------------------------- registro em txt

/// Pasta onde os registros ficam: `<pasta de dados>/auditoria`. Fica ao lado do
/// banco de propósito — o perfil `argus-dev` não escreve no do app instalado.
fn pasta_registros() -> Result<std::path::PathBuf, String> {
    Ok(argus_core::paths::data_dir()
        .ok_or("não foi possível achar a pasta de dados")?
        .join("auditoria"))
}

/// Estado da gravação (None = nunca houve uma nesta sessão do app).
#[tauri::command]
pub async fn audit_record_status() -> Result<Option<argus_core::audit_rec::Gravacao>, String> {
    Ok(argus_core::audit_rec::estado())
}

/// Liga a gravação da trilha num arquivo de texto por `minutes` minutos.
///
/// O laço que copia os eventos roda no desktop (`audit_record_tick`), chamado
/// pela própria tela: enquanto a janela estiver aberta, a cópia anda. Fechar o
/// app no meio não perde o que já saiu — o arquivo é escrito em modo `append`.
#[tauri::command]
pub async fn audit_record_start(minutes: i64) -> Result<argus_core::audit_rec::Gravacao, String> {
    let pasta = pasta_registros()?;
    blocking(move || argus_core::audit_rec::comecar(&pasta, minutes, argus_core::db::now())).await
}

/// Desliga antes do prazo.
#[tauri::command]
pub async fn audit_record_stop() -> Result<Option<argus_core::audit_rec::Gravacao>, String> {
    Ok(argus_core::audit_rec::parar(argus_core::db::now()))
}

/// Copia o que entrou na trilha desde a última volta. Devolve o estado.
#[tauri::command]
pub async fn audit_record_tick() -> Result<Option<argus_core::audit_rec::Gravacao>, String> {
    blocking(|| {
        argus_core::audit_rec::passo(argus_core::db::now());
        Ok(argus_core::audit_rec::estado())
    })
    .await
}

/// Abre a pasta dos registros no explorador do sistema.
///
/// Sem plugin: é o explorador do próprio sistema, com o caminho como único
/// argumento. O caminho é montado aqui, não vem da interface — abrir pasta é
/// pedido do usuário, mas qual pasta é decisão do Argus.
#[tauri::command]
pub async fn audit_record_reveal() -> Result<std::path::PathBuf, String> {
    let pasta = pasta_registros()?;
    std::fs::create_dir_all(&pasta).map_err(err)?;
    let p = pasta.clone();
    blocking(move || {
        let prog = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        // O explorer do Windows devolve código 1 mesmo abrindo: o que importa é
        // ter conseguido lançar o processo.
        let mut c = std::process::Command::new(prog);
        argus_core::login_path::clean_child_env(&mut c);
        c.arg(&p).spawn().map(|_| ()).map_err(err)
    })
    .await?;
    Ok(pasta)
}

/// Prazo de retenção da trilha, em dias; `0` guarda tudo.
#[tauri::command]
pub async fn audit_retention_get(ctx: tauri::State<'_, crate::state::AppCtx>) -> Result<i64, String> {
    Ok(ctx.orch.db().and_then(|db| audit::retencao_dias(&db)).unwrap_or(0))
}

/// Grava o prazo (dias; `0` guarda tudo). Vale na próxima abertura do app, que
/// é quando a retenção roda.
#[tauri::command]
pub async fn audit_retention_set(ctx: tauri::State<'_, crate::state::AppCtx>, days: i64) -> Result<i64, String> {
    if !(0..=audit::RETENCAO_MAX).contains(&days) {
        return Err(format!("Escolha de 0 a {} dias.", audit::RETENCAO_MAX));
    }
    let Some(db) = ctx.orch.db() else { return Err("Sem banco de dados.".into()) };
    db.set_setting(audit::RETENCAO_KEY, Some(&days.to_string())).map_err(err)?;
    Ok(days)
}

/// Onde a cadeia recomeça depois da última retenção (`None` = nunca houve).
#[tauri::command]
pub async fn audit_anchor() -> Result<Option<audit::Anchor>, String> {
    blocking(|| trilha()?.anchor().map_err(err)).await
}
