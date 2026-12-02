//! Servidores vinculados às sessões e terminais, e os "Comandos permitidos ao agente".
//! A lista atualizada chega no evento `servers-changed`.
use super::{blocking, err};
use crate::state::AppCtx;
use argus_core::agents::segundo_plano::{BackgroundTask, BackgroundTaskState, Origem, Tipo};
use argus_core::procs::{self, OwnedProc, Owner, ServerInfo};
use std::path::PathBuf;
use tauri::State;

/// Id do servidor no painel de segundo plano. O PID não serve sozinho: o
/// sistema reaproveita número de processo, e duas execuções diferentes acabariam
/// na mesma linha. O instante em que subiu desempata.
fn id_servidor(pid: u32, desde: u64) -> String {
    format!("servidor:{pid}:{desde}")
}

/// Servidores em execução rastreados (de sessões e terminais).
#[tauri::command]
pub async fn servers_list() -> Result<Vec<ServerInfo>, String> {
    Ok(procs::tracker().servers())
}

/// Servidores de um dono (sessão ou terminal).
#[tauri::command]
pub async fn servers_of(owner: Owner) -> Result<Vec<ServerInfo>, String> {
    Ok(procs::tracker().servers_of(owner))
}

/// Processos vivos de um dono (tarefas em segundo plano da sessão), sem a raiz.
#[tauri::command]
pub async fn owner_processes(owner: Owner) -> Result<Vec<OwnedProc>, String> {
    blocking(move || Ok(procs::tracker().processes_of(owner))).await
}

/// Derruba um servidor (o processo e os filhos). Devolve a lista atualizada.
#[tauri::command]
pub async fn server_kill(ctx: State<'_, AppCtx>, pid: u32) -> Result<Vec<ServerInfo>, String> {
    let orch = ctx.orch.clone();
    blocking(move || {
        procs::tracker().kill(pid).map_err(err)?;
        // Derrubado por quem mandou: cancelado, não "falhou".
        orch.painel().encerrar_processo(
            pid,
            BackgroundTaskState::Cancelled,
            "derrubado pelo usuário",
            argus_core::mural::agora(),
        );
        Ok(procs::tracker().servers())
    })
    .await
}

/// Derruba todos os servidores de um dono. Devolve quantos foram derrubados.
#[tauri::command]
pub async fn servers_stop_all(owner: Owner) -> Result<usize, String> {
    blocking(move || Ok(procs::tracker().stop_all(owner))).await
}

/// Reinicia um servidor com a mesma linha de comando. Devolve o novo PID.
///
/// É aqui que um servidor entra no painel de segundo plano: foi o Argus que o
/// subiu. O servidor apenas detectado pelo rastreador continua fora — atribuí-lo
/// ao Argus seria a heurística que o 4.3 manda não fazer.
#[tauri::command]
pub async fn server_restart(ctx: State<'_, AppCtx>, server: ServerInfo) -> Result<u32, String> {
    let orch = ctx.orch.clone();
    blocking(move || {
        let pid = procs::restart(&server).map_err(err)?;
        let agora = argus_core::mural::agora();
        let mut t = BackgroundTask::nova(id_servidor(pid, agora), None, Tipo::Servidor, Origem::Argus, agora)
            .no_processo(pid)
            .resumindo(server.name.clone())
            .com_metadata(serde_json::json!({ "porta": server.port, "reiniciado": true }));
        if let Some(cwd) = &server.cwd {
            t = t.no_projeto(cwd.to_string_lossy());
        }
        orch.painel().registrar(t);
        Ok(pid)
    })
    .await
}

/// Padrões de comando liberados ao agente no projeto (viram `--allowedTools`).
#[tauri::command]
pub async fn allowed_commands_get(project: PathBuf) -> Result<Vec<String>, String> {
    blocking(move || Ok(procs::allowed_commands(&project))).await
}

/// Salva os comandos permitidos do projeto (vale a partir do próximo turno).
#[tauri::command]
pub async fn allowed_commands_set(project: PathBuf, commands: Vec<String>) -> Result<Vec<String>, String> {
    blocking(move || {
        procs::set_allowed_commands(&project, commands).map_err(err)?;
        Ok(procs::allowed_commands(&project))
    })
    .await
}

/// Uso de CPU/memória/GPU por dono (árvore do agente, filhos e servidores).
#[tauri::command]
pub async fn owners_usage(gpu: bool) -> Result<Vec<argus_core::usage::OwnerUsage>, String> {
    blocking(move || Ok(argus_core::usage::usage_all(gpu))).await
}
