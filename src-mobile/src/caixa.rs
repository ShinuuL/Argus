//! Caixa de saída do aparelho: pendências escritas sem rede.
//!
//! Mora aqui, no Rust, e não no `localStorage` da webview, por um motivo
//! prático: a webview é a parte descartável do aplicativo. O Android limpa
//! cache, o usuário limpa dados do navegador embutido, a página é trocada
//! quando o aparelho pareia — e nada disso pode levar junto um texto que a
//! pessoa escreveu e ainda não conseguiu mandar.
//!
//! O arquivo é um JSON por linha no diretório de dados do aplicativo. Uma
//! pendência por linha, e a linha ilegível é pulada em vez de derrubar o
//! arquivo inteiro: perder uma anotação é ruim, perder todas é pior.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;
use tauri::Manager;

const ARQUIVO: &str = "caixa-de-saida.jsonl";

/// Uma pendência na caixa do aparelho.
///
/// `idempotency_key` é fixa desde a criação, nunca regerada no envio: é ela que
/// faz o computador reconhecer um reenvio como repetição em vez de item novo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pendencia {
    pub local_id: String,
    pub idempotency_key: String,
    pub device_id: String,
    pub payload_version: i64,
    #[serde(default)]
    pub project_hint: Option<String>,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub created_at_device: i64,
    /// `queued_offline`, `syncing`, `received`, `sync_error`, `rejected`…
    pub sync_status: String,
    #[serde(default)]
    pub attempt_count: i64,
    #[serde(default)]
    pub last_attempt_at: Option<i64>,
    #[serde(default)]
    pub last_error: Option<String>,
    /// Id no computador, depois do ACK.
    #[serde(default)]
    pub server_id: Option<i64>,
}

fn caminho(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(ARQUIVO))
}

fn ler(app: &tauri::AppHandle) -> Result<Vec<Pendencia>, String> {
    let p = caminho(app)?;
    let texto = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        // Primeira abertura: caixa vazia não é erro.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    Ok(texto.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
}

/// Reescreve a caixa inteira.
///
/// Grava num arquivo ao lado e renomeia por cima: o aplicativo pode ser morto
/// pelo Android no meio da escrita, e meio arquivo é pior do que o anterior
/// inteiro.
fn gravar(app: &tauri::AppHandle, itens: &[Pendencia]) -> Result<(), String> {
    let p = caminho(app)?;
    let tmp = p.with_extension("jsonl.novo");
    {
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        for i in itens {
            let linha = serde_json::to_string(i).map_err(|e| e.to_string())?;
            writeln!(f, "{linha}").map_err(|e| e.to_string())?;
        }
        f.sync_all().map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn caixa_listar(app: tauri::AppHandle) -> Result<Vec<Pendencia>, String> {
    ler(&app)
}

/// Acrescenta uma pendência. Chave repetida não duplica: a webview pode
/// reenviar o mesmo formulário se a tela voltar.
#[tauri::command]
pub fn caixa_gravar(app: tauri::AppHandle, p: Pendencia) -> Result<Vec<Pendencia>, String> {
    if p.title.trim().is_empty() {
        return Err("pendência sem título".into());
    }
    let mut itens = ler(&app)?;
    if let Some(a) = itens.iter_mut().find(|a| a.idempotency_key == p.idempotency_key) {
        *a = p;
    } else {
        itens.push(p);
    }
    gravar(&app, &itens)?;
    Ok(itens)
}

/// Anota o resultado de uma tentativa de envio, item por item.
///
/// O que o computador respondeu manda: `received` com o id dele, ou o motivo da
/// recusa. Nada é apagado aqui — a pendência sincronizada continua visível até
/// a limpeza, para a pessoa ver que chegou.
#[tauri::command]
pub fn caixa_marcar(
    app: tauri::AppHandle,
    chave: String,
    sync_status: String,
    server_id: Option<i64>,
    erro: Option<String>,
    agora: i64,
) -> Result<Vec<Pendencia>, String> {
    let mut itens = ler(&app)?;
    if let Some(a) = itens.iter_mut().find(|a| a.idempotency_key == chave) {
        a.sync_status = sync_status;
        a.attempt_count += 1;
        a.last_attempt_at = Some(agora);
        a.last_error = erro;
        if server_id.is_some() {
            a.server_id = server_id;
        }
    }
    gravar(&app, &itens)?;
    Ok(itens)
}

/// Tira da caixa o que já chegou ao computador. Só isso: pendência com erro
/// fica, porque ainda é a única cópia que existe.
#[tauri::command]
pub fn caixa_limpar_enviadas(app: tauri::AppHandle) -> Result<Vec<Pendencia>, String> {
    let itens: Vec<Pendencia> =
        ler(&app)?.into_iter().filter(|a| a.sync_status != "received").collect();
    gravar(&app, &itens)?;
    Ok(itens)
}
