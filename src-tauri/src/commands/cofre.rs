//! Cofres de credenciais: gaveta de ferramenta e gaveta pessoal.
//!
//! Só a janela do Argus alcança estes comandos. A instância da gaveta de
//! ferramenta é a única entregue ao servidor MCP (`remote.rs`); a pessoal fica
//! só aqui, com senha própria e trancamento mais curto. O segredo sai do cofre
//! apenas por `cofre_revelar`, para a pessoa ver ou copiar.
use super::blocking;
use crate::state::AppCtx;
use argus_core::cofre::{chave, Cofre, Entrada, Estado, Registro, Resumo};
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::State;
use tauri_plugin_dialog::DialogExt;

/// Qual gaveta a interface está usando. O agente nunca chega à pessoal: o MCP
/// recebe só a instância de ferramenta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GavetaAlvo {
    Ferramenta,
    Pessoal,
}

fn cofre(ctx: &AppCtx, gaveta: GavetaAlvo) -> Cofre {
    match gaveta {
        GavetaAlvo::Ferramenta => ctx.cofre.clone(),
        GavetaAlvo::Pessoal => ctx.cofre_pessoal.clone(),
    }
}

fn perfil() -> String {
    argus_core::paths::dir_name().to_string()
}

/// Primeira consulta do processo descarta o cache que sobrou de uma execução
/// anterior: o cofre começa trancado a cada abertura do app.
static CACHE_LIMPO: AtomicBool = AtomicBool::new(false);

/// Senha guardada no keyring, se ainda vale nesta sessão. A gaveta pessoal
/// nunca usa cache: ela pede a senha de novo.
fn senha_lembrada(gaveta: GavetaAlvo) -> Option<String> {
    if gaveta != GavetaAlvo::Ferramenta {
        return None;
    }
    let p = perfil();
    if !CACHE_LIMPO.swap(true, Ordering::Relaxed) {
        chave::esquecer(&p);
        return None;
    }
    chave::recuperar(&p)
}

/// Estado do cofre (existe, aberto, caminho, tempo até trancar).
#[tauri::command]
pub fn cofre_status(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo) -> Estado {
    cofre(&ctx, gaveta).estado()
}

/// Cria o cofre da gaveta com a senha-mestra dela.
#[tauri::command]
pub async fn cofre_criar(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo, senha: String) -> Result<Estado, String> {
    let c = cofre(&ctx, gaveta);
    blocking(move || c.criar(&senha).map_err(super::err)).await
}

/// Destranca com a senha-mestra; `lembrar` (só na gaveta de ferramenta) guarda
/// no keyring por 15 minutos.
#[tauri::command]
pub async fn cofre_destrancar(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo, senha: String, lembrar: bool) -> Result<Estado, String> {
    let c = cofre(&ctx, gaveta);
    blocking(move || {
        let estado = c.destrancar(&senha).map_err(super::err)?;
        // Só a gaveta de ferramenta usa o keyring: destrancar a pessoal não
        // pode apagar o cache da outra.
        if gaveta == GavetaAlvo::Ferramenta {
            let p = perfil();
            if lembrar {
                // O keyring é conveniência: se ele não existir (servidor sem
                // carteira de segredos), o cofre abriu e segue sem lembrar.
                if let Err(e) = chave::lembrar(&p, &senha) {
                    eprintln!("cofre: keyring indisponível: {e}");
                }
            } else {
                chave::esquecer(&p);
            }
        }
        Ok(estado)
    })
    .await
}

/// Se há senha lembrada válida (só depois do primeiro acesso da sessão).
#[tauri::command]
pub async fn cofre_cache_disponivel(gaveta: GavetaAlvo) -> bool {
    blocking(move || Ok(senha_lembrada(gaveta).is_some())).await.unwrap_or(false)
}

/// Destranca com a senha lembrada no keyring.
#[tauri::command]
pub async fn cofre_destrancar_lembrado(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo) -> Result<Estado, String> {
    let c = cofre(&ctx, gaveta);
    blocking(move || {
        let senha = senha_lembrada(gaveta).ok_or("nenhuma senha lembrada")?;
        c.destrancar(&senha).map_err(super::err)
    })
    .await
}

/// Tranca agora e esquece a senha lembrada (o trancamento por inatividade não esquece).
#[tauri::command]
pub async fn cofre_trancar(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo) -> Result<(), String> {
    cofre(&ctx, gaveta).trancar();
    blocking(move || {
        if gaveta == GavetaAlvo::Ferramenta {
            chave::esquecer(&perfil());
        }
        Ok(())
    })
    .await
}

/// Lista os registros (sem segredo), filtrando por texto quando dado.
#[tauri::command]
pub async fn cofre_listar(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo, filtro: Option<String>) -> Result<Vec<Resumo>, String> {
    let c = cofre(&ctx, gaveta);
    blocking(move || c.listar(filtro.as_deref()).map_err(super::err)).await
}

/// Devolve o registro completo (com segredo) e registra a leitura na auditoria.
#[tauri::command]
pub async fn cofre_revelar(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo, id: String) -> Result<Registro, String> {
    let c = cofre(&ctx, gaveta);
    blocking(move || c.revelar(&id).map_err(super::err)).await
}

/// Cria (`id` ausente) ou atualiza um registro. Devolve o id.
#[tauri::command]
pub async fn cofre_salvar(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo, entrada: Entrada, id: Option<String>) -> Result<String, String> {
    let c = cofre(&ctx, gaveta);
    blocking(move || match id {
        Some(id) => {
            c.atualizar(&id, &entrada).map_err(super::err)?;
            Ok(id)
        }
        None => c.criar_registro(&entrada).map_err(super::err),
    })
    .await
}

/// Apaga um registro.
#[tauri::command]
pub async fn cofre_excluir(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo, id: String) -> Result<(), String> {
    let c = cofre(&ctx, gaveta);
    blocking(move || c.excluir(&id).map_err(super::err)).await
}

/// Copia o arquivo KDBX para onde o usuário escolher (backup).
/// `None` = diálogo cancelado.
#[tauri::command]
pub async fn cofre_exportar(ctx: State<'_, AppCtx>, gaveta: GavetaAlvo, app: tauri::AppHandle) -> Result<Option<String>, String> {
    let c = cofre(&ctx, gaveta);
    blocking(move || {
        let nome = format!("argus-cofre-{}.kdbx", match gaveta {
            GavetaAlvo::Ferramenta => "ferramenta",
            GavetaAlvo::Pessoal => "pessoal",
        });
        let Some(destino) = app
            .dialog()
            .file()
            .set_title("Exportar cofre")
            .set_file_name(&nome)
            .add_filter("KeePass", &["kdbx"])
            .blocking_save_file()
            .and_then(|f| f.into_path().ok())
        else {
            return Ok(None);
        };
        c.exportar(&destino).map_err(super::err)?;
        Ok(Some(destino.to_string_lossy().into_owned()))
    })
    .await
}
