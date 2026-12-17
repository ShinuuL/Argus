//! Mapa de qualidade do código (varredura determinística do core) e os
//! arquivos HTML do módulo de melhorias e do mapa (exportar e importar).
use super::{blocking, err};
use argus_core::qualidade::{self, Mapa};
use serde::Serialize;
use std::path::PathBuf;
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

/// Varre a pasta do projeto e devolve o mapa (rotinas, notas e problemas).
#[tauri::command]
pub async fn qualidade_varrer(raiz: String) -> Result<Mapa, String> {
    blocking(move || {
        let dir = PathBuf::from(&raiz);
        if !dir.is_dir() {
            return Err(format!("Pasta não encontrada: {raiz}"));
        }
        Ok(qualidade::varrer(&dir))
    })
    .await
}

/// Pede ao usuário uma pasta qualquer para varrer. None = cancelou.
#[tauri::command]
pub async fn qualidade_escolher_pasta(app: AppHandle) -> Result<Option<String>, String> {
    blocking(move || {
        Ok(app
            .dialog()
            .file()
            .set_title("Escolher a pasta para o mapa de qualidade")
            .blocking_pick_folder()
            .and_then(|f| f.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned()))
    })
    .await
}

/// Teto de um HTML importado (as imagens vão embutidas em base64).
const HTML_MAX: u64 = 40 * 1024 * 1024;

/// Grava um HTML no arquivo que o usuário escolher. None = cancelou.
#[tauri::command]
pub async fn html_salvar(app: AppHandle, titulo: String, nome: String, conteudo: String) -> Result<Option<String>, String> {
    blocking(move || {
        let Some(path) = app
            .dialog()
            .file()
            .set_title(&titulo)
            .set_file_name(&nome)
            .add_filter("Página HTML", &["html", "htm"])
            .blocking_save_file()
            .and_then(|f| f.into_path().ok())
        else {
            return Ok(None);
        };
        std::fs::write(&path, conteudo).map_err(err)?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
}

#[derive(Debug, Serialize)]
pub struct HtmlAberto {
    pub caminho: String,
    pub conteudo: String,
}

/// Abre um HTML escolhido pelo usuário. None = cancelou.
#[tauri::command]
pub async fn html_abrir(app: AppHandle, titulo: String) -> Result<Option<HtmlAberto>, String> {
    blocking(move || {
        let Some(path) = app
            .dialog()
            .file()
            .set_title(&titulo)
            .add_filter("Página HTML", &["html", "htm"])
            .blocking_pick_file()
            .and_then(|f| f.into_path().ok())
        else {
            return Ok(None);
        };
        let tam = std::fs::metadata(&path).map_err(err)?.len();
        if tam > HTML_MAX {
            return Err(format!("Arquivo grande demais ({} MB; o máximo é 40 MB).", tam / 1024 / 1024));
        }
        let conteudo = std::fs::read_to_string(&path).map_err(|e| format!("Não consegui ler {}: {e}", path.display()))?;
        Ok(Some(HtmlAberto { caminho: path.to_string_lossy().into_owned(), conteudo }))
    })
    .await
}

/// Lixeira: procura saída de build, caches e logs na pasta (nada é apagado aqui).
#[tauri::command]
pub async fn lixeira_varrer(raiz: String) -> Result<argus_core::limpeza::Lixo, String> {
    blocking(move || {
        let dir = PathBuf::from(&raiz);
        if !dir.is_dir() {
            return Err(format!("Pasta não encontrada: {raiz}"));
        }
        Ok(argus_core::limpeza::varrer(&dir))
    })
    .await
}

/// Lixeira: apaga os itens escolhidos; o core confere cada um de novo.
#[tauri::command]
pub async fn lixeira_limpar(raiz: String, caminhos: Vec<String>) -> Result<argus_core::limpeza::Limpo, String> {
    blocking(move || Ok(argus_core::limpeza::limpar(&PathBuf::from(&raiz), &caminhos))).await
}
