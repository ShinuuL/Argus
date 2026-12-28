//! Argus (Tauri 2): janela principal + comandos que expõem o `argus-core` à interface.
//!
//! A interface (React/TypeScript, em `src/`) chama os comandos de `commands/*` e
//! recebe eventos (ver `events.rs`). Toda a lógica de negócio fica no `argus-core`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod events;
mod palette_key;
mod ponte;
mod state;

use commands::*;
use tauri::Manager;

/// Com o driver da NVIDIA, o renderizador DMA-BUF do WebKitGTK não apresenta
/// quadro novo enquanto não chega um evento de entrada: a conversa recebe os
/// eventos do agente, mas a tela fica parada até o próximo clique ou tecla (e o
/// `requestAnimationFrame` que junta os deltas não roda). Sem DMA-BUF o WebKit
/// desenha por memória compartilhada. Quem já definiu a variável decide.
#[cfg(target_os = "linux")]
fn webkit_sem_dmabuf() {
    const VAR: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
    if std::env::var_os(VAR).is_none() && std::path::Path::new("/proc/driver/nvidia/version").exists() {
        std::env::set_var(VAR, "1");
    }
}

#[cfg(not(target_os = "linux"))]
fn webkit_sem_dmabuf() {}

/// A ilha flutuante precisa escolher a própria posição e ficar sempre no topo.
/// No Wayland nativo o compositor (KWin) ignora as duas coisas numa janela
/// comum; numa superfície do gtk-layer-shell, não (ver `commands/camada.rs`).
/// Sem a biblioteca, ou no GNOME, numa sessão Wayland o Argus sobe pelo XWayland. Quem já definiu `GDK_BACKEND` decide, e
/// `ARGUS_WAYLAND=1` mantém o Wayland nativo (a ilha perde posição e topo).
/// Marca que o `GDK_BACKEND` foi posto pelo Argus, para tirar depois.
static BACKEND_POSTO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// A janela ficou no Wayland nativo. Ali posição de janela e do ponteiro não
/// valem (o compositor não informa), e a ilha não deve decidir nada por elas.
pub(crate) static WAYLAND_NATIVO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "linux")]
fn backend_da_ilha() {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"));
    let sem_x11 = std::env::var_os("DISPLAY").is_none();
    // Com o gtk-layer-shell a ilha se posiciona sozinha no Wayland nativo (KDE,
    // Hyprland, Sway…), como no coucou, e o app não precisa do XWayland. O
    // GNOME não tem layer-shell: lá segue o XWayland. `ARGUS_ILHA_X11=1` força
    // o caminho antigo.
    let gnome = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_ascii_uppercase().contains("GNOME"));
    let camada = wayland && !gnome && std::env::var_os("ARGUS_ILHA_X11").is_none() && commands::ilha::camada_disponivel();
    if wayland && !sem_x11 && !camada && std::env::var_os("GDK_BACKEND").is_none() && std::env::var_os("ARGUS_WAYLAND").is_none() {
        std::env::set_var("GDK_BACKEND", "x11");
        BACKEND_POSTO.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let x11 = std::env::var("GDK_BACKEND").is_ok_and(|v| v.split(',').next().is_some_and(|b| b.trim() == "x11"));
    WAYLAND_NATIVO.store(wayland && !x11, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(target_os = "linux"))]
fn backend_da_ilha() {}

fn main() {
    // Aberto por um shell (Git Bash, `npm run tauri dev`), o Argus herda `PWD` e
    // `OLDPWD` apontando para a pasta de onde foi chamado. Os processos filhos
    // (agentes, terminais) herdariam o valor, e há CLI que confia nele em vez do
    // diretório real. Aqui ainda não existe nenhuma outra thread.
    // Build de depuração (cópia de desenvolvimento) usa a pasta de dados `argus-dev`,
    // separada das sessões de verdade do app instalado.
    if cfg!(debug_assertions) && std::env::var_os(argus_core::paths::PROFILE_VAR).is_none() {
        std::env::set_var(argus_core::paths::PROFILE_VAR, "dev");
    }
    std::env::remove_var("PWD");
    std::env::remove_var("OLDPWD");
    // No Linux, aberto pelo menu, o PATH é o da sessão gráfica: sem o que o
    // shell de login acrescenta, os agentes não acham cargo, node etc.
    argus_core::login_path::apply();
    webkit_sem_dmabuf();
    backend_da_ilha();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // O GTK já leu o GDK_BACKEND; os agentes e terminais não devem herdá-lo
            // (um app gráfico aberto por eles iria parar no XWayland também).
            if BACKEND_POSTO.load(std::sync::atomic::Ordering::Relaxed) {
                std::env::remove_var("GDK_BACKEND");
            }
            let handle = app.handle().clone();
            // O orquestrador e o auto-work usam `tokio::spawn`: criamos dentro do runtime.
            let ctx = tauri::async_runtime::block_on(async { state::AppCtx::new() });
            // MCP do Screen-Mirror nos agentes (pela variável ou pasta salva; a pasta
            // raiz entra quando for aberta).
            ctx.mirror.sync_agent_mcp(None);
            // Pre-warm das CLIs fora do caminho do primeiro pedido: `claude
            // --help` e `opencode models` não devem entrar na latência da
            // primeira mensagem. Em `spawn_blocking` porque as duas chamadas
            // são síncronas e podem levar segundos. Falha é silenciosa: o turno
            // segue com o padrão da CLI.
            let warm = ctx.providers.clone();
            tauri::async_runtime::spawn(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    for p in warm {
                        p.warmup();
                    }
                })
                .await;
            });
            app.manage(ctx);
            // Cofres: trancam sozinhos (ferramenta em 5 min, pessoal em 2). A
            // tela percebe pelo status que consulta de tempos em tempos.
            let cofre = app.state::<state::AppCtx>().cofre.clone();
            let pessoal = app.state::<state::AppCtx>().cofre_pessoal.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    cofre.trancar_se_ocioso(cofre.ociosidade());
                    pessoal.trancar_se_ocioso(pessoal.ociosidade());
                }
            });
            // Publicação do Tailscale que uma execução anterior deixou ligada (crash).
            std::thread::spawn(argus_core::tailscale::cleanup_stale);
            // Skill `estilos-ui` (catálogo de estilos e mockups na Prévia) nas
            // pastas de skills das CLIs que existem; só regrava a versão do Argus.
            std::thread::spawn(|| {
                for (dir, r) in argus_core::estilos_ui::instalar() {
                    match r {
                        Ok(argus_core::estilos_ui::Instalacao::EmDia) => {}
                        Ok(estado) => eprintln!("skill estilos-ui em {}: {estado:?}", dir.display()),
                        Err(e) => eprintln!("skill estilos-ui em {}: {e}", dir.display()),
                    }
                }
            });
            // Skill `caracterizar` (testes que congelam o comportamento), mesma regra.
            std::thread::spawn(|| {
                for (dir, r) in argus_core::caracterizacao::instalar() {
                    match r {
                        Ok(argus_core::caracterizacao::Instalacao::EmDia) => {}
                        Ok(estado) => eprintln!("skill caracterizar em {}: {estado:?}", dir.display()),
                        Err(e) => eprintln!("skill caracterizar em {}: {e}", dir.display()),
                    }
                }
            });
            // Scripts de desenvolvimento (trilha, pendências, logs, mapa,
            // memória...) em `<dados>/scripts`, para a instalação não depender
            // do repositório. Só regrava o que mudou.
            std::thread::spawn(|| {
                if let Some((dir, r)) = argus_core::scripts_dev::instalar() {
                    match r {
                        Ok(argus_core::scripts_dev::Instalacao::EmDia) => {}
                        Ok(estado) => eprintln!("scripts em {}: {estado:?}", dir.display()),
                        Err(e) => eprintln!("scripts em {}: {e}", dir.display()),
                    }
                }
            });
            events::start_orchestrator_forwarder(&handle);
            events::start_servers_forwarder(&handle);
            commands::runs::start_watcher(&handle);
            // Tarefas agendadas: a primeira volta recupera o que venceu com o app fechado.
            // O agendador usa `tokio::spawn`: liga dentro do runtime (fora dele o app
            // entrava em pânico ao abrir: "there is no reactor running").
            tauri::async_runtime::block_on(async { commands::schedules::start(&handle) });
            // Aberto pelo "Iniciar com o Windows": começa minimizado.
            if std::env::args().any(|a| a == commands::schedules::MINIMIZED_ARG) {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.minimize();
                }
            }
            // Ctrl+K também com o foco num iframe (espelhamento do celular).
            if let Some(w) = app.get_webview_window("main") {
                palette_key::hook(&w);
            }
            // Ilha flutuante: janela transparente, sempre no topo, sem roubar foco.
            if let Err(e) = commands::ilha::create(&handle) {
                eprintln!("ilha: {e}");
            }
            // Ponte de validação (ARGUS_PONTE): deixa um script operar a janela.
            ponte::start(&handle);
            // Pasta raiz do início: ARGUS_ROOT (útil para testes) ou a última
            // escolhida pelo usuário, se ainda existir.
            if let Some((dir, origem)) = workspace::startup_root(&handle) {
                if let Err(e) = workspace::open_root(&handle, dir) {
                    eprintln!("{origem}: {e}");
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // workspace
            workspace::workspace_pick_root,
            workspace::workspace_create_project,
            workspace::workspace_open_root,
            workspace::workspace_current,
            workspace::workspace_scan,
            workspace::workspace_refresh,
            // monitor
            monitor::monitor_status,
            monitor::monitor_statuses,
            monitor::monitor_watch,
            monitor::monitor_unwatch,
            // fs
            fs::fs_read_file,
            fs::fs_write_file,
            fs::editor_settings_read,
            fs::editor_settings_write,
            fs::fs_list_dir,
            fs::fs_stat,
            fs::project_checklist,
            // pty
            pty::pty_spawn,
            pty::pty_write,
            pty::pty_resize,
            pty::pty_kill,
            pty::pty_list,
            pty::pty_default_shell,
            // agentes e tarefas
            agents::agents_providers,
            agents::agents_login_status,
            agents::claude_pasta_confiada,
            agents::claude_confiar_pasta,
            agents::caracterizacao_aprovar,
            agents::caracterizacao_conferir,
            agents::agents_login_command,
            agents::agents_models,
            agents::workmode_get,
            agents::workmode_set,
            agents::isolation_check,
            agents::permissions_get,
            agents::permissions_set,
            agents::permission_mode_set,
            agents::autocompact_get,
            agents::task_idle_secs,
            agents::autocompact_set,
            agents::permissions_allow_denied,
            agents::task_set_model,
            agents::task_set_title,
            agents::task_restore_auto_title,
            agents::task_retitle,
            agents::task_shell,
            agents::rate_limits,
            agents::mural_list,
            agents::notify_user,
            agents::mcp_list,
            agents::busca_conteudo,
            agents::projeto_contexto,
            agents::plugins_list,
            agents::plugin_set,
            agents::mcp_add,
            agents::mcp_remove,
            agents::reminders_get,
            agents::reminders_set,
            agents::rate_limit_previsao,
            agents::claude_agents_list,
            agents::claude_sessions_list,
            agents::claude_session_attach_command,
            agents::claude_session_action,
            agents::task_panel,
            agents::background_tasks,
            agents::background_all,
            agents::bg_history_days_get,
            agents::bg_history_days_set,
            agents::task_fork,
            agents::task_effort,
            agents::task_limits,
            agents::task_set_limits,
            agents::task_set_effort,
            agents::task_brief,
            agents::task_set_brief,
            agents::task_todos,
            agents::task_set_todos,
            agents::task_set_access,
            agents::task_checkpoints,
            agents::task_restore_checkpoint,
            agents::task_revert_file,
            agents::task_revert_hunk,
            agents::task_set_provider,
            agents::tasks_list,
            agents::tasks_archive,
            agents::task_get,
            agents::task_create,
            agents::chat_geral_dir,
            agents::task_cancel,
            agents::task_acp_answer,
            agents::task_permission_answer,
            agents::task_claude_ask_answer,
            agents::task_claude_mcp_status,
            agents::task_reply,
            agents::task_steer,
            agents::task_compacting,
            agents::task_answer_ask,
            caveman::caveman_status,
            caveman::caveman_compress,
            // imagens (fallback pago do Google AI Studio, chave no ambiente ou na tela)
            imagem::imagem_status,
            imagem::imagem_chave_definir,
            imagem::imagem_chave_limpar,
            imagem::imagem_gerar,
            imagem::imagem_listar,
            imagem::imagem_ler,
            agents::task_history,
            agents::task_subagents,
            agents::task_subagent_history,
            agents::task_diff,
            agents::task_apply,
            agents::task_create_pr,
            agents::task_discard,
            agents::task_delete,
            agents::task_delete_closed,
            extra_agents::task_subagent_times,
            // chat
            extra_chat::chat_project_files,
            extra_chat::chat_agents,
            extra_chat::chat_attachment_save,
            extra_chat::chat_pick_files,
            extra_chat::chat_attachment_from_path,
            extra_chat::chat_attachment_read,
            extra_chat::chat_attachments_cleanup,
            extra_chat::chat_agent_capabilities,
            extra_chat::chat_polish_prompt,
            extra_chat::polish_mode_get,
            extra_chat::polish_mode_set,
            extra_chat::chat_briefing_prompt,
            extra_chat::chat_briefing_missing,
            extra_chat::chat_teach_prompt,
            // auto-work
            autowork::autowork_get_settings,
            autowork::autowork_set_settings,
            autowork::autowork_all_settings,
            autowork::autowork_status,
            autowork::autowork_all_status,
            autowork::autowork_start,
            autowork::autowork_pause,
            autowork::autowork_resume,
            autowork::autowork_stop,
            // tarefas agendadas e inicialização
            schedules::schedules_list,
            schedules::schedules_save,
            schedules::schedules_set_enabled,
            schedules::schedules_delete,
            schedules::schedules_run_now,
            schedules::autostart_get,
            schedules::autostart_set,
            // servidores
            servers::servers_list,
            // builds e servidores de dev
            runs::runs_detect,
            runs::runs_detect_all,
            runs::runs_prepare,
            runs::runs_list,
            runs::runs_history,
            runs::runs_stop,
            runs::runs_remembered,
            runs::runs_open_folder,
            servers::servers_of,
            servers::owner_processes,
            servers::owners_usage,
            servers::server_kill,
            servers::servers_stop_all,
            servers::server_restart,
            servers::allowed_commands_get,
            servers::allowed_commands_set,
            // celulares (Screen-Mirror)
            devices::devices_status,
            devices::devices_start,
            devices::devices_stop,
            devices::devices_set_dir,
            devices::devices_set_agents,
            devices::devices_list,
            devices::devices_apks,
            devices::devices_install,
            // agentes e skills em arquivo
            agentdefs::agentdefs_list,
            agentdefs::agentdefs_save,
            agentdefs::agentdefs_delete,
            agentdefs::agentdefs_skills,
            agentdefs::agentdefs_skill_save,
            agentdefs::agentdefs_skill_delete,
            agentdefs::agentdefs_sync_md,
            agentdefs::agentdefs_slug,
            // dependências
            connections::connections_status,
            connections::connections_repo,
            connections::github_issues,
            // cofre de credenciais (só a janela alcança)
            cofre::cofre_status,
            cofre::cofre_criar,
            cofre::cofre_destrancar,
            cofre::cofre_cache_disponivel,
            cofre::cofre_destrancar_lembrado,
            cofre::cofre_trancar,
            cofre::cofre_listar,
            cofre::cofre_revelar,
            cofre::cofre_salvar,
            cofre::cofre_excluir,
            cofre::cofre_exportar,
            deps::deps_analyze,
            deps::deps_detect_missing_command,
            deps::deps_install_plan,
            // enxame
            agents::task_set_elenco,
            agents::task_elenco,
            // auditoria
            audit::audit_list,
            audit::audit_facets,
            audit::audit_verify,
            audit::audit_alerts,
            audit::audit_alerts_dismiss,
            audit::audit_retention_get,
            audit::audit_retention_set,
            audit::audit_anchor,
            audit::audit_export,
            audit::audit_record_status,
            audit::audit_record_start,
            audit::audit_record_stop,
            audit::audit_record_tick,
            audit::audit_record_reveal,
            // métricas
            metrics::metrics_report,
            metrics::metrics_today,
            metrics::metrics_usage_rows,
            metrics::metrics_usage_by_project,
            metrics::pricing_get,
            metrics::pricing_set,
            metrics::pricing_path,
            // remoto
            remote::remote_info,
            remote::remote_start,
            remote::remote_stop,
            remote::remote_regenerate_token,
            remote::remote_set_host,
            remote::remote_hosts,
            remote::remote_tailscale_status,
            // mídia
            media::media_system_current,
            media::media_system_art,
            media::media_system_command,
            media::media_pick_folder,
            media::media_scan_folder,
            media::media_local_play,
            media::media_local_toggle,
            media::media_local_stop,
            media::media_local_volume,
            media::media_ilha_current,
            // ilha flutuante
            ilha::ilha_monitor,
            ilha::ilha_monitores,
            ilha::ilha_geometria,
            ilha::ilha_focus,
            ilha::ilha_nav,
            ilha::ilha_reposicionar,
            ilha::ilha_manter_no_topo,
            ilha::ilha_aplicar_geometria,
            ilha::ilha_mover,
            ilha::ilha_area_clicavel,
            ilha::ilha_cursor_dentro,
            // janela flutuante das opções da conversa
            opcoes::opcoes_abrir,
            opcoes::opcoes_tarefa,
            opcoes::opcoes_acao,
            // mapa de qualidade e arquivos HTML (melhorias)
            qualidade::qualidade_varrer,
            qualidade::qualidade_escolher_pasta,
            qualidade::html_salvar,
            qualidade::html_abrir,
            qualidade::lixeira_varrer,
            qualidade::lixeira_limpar,
            // sistema
            system::system_usage,
            system::system_open_url,
            system::system_open_file,
            memory::memory_get,
            memory::memory_set_prefs,
            memory::memory_open_obsidian,
            system::system_confirm,
            system::window_snapshot,
            system::preview_plugin_status,
            system::preview_plugin_install,
            system::preview_mockups,
            system::preview_mockup_read,
            system::mockup_editor_serve,
            system::mockup_editor_stop,
            system::app_info,
            // ponte de validação
            ponte::ponte_ligada,
            ponte::ponte_resposta,
        ])
        .build(tauri::generate_context!())
        .expect("falha ao iniciar o Argus")
        .run(|app, event| {
            // Processos auxiliares não podem sobreviver à janela.
            if let tauri::RunEvent::Exit = event {
                if let Some(ctx) = app.try_state::<state::AppCtx>() {
                    ctx.mirror.stop();
                }
            }
        });
}
