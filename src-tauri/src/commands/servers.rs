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

/// PIDs de servidores que o próprio Argus subiu (reinício). Sem isto, um
/// servidor relançado por aqui cairia como `Externo` quando não descende da
/// árvore de uma sessão.
fn nossos() -> std::sync::MutexGuard<'static, std::collections::HashSet<u32>> {
    static N: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<u32>>> =
        std::sync::OnceLock::new();
    N.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Varreduras seguidas sem ver um servidor antes de dá-lo por encerrado. Um
/// ciclo só não basta: a varredura e o nascimento do processo se cruzam, e
/// fechar na primeira ausência é o "falso concluído" da 4.8.
const AUSENCIAS_ATE_FECHAR: u8 = 3;

/// Quantas varreduras seguidas cada servidor do painel ficou sem aparecer.
fn ausencias() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, u8>> {
    static A: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, u8>>> =
        std::sync::OnceLock::new();
    A.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Põe no painel os servidores que o rastreador vê e fecha os que sumiram.
///
/// O que desce da árvore de uma sessão é do Argus; o que só está rodando na
/// pasta é `Externo` — identificado, como o 4.3 manda, e não atribuído a ele.
/// O fim nunca é "concluído": servidor detectado não tem código de saída, e o
/// que o Argus sabe é só que parou de aparecer.
fn reconciliar_servidores(orch: &argus_core::agents::orchestrator::Orchestrator, vistos: &[ServerInfo]) {
    let painel = orch.painel();
    let agora = argus_core::mural::agora();
    for s in vistos {
        let origem = match s.source {
            _ if nossos().contains(&s.pid) => Origem::Argus,
            procs::ServerSource::Session => Origem::Argus,
            procs::ServerSource::Folder => Origem::Externo,
        };
        let mut t = BackgroundTask::nova(id_servidor(s.pid, s.started_at), None, Tipo::Servidor, origem, s.started_at)
            .no_processo(s.pid)
            .resumindo(s.name.clone())
            .com_metadata(serde_json::json!({ "porta": s.port, "vinculo": s.source.label() }));
        if let Some(cwd) = &s.cwd {
            t = t.no_projeto(cwd.to_string_lossy());
        }
        painel.registrar(t);
    }
    let presentes: std::collections::HashSet<String> =
        vistos.iter().map(|s| id_servidor(s.pid, s.started_at)).collect();
    let mut faltas = ausencias();
    let mut fechar = Vec::new();
    for t in painel.avulsas().iter().filter(|t| t.kind == Tipo::Servidor && t.status.ativa()) {
        if presentes.contains(&t.id) {
            faltas.remove(&t.id);
            continue;
        }
        let n = faltas.entry(t.id.clone()).or_insert(0);
        *n += 1;
        if *n >= AUSENCIAS_ATE_FECHAR {
            fechar.push(t.id.clone());
        }
    }
    for id in fechar {
        faltas.remove(&id);
        painel.mudar(None, &id, BackgroundTaskState::Unknown, "saiu da lista de servidores", agora);
    }
}

/// Servidores em execução rastreados (de sessões e terminais).
#[tauri::command]
pub async fn servers_list(ctx: State<'_, AppCtx>) -> Result<Vec<ServerInfo>, String> {
    let servers = procs::tracker().servers();
    reconciliar_servidores(&ctx.orch, &servers);
    Ok(servers)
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
#[tauri::command]
pub async fn server_restart(server: ServerInfo) -> Result<u32, String> {
    blocking(move || {
        let pid = procs::restart(&server).map_err(err)?;
        // Quem põe o servidor no painel é a varredura, com o instante real de
        // início — registrar aqui, com outro instante, criaria uma segunda
        // linha para o mesmo processo. O que fica guardado é só a origem: este
        // foi o Argus que subiu, mesmo que nasça fora da árvore de uma sessão.
        nossos().insert(pid);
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
