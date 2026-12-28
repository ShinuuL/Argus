/**
 * Uma função por comando do backend (src-tauri/src/commands/*).
 *
 * Todas devolvem Promise e rejeitam com uma string (mensagem em português
 * pronta para exibir). Use `errorMessage(e)` de `./util` no `catch`.
 */
import { invoke as invokeReal } from "@tauri-apps/api/core";
import { invokeDaGaleria } from "@/dev/galeria";
import { ensurePtyListeners, forgetPty, type OpcoesAcao } from "./events";

/**
 * Sem cenário de galeria escolhido isto é o `invoke` do Tauri, sem desvio
 * nenhum (ver src/dev/galeria.ts). É a única linha do app que sabe que a
 * galeria existe — o `__TAURI_INTERNALS__` do Tauri 2 vem lacrado e não dá
 * para embrulhar por fora.
 */
const invoke = invokeDaGaleria(invokeReal);
import type {
  HtmlAberto,
  QualidadeMapa,
  Lixo,
  Limpo,
  Mockup,
  MockupEditorInfo,
  PreviewPlugin,
  AuditExportResult,
  AuditFacets,
  AuditFilter,
  AuditAnchor,
  AuditAlert,
  AuditIntegrity,
  AuditPage,
  AuditRecording,
  BackgroundTask,
  CliAgent,
  CliSession,
  TaskPanel,
  RateLimitInfo,
  MuralClaim,
  AccessMode,
  AgentEvent,
  AppInfo,
  AutostartInfo,
  Schedule,
  AutoWorkEvent,
  AutoWorkSettings,
  CmdSpec,
  CommandSpec,
  DepIssue,
  DeviceList,
  Apk,
  MirrorStatus,
  DirEntry,
  RemoteExposure,
  FileStat,
  InstallPlan,
  LanAddr,
  LoginStatus,
  MediaCmd,
  MetricsReport,
  IsolationReport,
  MissingCommand,
  ModelInfo,
  MusicFolder,
  OwnedProc,
  Owner,
  Path,
  PermissionMode,
  PermissionsInfo,
  Pricing,
  Project,
  ProjectAutoWork,
  ProjectChanged,
  ProjectStatus,
  ProjectUsage,
  ProviderInfo,
  PtyId,
  PtySession,
  RemoteInfo,
  TailscaleStatus,
  RootInfo,
  ServerInfo,
  BuildRecord,
  DetectedCommand,
  PreparedRun,
  ProjectCommands,
  RememberedServer,
  RunInfo,
  SubagentInfo,
  SystemMedia,
  IlhaMonitor,
  IlhaGeometria,
  SystemUsage,
  Task,
  TaskId,
  TimeRange,
  TodayUsage,
  UsageRow,
  WorkMode,
  WorkModeInfo,
  Checklist,
  CavemanResult,
  CavemanStatus,
  CofreEntrada,
  CofreEstado,
  CofreGaveta,
  CofreRegistro,
  CofreResumo,
  Papel,
  ConteudoHit,
  PesoContexto,
} from "./types";

// ------------------------------------------------------------------ workspace

/** Abre o seletor de pasta do sistema; null se o usuário cancelar. */
export const workspacePickRoot = (): Promise<Path | null> => invoke("workspace_pick_root");

/** Cria uma pasta de projeto nova dentro da raiz aberta e devolve a raiz atualizada. */
export const workspaceCreateProject = (name: string): Promise<RootInfo> => invoke("workspace_create_project", { name });

/** Abre `path` como pasta raiz: varre projetos, liga o watcher e dispara `project-changed` por projeto. */
export const workspaceOpenRoot = (path: Path): Promise<RootInfo> => invoke("workspace_open_root", { path });

/** Pasta raiz já aberta no backend no início (ARGUS_ROOT ou a última escolhida), ou null. */
export const workspaceCurrent = (): Promise<RootInfo | null> => invoke("workspace_current");

/** Só varre uma pasta em busca de projetos, sem mudar a raiz atual. */
export const workspaceScan = (path: Path): Promise<Project[]> => invoke("workspace_scan", { path });

/** Varre de novo a raiz atual e recalcula o status git de todos os projetos; null sem raiz aberta. */
export const workspaceRefresh = (): Promise<RootInfo | null> => invoke("workspace_refresh");

// -------------------------------------------------------------------- monitor

/** Status git de um projeto (null se não for repositório). */
export const monitorStatus = (path: Path): Promise<ProjectStatus | null> => invoke("monitor_status", { path });

/** Status git de vários projetos de uma vez. */
export const monitorStatuses = (paths: Path[]): Promise<ProjectChanged[]> => invoke("monitor_statuses", { paths });

/** Troca o watcher para observar `paths` (mudanças chegam em `onProjectChanged`). */
export const monitorWatch = (paths: Path[]): Promise<void> => invoke("monitor_watch", { paths });

/** Desliga o watcher de arquivos. */
export const monitorUnwatch = (): Promise<void> => invoke("monitor_unwatch");

// ------------------------------------------------------------------------- fs

/** Lê um arquivo como texto UTF-8 (limite de 20 MB). */
export const fsReadFile = (path: Path): Promise<string> => invoke("fs_read_file", { path });

/** Check-list de pendências do projeto (PROXIMOS_PASSOS.md, PENDENCIAS.md ou TODO.md); null se não houver. */
export const projectChecklist = (project: Path): Promise<Checklist | null> => invoke("project_checklist", { project });

/** Grava o texto no arquivo, substituindo o conteúdo. */
export const fsWriteFile = (path: Path, content: string): Promise<void> => invoke("fs_write_file", { path, content });

/** Lista um diretório, pastas primeiro; sem `showHidden` oculta `.algo`, node_modules e target. */
export const fsListDir = (path: Path, showHidden = false): Promise<DirEntry[]> =>
  invoke("fs_list_dir", { path, showHidden });

/** Existência, tipo, tamanho e data de modificação de um caminho. */
/** `.argus/editor.json` do projeto ("" quando não existe). */
export const editorSettingsRead = (project: Path): Promise<string> => invoke("editor_settings_read", { project });
/** Grava `.argus/editor.json` (cria a pasta); "" apaga o arquivo. */
export const editorSettingsWrite = (project: Path, content: string): Promise<void> => invoke("editor_settings_write", { project, content });
export const fsStat = (path: Path): Promise<FileStat> => invoke("fs_stat", { path });

// ------------------------------------------------------------------------ pty

export interface PtySpawnOptions {
  /** Pasta inicial; vale sobre o `cwd` do comando. */
  cwd?: Path | null;
  /** Sem comando, abre o shell padrão. Aceita o `CommandSpec` de `agentsLoginCommand` e de `InstallPlan`. */
  command?: CmdSpec | CommandSpec | null;
  cols?: number;
  rows?: number;
}

/** Abre um terminal e devolve o id; a saída chega em `onPtyOutput(id)` (nada se perde antes de assinar). */
export async function ptySpawn(opts: PtySpawnOptions = {}): Promise<PtyId> {
  await ensurePtyListeners();
  return invoke("pty_spawn", {
    cwd: opts.cwd ?? null,
    command: opts.command ?? null,
    cols: opts.cols ?? null,
    rows: opts.rows ?? null,
  });
}

/** Envia texto digitado para o terminal. */
export const ptyWrite = (id: PtyId, data: string): Promise<void> => invoke("pty_write", { id, data });

/** Redimensiona o terminal (colunas x linhas). */
export const ptyResize = (id: PtyId, cols: number, rows: number): Promise<void> =>
  invoke("pty_resize", { id, cols, rows });

/** Encerra o processo do terminal e descarta os assinantes dele. */
export async function ptyKill(id: PtyId): Promise<void> {
  try {
    await invoke("pty_kill", { id });
  } finally {
    forgetPty(id);
  }
}

/** Terminais abertos no backend. */
export const ptyList = (): Promise<PtySession[]> => invoke("pty_list");

/** Shell padrão do sistema (pwsh, powershell ou $SHELL). */
export const ptyDefaultShell = (): Promise<CmdSpec> => invoke("pty_default_shell");

// -------------------------------------------------------------------- agentes

/** Provedores de agente disponíveis (claude, opencode). */
export const agentsProviders = (): Promise<ProviderInfo[]> => invoke("agents_providers");

/** Status de login de um provedor, perguntando à própria CLI (pode levar alguns segundos). */
export const agentsLoginStatus = (provider: string): Promise<LoginStatus> =>
  invoke("agents_login_status", { provider });

/** A pasta já foi confiada no Claude Code (`~/.claude.json`). */
export const claudePastaConfiada = (pasta: string): Promise<boolean> => invoke("claude_pasta_confiada", { pasta });
/** Confia na pasta como o diálogo de confiança da CLI; vale no próximo turno. */
export const claudeConfiarPasta = (pasta: string): Promise<void> => invoke("claude_confiar_pasta", { pasta });

/** Comando de login da CLI, para rodar num terminal (`ptySpawn({ command })`). */
export const agentsLoginCommand = (provider: string): Promise<CommandSpec> =>
  invoke("agents_login_command", { provider });

/** Todas as tarefas, inclusive as antigas do histórico. */
export const tasksList = (): Promise<Task[]> => invoke("tasks_list");

/** Uma tarefa pelo id (null se não existir). */
export const taskGet = (id: TaskId): Promise<Task | null> => invoke("task_get", { id });

/** Opções de uma conversa nova. */
export interface TaskCreateOptions {
  /** Modelo (null ou vazio = padrão da CLI). */
  model?: string | null;
  /** Modo de trabalho (ausente = o padrão do projeto). */
  mode?: WorkMode | null;
  /** Acesso desde o primeiro turno (ausente = normal). */
  access?: AccessMode | null;
}

/** Pasta do chat geral: conversa fora de projeto, com o disco todo legível (no claude, grava só na pasta pessoal). */
export const chatGeralDir = (): Promise<Path> => invoke("chat_geral_dir");

/** Cria uma tarefa (isolada num worktree, ou direto na pasta) e devolve o id; o andamento chega em `onOrch`. */
export const taskCreate = (project: Path, provider: string, prompt: string, opts: TaskCreateOptions = {}): Promise<TaskId> =>
  invoke("task_create", { project, provider, prompt, model: opts.model || null, mode: opts.mode ?? null, access: opts.access ?? null });

/** Troca o modelo da tarefa (null = padrão da CLI); vale a partir do próximo turno. */
export type Effort = "low" | "medium" | "high" | "xhigh" | "max";
export interface Todo {
  text: string;
  done: boolean;
}
export interface Reminder {
  id: string;
  /** O que fazer. */
  text: string;
  /** Hora do compromisso (ms desde 1970). */
  at: number;
  /** Quantos minutos antes avisar. */
  before: number;
  /** Já avisou. */
  fired: boolean;
}
/**
 * Últimos limites de uso do plano (um por janela), já sem janela vencida.
 *
 * O comando devolve o conteúdo direto. Versões antigas gravavam o evento
 * inteiro (`{"RateLimit": …}`) e o `rate_limits` tolera isso ao ler do banco,
 * mas aqui já chega desembrulhado.
 */
export const rateLimits = (): Promise<RateLimitInfo[]> => invoke<RateLimitInfo[]>("rate_limits");

/** Previsão do fim da janela de 5 h no ritmo recente; `null` sem dados suficientes. */
export interface RateLimitPrevisao {
  acaba_em: number;
  utilization: number;
  ritmo_por_hora: number;
}
export const rateLimitPrevisao = (): Promise<RateLimitPrevisao | null> =>
  invoke<RateLimitPrevisao | null>("rate_limit_previsao");

/** Busca no índice FTS5 do conteúdo (pedidos e respostas); `projeto` filtra. */
export const buscaConteudo = (consulta: string, projeto?: string | null): Promise<ConteudoHit[]> =>
  invoke<ConteudoHit[]>("busca_conteudo", { consulta, projeto: projeto ?? null });

/** Peso do contexto de um projeto (regras, memória, skills, MCP). */
export const projetoContexto = (project: string): Promise<PesoContexto> =>
  invoke<PesoContexto>("projeto_contexto", { project });

/**
 * Mural de arquivos: quem está mexendo em quê agora.
 *
 * Retrato inicial para quem abre o painel no meio de um turno; depois disso as
 * anotações chegam ao vivo no evento `orch` (`{ Mural: … }`).
 */
export const muralList = (): Promise<MuralClaim[]> => invoke<MuralClaim[]>("mural_list");
export interface McpServer {
  name: string;
  target: string;
  status: "connected" | "needs_auth" | "failed" | "unknown";
  status_text: string;
  /** Conector da conta no claude.ai (não se remove pela CLI). */
  remote: boolean;
  /** "global", "project" ou vazio quando a CLI não diz de onde veio. */
  scope: string;
}

/** Servidores MCP de um provedor (ver `argus_core::mcp::McpDoProvedor`). */
export interface McpDoProvedor {
  provider: string;
  label: string;
  /** A CLI foi achada no PATH: adicionar e remover funcionam. */
  disponivel: boolean;
  erro: string | null;
  servidores: McpServer[];
}
export const mcpList = (project: Path | null): Promise<McpDoProvedor[]> => invoke("mcp_list", { project });
export const mcpAdd = (a: {
  provider: string;
  project: Path | null;
  scope: "global" | "project";
  name: string;
  transport: "stdio" | "http" | "sse";
  target: string;
  args: string[];
  env: string[];
  headers: string[];
}): Promise<string> => invoke("mcp_add", a);
export const mcpRemove = (a: { provider: string; project: Path | null; scope: string; name: string }): Promise<string> =>
  invoke("mcp_remove", a);
export interface Plugin {
  /** "nome@marketplace". */
  id: string;
  version: string;
  scope: string;
  enabled: boolean;
  mcp_servers: string[];
}
export const pluginsList = (): Promise<Plugin[]> => invoke("plugins_list");
export const pluginSet = (id: string, enabled: boolean): Promise<string> => invoke("plugin_set", { id, enabled });
export const notifyUser = (title: string, body: string): Promise<void> => invoke("notify_user", { title, body });
export const remindersGet = (): Promise<Reminder[]> => invoke<string>("reminders_get").then((s) => JSON.parse(s) as Reminder[]);
export const remindersSet = (list: Reminder[]): Promise<void> => invoke("reminders_set", { data: JSON.stringify(list) });

export interface Limits {
  max_budget_usd: number | null;
  fallback_model: string | null;
}
export const taskLimits = (id: TaskId): Promise<Limits> => invoke("task_limits", { id });
export const taskSetLimits = (id: TaskId, limits: Limits): Promise<void> => invoke("task_set_limits", { id, limits });
/** Ramifica a conversa; devolve o id da tarefa nova. */
export const taskFork = (id: TaskId): Promise<TaskId> => invoke("task_fork", { id });
/** Arquiva/desarquiva várias sessões de uma vez; devolve quantas mudaram. */
export const tasksArchive = (ids: TaskId[], archived: boolean): Promise<number> =>
  invoke("tasks_archive", { ids, archived });
export const taskEffort = (id: TaskId): Promise<Effort | null> => invoke("task_effort", { id });
export const taskSetEffort = (id: TaskId, effort: Effort | null): Promise<void> => invoke("task_set_effort", { id, effort });

/** "Resumir a resposta" da conversa: resposta final curta e didática. */
export const taskBrief = (id: TaskId): Promise<boolean> => invoke("task_brief", { id });
export const taskSetBrief = (id: TaskId, on: boolean): Promise<void> => invoke("task_set_brief", { id, on });
export const taskTodos = (id: TaskId): Promise<Todo[]> => invoke("task_todos", { id });
export const taskSetTodos = (id: TaskId, todos: Todo[]): Promise<Todo[]> => invoke("task_set_todos", { id, todos });

export const taskSetModel = (id: TaskId, model: string | null): Promise<void> =>
  invoke("task_set_model", { id, model: model || null });

/** Renomeia a sessão; `null` ou vazio volta ao título tirado do primeiro pedido. */
export const taskSetTitle = (id: TaskId, title: string | null): Promise<void> =>
  invoke("task_set_title", { id, title: title?.trim() || null });

/** Gera um nome curto para a sessão com o titler (sobrescreve o título atual). */
/** "Voltar ao nome automático": devolve o último nome do titler; `false` se a conversa nunca teve um. */
export const taskRestoreAutoTitle = (id: TaskId): Promise<boolean> => invoke("task_restore_auto_title", { id });
export const taskRetitle = (id: TaskId): Promise<void> => invoke("task_retitle", { id });
/** Roda no shell da pasta da conversa o comando digitado com "!" (sem a IA); a saída entra no chat. */
export const taskShell = (id: TaskId, command: string): Promise<boolean> => invoke("task_shell", { id, command });

/** Caracterização: aprova o comando de `.argus/caracterizacao.json` neste projeto e confere. */
export const caracterizacaoAprovar = (id: TaskId, digital?: string): Promise<void> =>
  invoke("caracterizacao_aprovar", { id, digital: digital || null });

/** Caracterização: roda a conferência de novo (o resultado chega como evento). */
export const caracterizacaoConferir = (id: TaskId): Promise<void> => invoke("caracterizacao_conferir", { id });

/** Troca o modo de acesso da conversa (Planejar / normal / Bypass); vale a partir do próximo turno. */
/** Pedidos da tarefa com ponto de retorno (1 = o primeiro pedido). */
export const taskCheckpoints = (id: TaskId): Promise<number[]> => invoke("task_checkpoints", { id });

/** Volta a pasta ao estado de antes do pedido `n`; devolve quantos arquivos novos foram apagados. */
export const taskRestoreCheckpoint = (id: TaskId, n: number): Promise<number> => invoke("task_restore_checkpoint", { id, n });

export const taskSetAccess = (id: TaskId, access: AccessMode): Promise<void> =>
  invoke("task_set_access", { id, access });

/** Troca o agente (provedor) da tarefa, com o turno parado; o próximo turno leva o resumo da conversa. */
export const taskSetProvider = (id: TaskId, provider: string): Promise<void> =>
  invoke("task_set_provider", { id, provider });

/** Modelos que a CLI do provedor aceita (sem gastar tokens; a lista fica em memória no backend). */
export const agentsModels = (provider: string, refresh = false): Promise<ModelInfo[]> =>
  invoke("agents_models", { provider, refresh });

/** Preferências de modo de trabalho; com `project`, inclui a do projeto e o que vale para ele. */
export const workmodeGet = (project?: Path | null): Promise<WorkModeInfo> =>
  invoke("workmode_get", { project: project ?? null });

/** Grava a preferência geral (`project` null) ou a do projeto; `mode` null apaga a do projeto. */
export const workmodeSet = (project: Path | null, mode: WorkMode | null): Promise<void> =>
  invoke("workmode_set", { project, mode });

/** Conjunto padrão de comandos liberados e as preferências dos níveis de git (geral e do projeto). */
export const permissionsGet = (project?: Path | null): Promise<PermissionsInfo> =>
  invoke("permissions_get", { project: project ?? null });

/** Liga/desliga um nível no geral (`project` null) ou no projeto; `on` null apaga a preferência. */
export const permissionsSet = (project: Path | null, level: "local" | "remote" | "build", on: boolean | null): Promise<void> =>
  invoke("permissions_set", { project, level, on });

/** Grava o modo de permissão no geral (`project` null) ou no projeto; `mode` null apaga a do projeto. */
/** Limite de contexto (tokens) para compactar antes do próximo turno; 0 = desligado. */
export const autocompactGet = (): Promise<number> => invoke("autocompact_get");
/** Segundos desde a última atividade gravada da conversa (null = sem histórico). */
export const taskIdleSecs = (id: TaskId): Promise<number | null> => invoke("task_idle_secs", { id });
export const autocompactSet =(tokens: number | null): Promise<void> => invoke("autocompact_set", { tokens });
export const permissionModeSet = (project: Path | null, mode: PermissionMode | null): Promise<void> =>
  invoke("permission_mode_set", { project, mode });

/** Acrescenta um comando negado à lista de comandos permitidos do projeto; devolve a lista. */
export const permissionsAllowDenied = (project: Path, tool: string, command: string): Promise<string[]> =>
  invoke("permissions_allow_denied", { project, tool, command });

/** O que a cópia isolada do projeto não teria (não versionados, ignorados, não commitados, caminhos citados). */
export const isolationCheck = (project: Path, prompt: string): Promise<IsolationReport> =>
  invoke("isolation_check", { project, prompt });

/** Cancela o turno em andamento da tarefa. */
export const taskCancel = (id: TaskId): Promise<void> => invoke("task_cancel", { id });

/** Responde a uma pergunta ACP pendente, sem criar novo turno. */
export const taskAcpAnswer = (
  id: TaskId,
  request: string,
  groups: string[][],
  extras: string[],
): Promise<void> => invoke("task_acp_answer", { id, request, groups, extras });

/** Responde a um pedido de permissão do Claude (control_request), sem novo turno. */
export const taskPermissionAnswer = (id: TaskId, request: string, allow: boolean): Promise<void> =>
  invoke("task_permission_answer", { id, request, allow });

/** Responde a um AskUserQuestion do Claude (control_request), com `answers`. */
export const taskClaudeAskAnswer = (id: TaskId, request: string, answers: unknown): Promise<void> =>
  invoke("task_claude_ask_answer", { id, request, answers });

/** Estado dos servidores MCP da conversa Claude aberta; o resumo também vai para o chat. */
export const taskClaudeMcpStatus = (id: TaskId): Promise<string> => invoke("task_claude_mcp_status", { id });

/** Responde ao agente: novo turno na mesma sessão da CLI. */
export const taskReply = (id: TaskId, message: string): Promise<void> => invoke("task_reply", { id, message });
/** Entrega a mensagem ao turno em andamento; `false` = não deu (agente parado ou sem suporte), vai para a fila. */
/** Motivo da compactação em andamento (`size` ou `idle`); `null` sem compactação. */
export const taskCompacting = (id: TaskId): Promise<string | null> => invoke("task_compacting", { id });
export const taskSteer = (id: TaskId, message: string): Promise<boolean> => invoke("task_steer", { id, message });

/**
 * Responde a partir de um cartão de pergunta. O agente recebe `message` igual
 * ao `taskReply`; o que muda é o registro: as escolhas voltam para o cartão em
 * vez de virarem um balão de fala do usuário.
 */
export const taskAnswerAsk = (id: TaskId, message: string, picked: string[][], extra: string[]): Promise<void> =>
  invoke("task_answer_ask", { id, message, picked, extra });

/** O caveman está instalado? */
export const cavemanStatus = (): Promise<CavemanStatus> => invoke("caveman_status");

/** Comprime um trecho com o CLI real e devolve original + comprimido. */
export const cavemanCompress = (text: string): Promise<CavemanResult> =>
  invoke("caveman_compress", { text });

// ------------------------------------------------ imagens (Google AI Studio)

/** A chave está no ambiente ou na tela? Nunca devolve o valor da chave. */
export const imagemStatus = (): Promise<import("./types").ImagemStatus> => invoke("imagem_status");

/** Guarda a chave colada na tela só na memória, até o Argus reiniciar. */
export const imagemChaveDefinir = (key: string): Promise<void> => invoke("imagem_chave_definir", { key });

/** Esquece a chave da tela; a variável de ambiente continua valendo. */
export const imagemChaveLimpar = (): Promise<void> => invoke("imagem_chave_limpar");

/** Gera uma imagem com a chave do Google AI Studio (fallback pago, só sob pedido). */
export const imagemGerar = (prompt: string): Promise<import("./types").ImagemGerada> =>
  invoke("imagem_gerar", { prompt });

/** Galeria local, mais recente primeiro. */
export const imagemListar = (): Promise<import("./types").ImagemArquivo[]> => invoke("imagem_listar");

/** Lê uma imagem da galeria para miniatura/lightbox (caminho validado no Rust). */
export const imagemLer = (path: Path): Promise<import("./types").ImagemDados> => invoke("imagem_ler", { path });

/** Eventos gravados da tarefa (vazio se o histórico estiver desligado). */
export const taskHistory = (id: TaskId): Promise<AgentEvent[]> => invoke("task_history", { id });

/** Subagentes criados pela tarefa (visão somente leitura), na ordem em que nasceram. */
export const taskSubagents = (id: TaskId): Promise<SubagentInfo[]> => invoke("task_subagents", { id });

/** Eventos internos de um subagente da tarefa (`subagent` = `SubagentInfo.id`). */
export const taskSubagentHistory = (id: TaskId, subagent: string): Promise<AgentEvent[]> =>
  invoke("task_subagent_history", { id, subagent });

/** Diff da tarefa: o do worktree (isolada) ou o da pasta em relação ao último commit (direta). "" = sem alterações. */
export const taskDiff = (id: TaskId): Promise<string> => invoke("task_diff", { id });

/** Rejeita as alterações da tarefa num arquivo (caminho do diff): volta ao último commit ou apaga o arquivo novo. */
export const taskRevertFile = (id: TaskId, path: string): Promise<void> => invoke("task_revert_file", { id, path });

/** Rejeita um trecho do diff de um arquivo (`hunk` = a linha "@@ -a,b +c,d @@"). */
export const taskRevertHunk = (id: TaskId, path: string, hunk: string): Promise<void> =>
  invoke("task_revert_hunk", { id, path, hunk });

/** Aplica as alterações da tarefa no projeto. */
export const taskApply = (id: TaskId): Promise<void> => invoke("task_apply", { id });

/** Descarta as alterações da tarefa e remove o worktree. */
/** Commita, envia a branch da sessão isolada e abre o PR; devolve a URL. */
export const taskCreatePr = (id: TaskId, title: string): Promise<string> => invoke("task_create_pr", { id, title });
export const taskDiscard = (id: TaskId): Promise<void> => invoke("task_discard", { id });

/**
 * Exclui a sessão: cancela o turno, remove worktree e branch (modo isolado), apaga
 * a tarefa e o histórico. O consumo continua nas métricas. Chega `Removed` em `onOrch`.
 */
export const taskDelete = (id: TaskId): Promise<void> => invoke("task_delete", { id });

/** Exclui as sessões encerradas (aplicadas ou descartadas) do projeto; devolve quantas. */
export const taskDeleteClosed = (project: Path): Promise<number> => invoke("task_delete_closed", { project });

// ------------------------------------------------------------------ auto-work

/** Configuração do auto-work de um projeto (padrões se nunca foi salva). */
export const autoworkGetSettings = (project: Path): Promise<AutoWorkSettings> =>
  invoke("autowork_get_settings", { project });

/** Salva a configuração do auto-work do projeto e devolve o que ficou gravado. */
export const autoworkSetSettings = (project: Path, settings: AutoWorkSettings): Promise<AutoWorkSettings> =>
  invoke("autowork_set_settings", { project, settings });

/** Configurações de auto-work salvas de todos os projetos. */
export const autoworkAllSettings = (): Promise<ProjectAutoWork[]> => invoke("autowork_all_settings");

/** Progresso do auto-work de uma tarefa (null se nunca rodou). */
export const autoworkStatus = (task: TaskId): Promise<AutoWorkEvent | null> => invoke("autowork_status", { task });

/** Progresso de todas as execuções de auto-work. */
export const autoworkAllStatus = (): Promise<AutoWorkEvent[]> => invoke("autowork_all_status");

/** Inicia ou reinicia o auto-work numa tarefa; false se não foi possível. */
export const autoworkStart = (task: TaskId): Promise<boolean> => invoke("autowork_start", { task });

/** Pausa o auto-work (o turno atual termina). */
export const autoworkPause = (task: TaskId): Promise<boolean> => invoke("autowork_pause", { task });

/** Retoma o auto-work pausado. */
export const autoworkResume = (task: TaskId): Promise<boolean> => invoke("autowork_resume", { task });

/** Para o auto-work da tarefa. */
export const autoworkStop = (task: TaskId): Promise<boolean> => invoke("autowork_stop", { task });

// ----------------------------------------------------------------- servidores

/** Servidores em execução abertos por sessões e terminais. */
export const serversList = (): Promise<ServerInfo[]> => invoke("servers_list");

/** Servidores de um dono (sessão ou terminal). */
export const serversOf = (owner: Owner): Promise<ServerInfo[]> => invoke("servers_of", { owner });

/** Processos vivos de um dono (tarefas em segundo plano da sessão). */
export const ownerProcesses = (owner: Owner): Promise<OwnedProc[]> => invoke("owner_processes", { owner });

/** Derruba um servidor (processo e filhos) e devolve a lista atualizada. */
export const serverKill = (pid: number): Promise<ServerInfo[]> => invoke("server_kill", { pid });

/** Derruba todos os servidores de um dono; devolve quantos caíram. */
export const serversStopAll = (owner: Owner): Promise<number> => invoke("servers_stop_all", { owner });

/** Reinicia um servidor com a mesma linha de comando; devolve o novo PID. */
export const serverRestart = (server: ServerInfo): Promise<number> => invoke("server_restart", { server });

/** Padrões de comando liberados ao agente no projeto (um por item). */
export const allowedCommandsGet = (project: Path): Promise<string[]> => invoke("allowed_commands_get", { project });

/** Salva os comandos permitidos do projeto; vale a partir do próximo turno. */
export const allowedCommandsSet = (project: Path, commands: string[]): Promise<string[]> =>
  invoke("allowed_commands_set", { project, commands });

// --------------------------------------------------------------- dependências

/** Pendências de dependências do projeto, cada uma com o comando de correção (nada é executado). */
export const depsAnalyze = (project: Path): Promise<DepIssue[]> => invoke("deps_analyze", { project });

/** Reconhece "comando não encontrado" num texto de terminal (null se não houver). */
export const depsDetectMissingCommand = (text: string): Promise<MissingCommand | null> =>
  invoke("deps_detect_missing_command", { text });

/** Plano de instalação de uma ferramenta conhecida (null se desconhecida). */
export const depsInstallPlan = (command: string): Promise<InstallPlan | null> =>
  invoke("deps_install_plan", { command });

// ------------------------------------------------------------------- métricas

/** Relatório de tokens e custo equivalente em API dos últimos `days` dias (0 = tudo). */
export const metricsReport = (days: number): Promise<MetricsReport> => invoke("metrics_report", { days });

/** Tokens e custo equivalente em API de hoje. */
export const metricsToday = (): Promise<TodayUsage> => invoke("metrics_today");

/** Linhas brutas de uso (uma por turno) no intervalo; sem intervalo, tudo. */
export const metricsUsageRows = (range?: TimeRange): Promise<UsageRow[]> =>
  invoke("metrics_usage_rows", { range: range ?? null });

/** Uso agregado por projeto, provedor e modelo no intervalo. */
export const metricsUsageByProject = (range?: TimeRange): Promise<ProjectUsage[]> =>
  invoke("metrics_usage_by_project", { range: range ?? null });

/** Tabela de preços em uso (padrões mesclados com o pricing.json). */
export const pricingGet = (): Promise<Pricing> => invoke("pricing_get");

/** Salva a tabela de preços no pricing.json e devolve a tabela resultante. */
export const pricingSet = (pricing: Pricing): Promise<Pricing> => invoke("pricing_set", { pricing });

/** Caminho do pricing.json (null se não houver pasta de dados). */
export const pricingPath = (): Promise<Path | null> => invoke("pricing_path");

// --------------------------------------------------------------------- remoto

/** Estado do servidor remoto (null se desligado). */
// ------------------------------------------------------------ celulares (Screen-Mirror)

/** Estado do Screen-Mirror (pasta, Node, servidor no ar). */
export const devicesStatus = (): Promise<MirrorStatus> => invoke("devices_status");

/** Inicia o Screen-Mirror como processo auxiliar; devolve o estado com a URL do painel. */
export const devicesStart = (): Promise<MirrorStatus> => invoke("devices_start");

/** Encerra o Screen-Mirror. */
export const devicesStop = (): Promise<void> => invoke("devices_stop");

/** Salva a pasta do projeto Screen-Mirror. */
export const devicesSetDir = (dir: Path): Promise<MirrorStatus> => invoke("devices_set_dir", { dir });

/** Liga/desliga o MCP do Screen-Mirror nas conversas de agente. */
export const devicesSetAgents = (on: boolean): Promise<MirrorStatus> => invoke("devices_set_agents", { on });

/** Aparelhos conectados por ADB. */
export const devicesList = (): Promise<DeviceList> => invoke("devices_list");

/** APKs gerados pelo projeto, o mais novo primeiro. */
export const devicesApks = (project: Path): Promise<Apk[]> => invoke("devices_apks", { project });

/** Instala um APK do projeto no aparelho; devolve a saída do adb. */
export const devicesInstall = (project: Path, apk: Path, serial: string): Promise<string> =>
  invoke("devices_install", { project, apk, serial });

export const remoteInfo = (): Promise<RemoteInfo | null> => invoke("remote_info");

/**
 * Liga o servidor remoto na porta; devolve a URL de pareamento e o QR code em SVG.
 * `exposure` omitido = Funnel (HTTPS pelo Tailscale), o padrão.
 */
export const remoteStart = (port: number, exposure?: RemoteExposure): Promise<RemoteInfo> =>
  invoke("remote_start", { port, exposure });

/** Estado do Tailscale neste computador (instalado, conectado, nome no tailnet). */
export const remoteTailscaleStatus = (): Promise<TailscaleStatus> => invoke("remote_tailscale_status");

/** Desliga o servidor remoto. */
export const remoteStop = (): Promise<void> => invoke("remote_stop");

/** Gera um novo token de pareamento (revoga todos os aparelhos). */
export const remoteRegenerateToken = (): Promise<RemoteInfo> => invoke("remote_regenerate_token");

/** Escolhe o IP da URL de pareamento (null = automático). */
export const remoteSetHost = (host: string | null): Promise<RemoteInfo> => invoke("remote_set_host", { host });

/** IPs locais disponíveis (LAN primeiro, depois VPN/virtuais). */
export const remoteHosts = (): Promise<LanAddr[]> => invoke("remote_hosts");

// ---------------------------------------------------------------------- mídia

/** Mídia tocando no sistema (null se nada estiver tocando). */
export const mediaSystemCurrent = (): Promise<SystemMedia | null> => invoke("media_system_current");

/** Capa do álbum da mídia do sistema, como data URL (null quando o app não publica a imagem). */
/** Mídia para a ilha: a do sistema e, sem ela, a faixa do player local (`app` = "Argus"). */
export const mediaIlhaCurrent = (): Promise<SystemMedia | null> => invoke("media_ilha_current");

export const mediaSystemArt = (): Promise<string | null> => invoke("media_system_art");

/** Envia tocar/pausar, próxima ou anterior à mídia do sistema; devolve o estado novo. */
export const mediaSystemCommand = (cmd: MediaCmd): Promise<SystemMedia | null> =>
  invoke("media_system_command", { cmd });

/** Abre o seletor de pasta de músicas e lista os áudios dela (null se cancelar). */
export const mediaPickFolder = (): Promise<MusicFolder | null> => invoke("media_pick_folder");

/** Lista os arquivos de áudio de uma pasta. */
export const mediaScanFolder = (dir: Path): Promise<Path[]> => invoke("media_scan_folder", { dir });

/** Toca um arquivo local; fim de faixa e erros chegam em `onMediaLocal`. */
export const mediaLocalPlay = (path: Path): Promise<void> => invoke("media_local_play", { path });

/** Alterna tocar/pausar da faixa local. */
export const mediaLocalToggle = (): Promise<void> => invoke("media_local_toggle");

/** Para a faixa local. */
export const mediaLocalStop = (): Promise<void> => invoke("media_local_stop");

/** Volume da faixa local, de 0 a 1. */
export const mediaLocalVolume = (volume: number): Promise<void> => invoke("media_local_volume", { volume });

// -------------------------------------------------------------------- sistema

/** CPU (média desde a chamada anterior) e memória do sistema; chame a cada ~2 s. */
export const systemUsage = (): Promise<SystemUsage> => invoke("system_usage");

/** Abre uma URL http(s) no navegador padrão. */
export const systemOpenUrl = (url: string): Promise<void> => invoke("system_open_url", { url });
/** Abre no programa do sistema um .html/.png/... citado na conversa; relativo resolve pela pasta do projeto. */
export const systemOpenFile = (path: string, root: string | null): Promise<void> => invoke("system_open_file", { path, root });

/** Caixa nativa de confirmação Sim/Não; true = Sim. */
/** `warn` = ícone de aviso (ações perigosas). */
/** Estado do plugin Vite do "Apontar" na aba Prévia, neste projeto. */
export const previewPluginStatus = (project: Path): Promise<PreviewPlugin> => invoke("preview_plugin_status", { project });

/** Copia o plugin para `.argus/argus-apontar.mjs` do projeto (não edita o vite.config). */
export const previewPluginInstall = (project: Path): Promise<PreviewPlugin> => invoke("preview_plugin_install", { project });
/** Mockups gravados em `.argus/mockups/` do projeto, do mais recente ao mais antigo. */
export const previewMockups = (project: Path): Promise<Mockup[]> => invoke("preview_mockups", { project });

/**
 * Sobe o servidor local do editor de mockup e devolve a URL para abrir no
 * navegador. `chave` é a conversa que recebe as edições; nada é gravado em disco.
 */
export const mockupEditorServe = (project: Path, name: string, chave: string): Promise<MockupEditorInfo> =>
  invoke("mockup_editor_serve", { project, name, chave });

/** Encerra o servidor do editor de mockup, se houver. */
export const mockupEditorStop = (): Promise<void> => invoke("mockup_editor_stop");
/** HTML de um mockup (só nome simples dentro de `.argus/mockups/`). */
export const previewMockupRead = (project: Path, name: string): Promise<string> => invoke("preview_mockup_read", { project, name });

/** Foto da janela do Argus em PNG (base64), para o recorte do "Apontar na tela". */
export const windowSnapshot = (): Promise<string> => invoke("window_snapshot");

export const systemConfirm = (title: string, message: string, warn = false): Promise<boolean> =>
  invoke("system_confirm", { title, message, warn });

/** Versão do app, caminho do banco e pasta de dados. */
export const appInfo = (): Promise<AppInfo> => invoke("app_info");

// --------------------------------------------- builds e servidores de dev

/** Comandos de build e de servidor detectados no projeto. */
export const runsDetect = (project: Path): Promise<DetectedCommand[]> => invoke("runs_detect", { project });

/** Comandos detectados em todos os projetos da raiz (só os que têm algum). */
export const runsDetectAll = (): Promise<ProjectCommands[]> => invoke("runs_detect_all");

/**
 * Valida e prepara um comando para abrir num terminal da IDE (troca a porta se
 * preciso; recusa servidor com build do projeto rodando). Lembra o servidor do projeto.
 */
export const runsPrepare = (project: Path, commandId: string): Promise<PreparedRun> =>
  invoke("runs_prepare", { project, commandId });

/** Execuções em andamento e as encerradas nesta sessão do app. */
export const runsList = (): Promise<RunInfo[]> => invoke("runs_list");

/** Histórico de builds (do projeto ou de todos), mais recentes primeiro. */
export const runsHistory = (project: Path | null, limit?: number): Promise<BuildRecord[]> =>
  invoke("runs_history", { project, limit });

/** Para uma execução (árvore de processos e terminal). */
export const runsStop = (id: number): Promise<void> => invoke("runs_stop", { id });

/** Último servidor iniciado em cada projeto da raiz. */
export const runsRemembered = (): Promise<RememberedServer[]> => invoke("runs_remembered");

/** Abre a pasta (ou seleciona o arquivo) no gerenciador de arquivos. */
export const runsOpenFolder = (path: Path): Promise<void> => invoke("runs_open_folder", { path });

/** Uso de CPU/memória/GPU por dono rastreado. `gpu` consulta os contadores do Windows (mais lento). */
export const ownersUsage = (gpu: boolean): Promise<import("./types").OwnerUsage[]> =>
  invoke("owners_usage", { gpu });

// ------------------------------------------- agentes e skills em arquivo

/** Agentes dos dois escopos; o global ofuscado por um do projeto vem com `shadowed`. */
export const agentDefsList = (project: Path | null): Promise<import("./types").AgentDef[]> =>
  invoke("agentdefs_list", { project });

/** Grava o `.md` do agente e devolve o caminho. */
export const agentDefSave = (def: import("./types").AgentDef, project: Path | null): Promise<Path> =>
  invoke("agentdefs_save", { def, project });

export const agentDefDelete = (name: string, scope: import("./types").AgentScope, project: Path | null): Promise<void> =>
  invoke("agentdefs_delete", { name, scope, project });

export const agentSkillsList = (project: Path | null): Promise<import("./types").SkillDef[]> =>
  invoke("agentdefs_skills", { project });

export const agentSkillSave = (def: import("./types").SkillDef, project: Path | null): Promise<Path> =>
  invoke("agentdefs_skill_save", { def, project });

export const agentSkillDelete = (name: string, scope: import("./types").AgentScope, project: Path | null): Promise<void> =>
  invoke("agentdefs_skill_delete", { name, scope, project });

/** Grava o trecho do Argus no `AGENTS.md` do projeto (o resto fica intacto). */
export const agentDefsSyncMd = (project: Path, body: string): Promise<Path> =>
  invoke("agentdefs_sync_md", { project, body });

/** Slug sugerido a partir de um título digitado. */
export const agentDefSlug = (text: string): Promise<string> => invoke("agentdefs_slug", { text });

// ---------- preferências e memória (<raiz>/_Argus) ----------

/** Uma nota de `<raiz>/_Argus/Memoria/` (frontmatter `tipo`, `projetos`, `atualizado`). */
export interface MemoryNote {
  name: string;
  path: Path;
  tipo: string | null;
  projetos: string[];
  atualizado: string | null;
  summary: string;
}

export interface MemoryInfo {
  root: Path;
  dir: Path;
  /** A pasta Argus existe: os agentes recebem o aviso de preferências e memória. */
  active: boolean;
  prefs_path: Path;
  index_path: Path;
  prefs: string | null;
  notes: MemoryNote[];
}

export const memoryGet = (): Promise<MemoryInfo> => invoke("memory_get");
/** Grava `Preferencias.md` (cria a pasta Argus, o índice e a pasta de notas se faltarem). */
export const memorySetPrefs = (text: string): Promise<void> => invoke("memory_set_prefs", { text });
/** Abre um arquivo da pasta Argus no Obsidian. */
export const memoryOpenObsidian = (path: Path): Promise<void> => invoke("memory_open_obsidian", { path });
// ------------------------------------------------------- tarefas agendadas

/** Tarefas agendadas, na ordem de criação. */
export const schedulesList = (): Promise<Schedule[]> => invoke("schedules_list");

/** Cria (id 0) ou edita; devolve com a próxima execução calculada. */
export const schedulesSave = (schedule: Schedule): Promise<Schedule> => invoke("schedules_save", { schedule });

export const schedulesSetEnabled = (id: number, enabled: boolean): Promise<Schedule> =>
  invoke("schedules_set_enabled", { id, enabled });

export const schedulesDelete = (id: number): Promise<void> => invoke("schedules_delete", { id });

/** Executa agora, sem mudar a próxima execução. */
export const schedulesRunNow = (id: number): Promise<Schedule> => invoke("schedules_run_now", { id });

/** Estado da opção "Iniciar com o Windows". */
export const autostartGet = (): Promise<AutostartInfo> => invoke("autostart_get");

/** Liga ou desliga "Iniciar com o Windows" (indisponível na cópia de desenvolvimento). */
export const autostartSet = (enabled: boolean): Promise<AutostartInfo> => invoke("autostart_set", { enabled });

// ----------------------------------------------------------------- auditoria

/** Uma página da trilha, do mais novo para o mais velho. */
export const auditList = (filter: AuditFilter): Promise<AuditPage> => invoke("audit_list", { filter });

/** Valores distintos (ações, origens, atores, projetos) para os filtros. */
export const auditFacets = (): Promise<AuditFacets> => invoke("audit_facets");

/** Refaz a cadeia de hash do começo ao fim. */
export const auditVerify = (): Promise<AuditIntegrity> => invoke("audit_verify");
export const auditAlerts = (): Promise<AuditAlert[]> => invoke("audit_alerts");
export const auditAlertsDismiss = (): Promise<void> => invoke("audit_alerts_dismiss");
/** Prazo de retenção da trilha em dias; 0 guarda tudo. */
export const auditRetentionGet = (): Promise<number> => invoke("audit_retention_get");
export const auditRetentionSet = (days: number): Promise<number> => invoke("audit_retention_set", { days });
/** Âncora da última retenção; null se nunca houve. */
export const auditAnchor = (): Promise<AuditAnchor | null> => invoke("audit_anchor");

/** Exporta o que casa com o filtro no arquivo que o usuário escolher. */
export const auditExport = (filter: AuditFilter, format: "jsonl" | "csv"): Promise<AuditExportResult> =>
  invoke("audit_export", { filter, format });

/** Estado da gravação (null = nenhuma nesta sessão do app). */
export const auditRecordStatus = (): Promise<AuditRecording | null> => invoke("audit_record_status");

/** Liga a gravação por `minutes` minutos. */
export const auditRecordStart = (minutes: number): Promise<AuditRecording> =>
  invoke("audit_record_start", { minutes });

/** Desliga antes do prazo. */
export const auditRecordStop = (): Promise<AuditRecording | null> => invoke("audit_record_stop");

/**
 * Copia para o arquivo o que entrou na trilha desde a última volta.
 *
 * Quem chama é a tela, enquanto a gravação estiver ligada: assim o laço só
 * existe enquanto há janela, e não sobra tarefa de fundo escrevendo sozinha.
 */
export const auditRecordTick = (): Promise<AuditRecording | null> => invoke("audit_record_tick");

/** Abre a pasta dos registros e devolve o caminho dela. */
export const auditRecordReveal = (): Promise<string> => invoke("audit_record_reveal");

/** Por quantos dias o trabalho em segundo plano encerrado fica guardado (0 = tudo). */
export const bgHistoryDaysGet = (): Promise<number> => invoke("bg_history_days_get");

/** Grava o prazo; vale na próxima abertura, que é quando a limpeza roda. */
export const bgHistoryDaysSet = (days: number): Promise<number> => invoke("bg_history_days_set", { days });

// ------------------------------------------------------- trabalho em segundo plano

/** Os três ciclos de vida da conversa (null = nunca houve evento dela). */
export const taskPanel = (id: TaskId): Promise<TaskPanel | null> => invoke("task_panel", { id });

/** Trabalho que não nasceu de conversa: servidor, rotina, build, sincronização. */
export const backgroundTasks = (): Promise<BackgroundTask[]> => invoke("background_tasks");
/** Todo o trabalho em segundo plano: de todas as conversas e do próprio Argus. */
export const backgroundAll = (): Promise<BackgroundTask[]> => invoke("background_all");

/** Subagentes disponíveis (de arquivo, nunca sessões da CLI). */
export const claudeAgentsList = (project?: string): Promise<CliAgent[]> =>
  invoke("claude_agents_list", { project: project ?? null });

/** Sessões vivas da CLI, inclusive as abertas fora do Argus. */
export const claudeSessionsList = (project?: string): Promise<CliSession[]> =>
  invoke("claude_sessions_list", { project: project ?? null });

/** Comando para abrir `claude attach <id>` num terminal do Argus. */
export const claudeSessionAttachCommand = (session: string, project?: string): Promise<CmdSpec> =>
  invoke("claude_session_attach_command", { session, project: project ?? null });

/** `logs`, `stop` ou `respawn` numa sessão em segundo plano da CLI. */
export const claudeSessionAction = (action: string, session: string, project?: string): Promise<string> =>
  invoke("claude_session_action", { action, session, project: project ?? null });

// -------------------------------------------------------------------- enxame

/**
 * Define o elenco do Enxame da conversa. Vale do próximo turno em diante;
 * lista vazia desliga o enxame e a CLI volta aos subagentes dela.
 */
export const taskSetElenco = (id: TaskId, papeis: Papel[]): Promise<void> =>
  invoke("task_set_elenco", { id, papeis });

/** O elenco da conversa, como está agora. */
export const taskElenco = (id: TaskId): Promise<Papel[]> => invoke("task_elenco", { id });

// ---------------------------------------------------------------- ilha flutuante

/** Monitor da janela principal (ou o primário), em pixels físicos. */
export const ilhaMonitor = (): Promise<IlhaMonitor> => invoke("ilha_monitor");
/** Todos os monitores, para encaixar a ilha depois de arrastar. */
export const ilhaMonitores = (): Promise<IlhaMonitor[]> => invoke("ilha_monitores");
/** Posição e tamanho atuais da ilha, em pixels físicos. */
export const ilhaGeometria = (): Promise<IlhaGeometria> => invoke("ilha_geometria");
/** Foco das janelas do app: o som do aviso só toca com todas sem foco. */
export const ilhaFocus = (): Promise<{ main: boolean; ilha: boolean; opcoes: boolean }> => invoke("ilha_focus");
/** Traz o Argus à frente e abre a conversa ou a área. */
export const ilhaNav = (task: TaskId | null, area: string | null = null): Promise<void> =>
  invoke("ilha_nav", { task, area });
/** Devolve a ilha à posição padrão. */
export const ilhaReposicionar = (): Promise<void> => invoke("ilha_reposicionar");
export const ilhaManterNoTopo = (): Promise<void> => invoke("ilha_manter_no_topo");
export const ilhaAplicarGeometria = (g: IlhaGeometria): Promise<void> =>
  invoke("ilha_aplicar_geometria", { x: g.x, y: g.y, largura: g.largura, altura: g.altura });
/** Move a ilha durante o arrasto feito por ela mesma (pixels físicos). */
export const ilhaMover = (x: number, y: number): Promise<void> => invoke("ilha_mover", { x, y });
/** Se o ponteiro do sistema está sobre a ilha (o `mouseleave` do WebView às vezes se perde). */
export const ilhaCursorDentro = (): Promise<boolean> => invoke("ilha_cursor_dentro");
/**
 * Só este retângulo da janela (px CSS) recebe o mouse; o resto deixa o clique
 * passar. `false` onde não há recorte (Windows): lá a janela acompanha a ilha.
 */
export const ilhaAreaClicavel = (x: number, y: number, largura: number, altura: number): Promise<boolean> =>
  invoke("ilha_area_clicavel", { x, y, largura, altura });

// ---------------------------------------------------------------- mapa de qualidade e melhorias

/** Varre a pasta do projeto (determinístico, sem IA) e devolve o mapa de qualidade. */
export const qualidadeVarrer = (raiz: Path): Promise<QualidadeMapa> => invoke("qualidade_varrer", { raiz });
/** Escolhe uma pasta qualquer para o mapa de qualidade; null = cancelou. */
export const qualidadeEscolherPasta = (): Promise<Path | null> => invoke("qualidade_escolher_pasta");
/** Grava um HTML onde o usuário escolher; null = cancelou. Devolve o caminho. */
export const htmlSalvar = (titulo: string, nome: string, conteudo: string): Promise<string | null> =>
  invoke("html_salvar", { titulo, nome, conteudo });
/** Abre um HTML escolhido pelo usuário; null = cancelou. */
export const htmlAbrir = (titulo: string): Promise<HtmlAberto | null> => invoke("html_abrir", { titulo });
/** Lixeira: lista build, caches e logs da pasta (não apaga). */
export const lixeiraVarrer = (raiz: Path): Promise<Lixo> => invoke("lixeira_varrer", { raiz });
/** Lixeira: apaga os caminhos escolhidos; o core reconfere cada um. */
export const lixeiraLimpar = (raiz: Path, caminhos: string[]): Promise<Limpo> => invoke("lixeira_limpar", { raiz, caminhos });

// ------------------------------------------------- janela das opções da conversa

/** Abre a janela flutuante "Opções da conversa" com `task` (ou foca a aberta e troca a conversa). */
export const opcoesAbrir = (task: TaskId): Promise<void> => invoke("opcoes_abrir", { task });
/** Conversa que a janela flutuante deve mostrar ao nascer. */
export const opcoesTarefa = (): Promise<TaskId | null> => invoke("opcoes_tarefa");
/** Traz a principal à frente e pede uma ação da sessão (abrir, mapa de agentes, servidores). */
export const opcoesAcao = (task: TaskId, acao: OpcoesAcao): Promise<void> => invoke("opcoes_acao", { task, acao });

// ------------------------------------------------------------------ cofre

/** Estado do cofre: existe, aberto, caminho do KDBX e segundos até trancar. */
export const cofreStatus = (gaveta: CofreGaveta): Promise<CofreEstado> => invoke("cofre_status", { gaveta });
/** Cria o cofre da gaveta com a senha-mestra dela. */
export const cofreCriar = (gaveta: CofreGaveta, senha: string): Promise<CofreEstado> => invoke("cofre_criar", { gaveta, senha });
/** Destranca; `lembrar` (só na gaveta de ferramenta) guarda no keyring por 15 minutos. */
export const cofreDestrancar = (gaveta: CofreGaveta, senha: string, lembrar = false): Promise<CofreEstado> =>
  invoke("cofre_destrancar", { gaveta, senha, lembrar });
/** Há senha lembrada válida nesta sessão? */
export const cofreCacheDisponivel = (gaveta: CofreGaveta): Promise<boolean> => invoke("cofre_cache_disponivel", { gaveta });
/** Destranca com a senha lembrada no keyring. */
export const cofreDestrancarLembrado = (gaveta: CofreGaveta): Promise<CofreEstado> => invoke("cofre_destrancar_lembrado", { gaveta });
/** Tranca agora e esquece a senha lembrada. */
export const cofreTrancar = (gaveta: CofreGaveta): Promise<void> => invoke("cofre_trancar", { gaveta });
/** Lista os registros (sem segredo), filtrando por texto quando dado. */
export const cofreListar = (gaveta: CofreGaveta, filtro?: string): Promise<CofreResumo[]> =>
  invoke("cofre_listar", { gaveta, filtro: filtro ?? null });
/** Registro completo, com segredo; fica na auditoria. */
export const cofreRevelar = (gaveta: CofreGaveta, id: string): Promise<CofreRegistro> => invoke("cofre_revelar", { gaveta, id });
/** Cria (`id` ausente) ou atualiza um registro; devolve o id. */
export const cofreSalvar = (gaveta: CofreGaveta, entrada: CofreEntrada, id?: string): Promise<string> =>
  invoke("cofre_salvar", { gaveta, entrada, id: id ?? null });
/** Apaga um registro. */
export const cofreExcluir = (gaveta: CofreGaveta, id: string): Promise<void> => invoke("cofre_excluir", { gaveta, id });
/** Copia o KDBX para onde o usuário escolher; null = cancelou. */
export const cofreExportar = (gaveta: CofreGaveta): Promise<string | null> => invoke("cofre_exportar", { gaveta });
