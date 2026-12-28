/**
 * Tipos do contrato entre a interface e o backend (src-tauri).
 *
 * Espelham o JSON gerado pelo serde no Rust:
 * - structs viram objetos com os campos em snake_case;
 * - `Option<T>` vira `T | null`; `PathBuf` vira string; tuplas viram arrays;
 * - enums usam a tag externa do serde: variante sem dados vira string
 *   (`"Running"`), variante com dados vira objeto de uma chave
 *   (`{ "Failed": "mensagem" }`). Use `variantOf()` de `./util` para ler
 *   qualquer enum desses sem depender da lista de variantes.
 */

/** Caminho absoluto do sistema (no Windows, com `\`). */
export type Path = string;
/** Id de tarefa/sessão de agente. */
export type TaskId = number;
/** Id de sessão de terminal (PTY). */
export type PtyId = number;

// ------------------------------------------------------------------ workspace

export type ProjectKind = "Rust" | "Node" | "Python" | "Go" | "Java" | "Git";

export interface Project {
  name: string;
  path: Path;
  kinds: ProjectKind[];
  /** A pasta não existe mais no disco, mas o projeto ainda tem sessões. */
  missing?: boolean;
}

export interface RootInfo {
  root: Path;
  projects: Project[];
  /** Preenchido quando o monitoramento de arquivos não pôde ser ligado. */
  watch_error: string | null;
}

// -------------------------------------------------------------------- monitor

export type FileStatus = "New" | "Modified" | "Deleted" | "Renamed" | "TypeChange" | "Conflicted" | "Untracked";

export interface CommitInfo {
  id: string;
  message: string;
  author: string;
  /** Segundos desde a época Unix. */
  time: number;
}

export interface ProjectStatus {
  /** null se HEAD destacado ou repositório vazio. */
  branch: string | null;
  ahead: number;
  behind: number;
  /** Pares [caminho relativo, status]. */
  changed_files: [string, FileStatus][];
  last_commit: CommitInfo | null;
}

/** Payload do evento `project-changed` e item de `monitorStatuses`. */
export interface ProjectChanged {
  path: Path;
  /** null quando a pasta não é um repositório git. */
  status: ProjectStatus | null;
}

// ------------------------------------------------------------------------- fs

export interface DirEntry {
  name: string;
  path: Path;
  is_dir: boolean;
}

export interface FileStat {
  exists: boolean;
  is_dir: boolean;
  size: number;
  /** Segundos desde a época Unix (0 se desconhecido). */
  modified: number;
}

// ------------------------------------------------------------------------ pty

/** Comando para abrir num terminal. Só `program` é obrigatório. */
export interface CmdSpec {
  program: string;
  args?: string[];
  cwd?: Path | null;
  env?: [string, string][];
}

export interface PtySession {
  id: PtyId;
  program: string;
  cols: number;
  rows: number;
}

/** Payload do evento `pty-output`. */
export interface PtyOutput {
  id: PtyId;
  /** Bytes da saída em base64. */
  data: string;
}

/** Payload do evento `pty-exit`. */
export interface PtyExit {
  id: PtyId;
  code: number | null;
}

/** Payload do evento `pty-missing-command` (uma vez por comando). */
export interface PtyMissingCommand {
  id: PtyId;
  command: string;
  plan: InstallPlan;
}

// -------------------------------------------------------------------- agentes

/** Comando de uma CLI de agente (aceito por `ptySpawn` como `CmdSpec`). */
export interface CommandSpec {
  program: string;
  args: string[];
  cwd: Path | null;
  env: [string, string][];
  /** Texto enviado pela entrada padrão (o terminal ignora). */
  stdin?: string | null;
}

export interface ProviderInfo {
  /** "claude", "opencode", "codex" ou "gemini". */
  id: string;
  display_name: string;
  /** Modelo inicial das conversas novas (null = padrão da CLI). */
  default_model: string | null;
}

/** Um modelo que a CLI do provedor aceita. */
export interface ModelInfo {
  /** Valor passado à CLI. */
  value: string;
  /** Nome legível ("Opus 5", "GPT-6 Luna"). */
  label: string;
  /** Segunda linha: descrição informada pela CLI ou o provedor (pode vir vazia). */
  hint: string;
  /** Provedor do prefixo "provedor/" (vazio = sem grupo). */
  group: string;
  /** Selo ao lado do nome (ex.: "1M"). */
  badge: string;
  /** Item que descreve o padrão da CLI (não é um valor de `--model`). */
  default: boolean;
}

/**
 * Onde o agente trabalha: "Isolated" = numa cópia do projeto (git worktree),
 * com Aplicar/Descartar depois; "Direct" = na própria pasta do projeto.
 */
export type WorkMode = "Isolated" | "Direct";

/** Modo de trabalho padrão das conversas novas. */
export interface WorkModeInfo {
  global: WorkMode;
  /** Preferência do projeto (null = segue a geral). */
  project: WorkMode | null;
  /** O que vale para uma conversa nova no projeto. */
  effective: WorkMode;
  /** false = a pasta não é repositório git: só aceita "Direct". */
  is_git: boolean;
}

/** O que existe na pasta do projeto e não existiria numa cópia isolada. */
export interface IsolationReport {
  is_git: boolean;
  /** Não versionados (pasta termina com "/"). */
  untracked: string[];
  /** Ignorados pelo git que parecem relevantes (.env, dados locais). */
  ignored: string[];
  /** Versionados com alterações não commitadas. */
  modified: string[];
  /** Caminhos citados no pedido que não existiriam na cópia. */
  mentioned: string[];
  untracked_total: number;
  ignored_total: number;
  modified_total: number;
}

export type LoginStatus = "NotInstalled" | "LoggedOut" | "LoggedIn" | "Unknown";

export interface TokenUsage {
  input_tokens: number;
  output_tokens: number;
  cache_read: number;
  cache_write: number;
  model: string | null;
  /** Custo informado pela própria CLI (pode vir 0 ou null com assinatura). */
  cost_usd: number | null;
}

/**
 * Evento de um agente. O backend repassa o enum do core sem conhecê-lo:
 * variantes novas podem chegar antes de entrarem neste tipo, então trate o
 * caso padrão (use `variantOf`).
 */
export type AgentEvent =
  | { Session: string }
  | { User: string }
  | { Text: string }
  /** Pedaço de texto ainda sendo gerado: só ao vivo, nunca no histórico. */
  | { TextDelta: string }
  | { ThinkingDelta: string }
  | { SubagentProgress: SubagentProgress }
  | { Notice: { level: "info" | "warn" | "err"; text: string } }
  /** Hook que disparou (claude). `outcome`: "success", "error" ou "cancelled". */
  | { Hook: { name: string; event: string; outcome: string; code: number | null; detail: string } }
  /** Conferência da caracterização depois do turno (feita pelo Argus, sem IA). */
  | { Caracterizacao: Caracterizacao }
  | { ToolUse: { name: string; input: unknown } }
  /** Saída de uma ferramenta comum, na mesma ordem dos `ToolUse` do mesmo dono (cortada em 4000 caracteres). */
  | { ToolResult: { ok: boolean; output: string } }
  /** Raciocínio do modelo (bloco `thinking`). */
  | { Thinking: string }
  | { Result: { ok: boolean; summary: string; cost: number | null } }
  | { Usage: TokenUsage }
  | { Raw: string }
  /** Um subagente nasceu; `id` é o id do tool_use que o criou, `parent` o subagente pai (null = agente principal). */
  | { SubagentStart: { id: string; parent: string | null; description: string; subagent_type: string; prompt: string } }
  /** O subagente `id` terminou; `result` é o texto devolvido a quem o chamou. */
  | { SubagentEnd: { id: string; ok: boolean; result: string } }
  /**
   * O subagente `id` foi solto em segundo plano: o fim vem num aviso posterior,
   * que pode cair noutro turno. Distingue "ainda trabalhando" de "interrompido".
   */
  | { SubagentDetached: { id: string } }
  /**
   * Resposta a um cartão de pergunta: entra no lugar do `User` daquele turno.
   * `picked` são as opções por pergunta e `extra` o texto de "Outra".
   */
  | { AskAnswered: { text: string; picked: string[][]; extra: string[] } }
  /**
   * Números que a CLI informa no fim do subagente `id` (antes do `SubagentEnd`).
   * `tokens` (claude: `totalTokens`) é o contexto da última chamada do subagente.
   */
  | { SubagentStats: { id: string; model: string | null; duration_ms: number | null; tokens: number | null; tool_uses: number | null } }
  /** Evento interno do subagente `subagent`; os do agente principal vêm sem este invólucro. */
  | { Scoped: { subagent: string; event: AgentEvent } }
  /** O usuário trocou o agente da conversa (ids de provedor). */
  | { ProviderSwitch: { from: string; to: string } }
  /** Conversa compactada: contexto antes e depois; `trigger` = "manual" (Argus) ou "auto" (CLI). */
  | { Compacted: { pre_tokens: number; post_tokens: number; trigger: string } }
  /**
   * O Argus vai compactar antes de mandar a mensagem (`reason`: "size" ou
   * "idle"). Só ao vivo: explica os minutos em que a CLI fica muda. O fim é o
   * `Compacted`.
   */
  | { Compacting: { reason: string } }
  | { RateLimit: RateLimitInfo }
  /** A CLI negou uma ferramenta por falta de permissão (`command` vazio se não for de shell). */
  | { Denied: { tool: string; command: string; reason?: string | null } }
  /** Ocupação da janela de contexto (último pedido do agente principal). Não vai para o histórico. */
  | { Context: ContextUsage }
  /** Usuário respondeu a uma pergunta ACP. Fecha só o cartão com esse `request`. */
  | { AcpAnswered: { request: string } }
  | { PermissionRequest: { request: string; tool: string; input: unknown; suggestions: unknown[]; tool_use_id?: string | null; decision_reason?: string | null; blocked_path?: string | null } }
  | { PermissionAnswered: { request: string; allowed: boolean } };

/** Tokens do último pedido do agente principal ao modelo (o que ocupa a janela de contexto). */
export interface ContextUsage {
  input_tokens: number;
  cache_read: number;
  cache_write: number;
  /** Saída daquele pedido. */
  output_tokens: number;
  model: string | null;
  /** Tamanho da janela em tokens (null = desconhecido: mostra só os tokens). */
  window: number | null;
}

/** Conjunto padrão de comandos liberados ao agente e o que cada nível acrescenta. */
export interface DefaultPermissions {
  git_read: string[];
  inspect: string[];
  inspect_powershell: string[];
  git_local: string[];
  git_remote: string[];
  build: string[];
  never: string[];
}

/** Permissões de comando: o padrão e as preferências dos níveis (null = segue o padrão). */
export interface PermissionsInfo {
  defaults: DefaultPermissions;
  global_local: boolean | null;
  global_remote: boolean | null;
  global_build: boolean | null;
  project_local: boolean | null;
  project_remote: boolean | null;
  project_build: boolean | null;
  global_mode: PermissionMode | null;
  project_mode: PermissionMode | null;
}

/** Modo de permissão dos agentes: Auto (só nocivos bloqueados) ou Restrito. */
export type PermissionMode = "auto" | "restricted";

/** Resumo de um subagente de uma tarefa (visão somente leitura). */
export interface SubagentInfo {
  id: string;
  parent: string | null;
  description: string;
  subagent_type: string;
  prompt: string;
  /** Já terminou. */
  done: boolean;
  /** Solto em segundo plano: o fim vem depois, podendo cair noutro turno. */
  background: boolean;
  /** null enquanto roda. */
  ok: boolean | null;
  result: string | null;
  /** Modelo reportado pela CLI quando o subagente termina. */
  model: string | null;
  /** Duração reportada pela CLI, em milissegundos. */
  duration_ms: number | null;
}

export type TaskState =
  | "Queued"
  | "Running"
  | "Completed"
  | "Cancelled"
  | "Applied"
  | "Discarded"
  | { Failed: string };

export interface Task {
  id: TaskId;
  project: Path;
  provider: string;
  prompt: string;
  state: TaskState;
  /** Onde o agente roda (worktree, ou o próprio projeto). */
  workdir: Path | null;
  /** Sessão da CLI, usada para responder. */
  session_id: string | null;
  /** Turnos já iniciados (1 = só o pedido inicial). */
  turns: number;
  /** Modelo dos próximos turnos (null = padrão da CLI). */
  model: string | null;
  mode: WorkMode;
  /** Houve troca de agente: o próximo turno leva o resumo da conversa. */
  handoff: boolean;
  /** Última ocupação da janela de contexto (null = ainda sem pedido ao modelo). */
  context?: ContextUsage | null;
  /** Modo de acesso da conversa (Planejar / normal / Bypass). */
  access?: AccessMode;
  /** Sessão arquivada: some da lista de sessões até mostrar as arquivadas. */
  archived?: boolean;
  /** Id da tarefa da qual esta é um ramo (fork); null/ausente nas originais. */
  fork_of?: number | null;
  /** Título próprio da sessão; null/ausente = usar a primeira linha do pedido. */
  title?: string | null;
  /** O título veio do titler (é reavaliado quando o assunto muda); false no posto à mão. */
  title_auto?: boolean;
  /** Último nome do titler, guardado ao pôr um nome à mão ("Voltar ao nome automático"). */
  titulo_automatico?: string | null;
}

/** Modo de acesso por conversa: "plan" só lê e propõe; "bypass" roda sem pedir aprovação. */
export type AccessMode = "plan" | "normal" | "bypass";

// ------------------------------------------------------------------ auto-work

export type AutoWorkStatus = "Running" | "Paused" | "Completed" | { Stopped: string };

export interface AutoWorkEvent {
  task: TaskId;
  project: Path;
  status: AutoWorkStatus;
  iteration: number;
  max_iterations: number;
  current_item: string | null;
  done: number;
  blocked: number;
  total: number;
  tokens: number;
  /** Custo equivalente em API (USD). */
  cost_usd: number;
}

export interface AutoWorkSettings {
  enabled: boolean;
  max_iterations: number;
  /** Teto de tokens da execução; null = sem teto. */
  max_tokens: number | null;
  /** Teto de custo equivalente em API (USD); null = sem teto. */
  max_cost_usd: number | null;
  /** Roda build/testes na varredura. */
  run_checks: boolean;
  check_timeout_secs: number;
}

export interface ProjectAutoWork {
  project: Path;
  settings: AutoWorkSettings;
}

// -------------------------------------------------------- evento `orch`

/**
 * Payload do evento `orch`: tudo o que o orquestrador publica.
 * `Other` carrega variantes que o backend ainda não espelha.
 */
export type OrchEvent =
  | { StateChanged: { task: TaskId; state: TaskState } }
  | { Agent: { task: TaskId; event: AgentEvent } }
  | { Stderr: { task: TaskId; line: string } }
  | { AutoWork: AutoWorkEvent }
  | { Removed: { task: TaskId } }
  | { Mural: { claim: MuralClaim; conflicts: MuralClaim[] } }
  | { Other: unknown };

/**
 * Uma linha do mural de arquivos: um agente tocou num arquivo (crates/core/src/mural.rs).
 *
 * Não é tranca, é recado: o Argus anota o que vê passar nas ferramentas e conta
 * para os outros agentes no começo do turno seguinte.
 */
export type MuralClaim = {
  task: TaskId;
  /** Subagente que mexeu, ou `null` para o agente principal. */
  agent: string | null;
  path: string;
  /** Escreveu (`true`) ou só leu. */
  write: boolean;
  /** Ferramenta de origem: "Edit", "Write", "Read"… */
  tool: string;
  /** Segundos desde 1970. */
  at: number;
};

// ----------------------------------------------------------------- servidores

/** Dono de um servidor: sessão de agente ou terminal. */
export type Owner = { kind: "Session"; id: TaskId } | { kind: "Terminal"; id: PtyId };

/** Processo vivo da árvore de um dono (sem a raiz, o próprio agente ou shell). */
export interface OwnedProc {
  pid: number;
  /** Servidor MCP aberto pelo agente (agrupado à parte na tela). */
  mcp: boolean;
  parent: number | null;
  name: string;
  cmdline: string;
  /** Segundos desde a época Unix. */
  started_at: number;
  /** Porta em LISTEN, se for um servidor. */
  port: number | null;
}

export interface ServerInfo {
  pid: number;
  name: string;
  cmdline: string;
  port: number;
  url: string;
  owner: Owner;
  /** Segundos desde a época Unix. */
  started_at: number;
  cwd: Path | null;
  /** Como foi ligado ao dono: descende do processo lançado, ou roda na pasta do projeto. */
  source: ServerSource;
  /** Túnel publicando esta porta na internet, se houver. */
  exposure: Exposure | null;
}

export type ServerSource = "session" | "folder";

/** Ferramenta que publica um servidor local na internet. */
export type TunnelKind = "cloudflared" | "ngrok" | "tailscalefunnel";

export interface Exposure {
  kind: TunnelKind;
  /** Nome da ferramenta, já pronto para a tela ("Cloudflare", "ngrok"). */
  label: string;
  /** PID do túnel: dá para derrubar só ele, sem parar o servidor. */
  pid: number;
  /** Endereço público, quando a ferramenta sabe dizer qual é. */
  url: string | null;
}

// --------------------------------------------------------------- dependências

export type DepKind = "MissingToolchain" | "ProjectDepsMissing" | "ProjectDepsOutdated";

export interface InstallPlan {
  command: CommandSpec;
  needs_admin: boolean;
  /** Linha de comando pronta para exibir. */
  display: string;
}

export interface DepIssue {
  kind: DepKind;
  /** Nome curto da ferramenta/ecossistema (ex.: "node", "pnpm"). */
  tool: string;
  description: string;
  fix: InstallPlan;
}

export interface MissingCommand {
  command: string;
  /** null quando a ferramenta não está na tabela de instalação conhecida. */
  plan: InstallPlan | null;
}

// ------------------------------------------------------------------- métricas

/** Linha agregada de uso. O custo é sempre o equivalente em API (USD). */
export interface CostLine {
  key: string;
  input_tokens: number;
  output_tokens: number;
  cache_read: number;
  cache_write: number;
  turns: number;
  api_cost_usd: number;
}

export interface DayLine {
  /** AAAA-MM-DD. */
  day: string;
  line: CostLine;
}

export interface MetricsReport {
  total: CostLine;
  /** `key` = caminho do projeto. */
  projects: CostLine[];
  providers: CostLine[];
  models: CostLine[];
  /** Todos os dias do período, inclusive os sem uso. */
  days: DayLine[];
  /** false = histórico desligado (sem banco). */
  has_db: boolean;
  insights: Insights;
}

/** Custo estimado pela tabela, por tipo de token (USD). */
export interface CostSplit {
  input: number;
  cache_write: number;
  cache_read: number;
  output: number;
}

/** Uma conversa no ranking de custo. */
export interface TaskCostLine {
  task_id: number;
  project: string;
  /** Prompt inicial; vazio se a conversa foi excluída. */
  title: string;
  cost: number;
  turns: number;
  cost_per_turn: number;
  /** Maior contexto conhecido (tokens). */
  max_context: number;
  cache_hit_rate: number;
}

/** Um turno com regravação de cache. */
export interface RewriteTurn {
  task_id: number;
  created_at: number;
  input_tokens: number;
  cache_read: number;
  cache_write: number;
  write_cost: number;
}

export interface Insights {
  /** cache_read / (cache_read + cache_write + entrada). */
  cache_hit_rate: number;
  split: CostSplit;
  tasks: TaskCostLine[];
  rewrite_turns: number;
  rewrite_write_cost: number;
  rewrites: RewriteTurn[];
}

export interface TodayUsage {
  tokens: number;
  /** Custo equivalente em API (USD). */
  cost: number;
}

/** Intervalo em segundos Unix; null = aberto. */
export interface TimeRange {
  from: number | null;
  to: number | null;
}

export interface UsageRow {
  task_id: number;
  project: Path;
  provider: string;
  usage: TokenUsage;
  created_at: number;
  /** Turno que gerou a linha (um turno com dois modelos tem duas linhas); null nas linhas antigas. */
  turn: number | null;
}

export interface ProjectUsage {
  project: Path;
  provider: string;
  model: string | null;
  input_tokens: number;
  output_tokens: number;
  cache_read: number;
  cache_write: number;
  reported_cost_usd: number | null;
  turns: number;
}

/** Preço em USD por milhão de tokens. */
export interface ModelPrice {
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
}

export interface Pricing {
  models: Record<string, ModelPrice>;
  fallback: ModelPrice;
  /** Usa o custo informado pela CLI quando ele for maior que zero. */
  prefer_reported: boolean;
}

// --------------------------------------------------------------------- caveman

/** Estado da instalação do CLI caveman. */
export interface CavemanStatus {
  installed: boolean;
  bin: string | null;
  hint: string;
}

/** Relatório devolvido pelo CLI na stderr (JSON). */
export interface CavemanReport {
  bytes_in: number;
  bytes_out: number;
  ratio: number;
  engine: string;
  note: string;
}

/** Texto original e comprimido, para a escolha acontecer na interface. */
export interface CavemanResult {
  original: string;
  compressed: string;
  report: CavemanReport;
  compressed_for_real: boolean;
}

// --------------------------------------------------------------------- remoto

export type AddrKind = "Lan" | "Tailscale" | "Virtual";

export interface LanAddr {
  ip: string;
  iface: string;
  kind: AddrKind;
}

/**
 * Como o servidor remoto fica acessível ao celular.
 * - `Funnel`: HTTPS publicado na internet pelo Tailscale (padrão).
 * - `Tailnet`: HTTPS só para os aparelhos do seu tailnet.
 * - `Lan`: http por IP da rede local (depende do Firewall).
 */
export type RemoteExposure = "Funnel" | "Tailnet" | "Lan";

export interface TailscaleStatus {
  /** A CLI do Tailscale existe neste computador. */
  installed: boolean;
  /** O Tailscale está conectado e logado. */
  running: boolean;
  /** Nome da máquina no tailnet (ex.: `pc.tail1234.ts.net`). */
  dns_name: string;
}

export interface RemoteInfo {
  /** URL de pareamento (contém o token do Argus). */
  url: string;
  /** QR code da URL, em SVG. */
  qr_svg: string;
  port: number;
  /** IP (ou nome no tailnet) usado na URL. */
  host: string;
  hosts: LanAddr[];
  exposure: RemoteExposure;
  tailscale: TailscaleStatus;
}

// ---------------------------------------------------------------------- mídia

export interface SystemMedia {
  title: string;
  artist: string;
  /** Identificador do app que está tocando. */
  app: string;
  playing: boolean;
  /** Posição e duração da faixa em ms; null quando o player não informa. */
  position_ms?: number | null;
  duration_ms?: number | null;
  /** Endereço da capa no player (Linux); muda quando a miniatura nova chega. */
  art_key?: string | null;
}

/** Monitor visto pela ilha (pixels físicos). */
export interface IlhaMonitor {
  name: string | null;
  scale: number;
  position: [number, number];
  size: [number, number];
  work_position: [number, number];
  work_size: [number, number];
}

export interface IlhaGeometria {
  x: number;
  y: number;
  largura: number;
  altura: number;
}

export type MediaCmd = "PlayPause" | "Next" | "Previous";

export interface MusicFolder {
  dir: Path;
  files: Path[];
}

/** Payload do evento `media-local`. */
export type LocalMediaEvent = { type: "Error"; message: string } | { type: "Finished" };

// ------------------------------------------------------ imagens (fallback)

/** Origem da chave no Rust: ambiente ou tela (só nesta sessão). Nunca traz o valor. */
export interface ImagemStatus {
  configured: boolean;
  source: string;
  from_ui: boolean;
  model: string;
  dir: string;
  hint: string;
}

/** Imagem recém-gerada; `data` é base64 para anexar sem reler o arquivo. */
export interface ImagemGerada {
  path: Path;
  name: string;
  bytes: number;
  mime: string;
  data: string;
  text: string;
}

/** Item da galeria local. */
export interface ImagemArquivo {
  path: Path;
  name: string;
  bytes: number;
  modified: string;
}

/** Conteúdo de uma imagem da galeria, em base64. */
export interface ImagemDados {
  mime: string;
  data: string;
}

// -------------------------------------------------------------------- sistema

export interface SystemUsage {
  /** CPU global em % (0 a 100). */
  cpu: number;
  mem_used_mb: number;
  mem_total_mb: number;
}

export interface AppInfo {
  version: string;
  /** Caminho do banco em uso (null = histórico desligado). */
  db_path: Path | null;
  has_db: boolean;
  data_dir: Path | null;
}

// ------------------------------------------------- builds e servidores de dev

/** Tipo de um comando detectado no projeto. */
export type RunKind = "build" | "servidor";

/** Como trocar a porta de um servidor (parâmetro ou variável de ambiente). */
export type PortStyle = { type: "Flag"; value: string } | { type: "Env"; value: string };

/** Comando de build ou de servidor detectado pelos arquivos do projeto (`argus_core::runs`). */
export interface DetectedCommand {
  /** Estável no projeto, ex.: `npm:dev`, `cargo:build-release`. */
  id: string;
  label: string;
  program: string;
  args: string[];
  kind: RunKind;
  port: number | null;
  port_style: PortStyle | null;
  /** Arquivo de onde veio (`package.json`, `Cargo.toml`...). */
  source: string;
}

export interface ProjectCommands {
  project: Path;
  commands: DetectedCommand[];
}

export interface Artifact {
  path: Path;
  size: number;
  is_dir: boolean;
}

/** `running`, `ready` (servidor respondendo), `ok`, `failed`, `stopped` ou `ended` (sem código de saída). */
export type RunState = "running" | "ready" | "ok" | "failed" | "stopped" | "ended" | "interrompido";

/** Execução em andamento ou encerrada nesta sessão do app. */
export interface RunInfo {
  id: number;
  db_id: number | null;
  project: Path;
  command_id: string | null;
  label: string;
  cmdline: string;
  kind: RunKind;
  /** `ide` (botão), `terminal` (digitado num terminal da IDE) ou `agente`. */
  origin: string;
  state: RunState;
  exit_code: number | null;
  /** Milissegundos Unix. */
  started_at: number;
  ended_at: number | null;
  port: number | null;
  url: string | null;
  /** Terminal da IDE que roda o comando. */
  pty: PtyId | null;
  artifact: Artifact | null;
}

/** Build do histórico (SQLite). Tempos em milissegundos Unix. */
export interface BuildRecord {
  id: number;
  project: string;
  command_id: string | null;
  label: string;
  cmdline: string;
  origin: string;
  state: RunState;
  exit_code: number | null;
  started_at: number;
  ended_at: number | null;
  artifact_path: string | null;
  artifact_size: number | null;
}

/** Comando pronto para abrir num terminal da IDE. */
export interface PreparedRun {
  command: CmdSpec;
  title: string;
  notice: string | null;
  port: number | null;
}

/** Último servidor iniciado num projeto. */
export interface RememberedServer {
  project: Path;
  command_id: string;
}

/** Uso de recursos da árvore de processos de um dono (agente, filhos e servidores). */
export interface OwnerUsage {
  owner: Owner;
  /** % do total da máquina. */
  cpu: number;
  /** Bytes residentes. */
  memory: number;
  gpu: number | null;
  processes: number;
}

// ------------------------------------------------------------ celulares (Screen-Mirror)

/** Espelha `argus_core::devices::MirrorStatus`. */
export interface MirrorStatus {
  dir: Path | null;
  node: string | null;
  nodeTooOld: boolean;
  needsInstall: boolean;
  /** URL do painel quando o servidor está no ar. */
  url: string | null;
  pid: number | null;
  error: string | null;
  /** MCP do Screen-Mirror oferecido às conversas de agente. */
  agentsMcp: boolean;
}

export interface Device {
  serial: string;
  /** device, unauthorized, offline... */
  state: string;
  model: string | null;
  connection: string | null;
}

export interface DeviceList {
  devices: Device[];
  mirroring: string[];
}

/** APK achado nas pastas de build do projeto (`argus_core::devices::Apk`). */
export interface Apk {
  path: Path;
  /** Caminho relativo ao projeto. */
  label: string;
  size: number;
  /** Segundos desde a época Unix. */
  modified: number;
}

/**
 * Agentes e skills em arquivo (`argus_core::agentdefs`). O formato é o que as
 * CLIs já leem — `.claude/agents/<nome>.md` com frontmatter —, então o mesmo
 * arquivo serve para Claude, Codex e companhia.
 */
export type AgentScope = "global" | "project";

export interface AgentDef {
  /** Slug; é também o nome do arquivo. */
  name: string;
  /** Frase que diz à CLI quando acionar este agente. */
  description: string;
  model: string | null;
  /** Ferramentas permitidas; vazio = todas. */
  tools: string[];
  color: string | null;
  /** Prompt do agente (corpo do arquivo). */
  body: string;
  scope: AgentScope;
  path: string;
  /** Existe um de mesmo nome no projeto, que tem prioridade sobre este. */
  shadowed: boolean;
  /** Campos de frontmatter que o Argus não conhece, preservados na gravação. */
  extra: Record<string, string>;
  /** YAML que o Argus não regrava sem perder conteúdo, ou `name:` diferente do arquivo. */
  read_only: boolean;
}

export interface SkillDef {
  name: string;
  description: string;
  body: string;
  scope: AgentScope;
  /** Origem do arquivo lido: "Projeto", "Claude", "Agentes" ou "OpenCode". */
  source: string;
  path: string;
  shadowed: boolean;
  extra: Record<string, string>;
}

/** Item `- [ ]`/`- [x]` do markdown de pendências (resposta de `project_checklist`). */
export interface ChecklistItem {
  text: string;
  done: boolean;
  /** Linha no arquivo (começa em 1). */
  line: number;
  depth: number;
}

export interface ChecklistSection {
  /** Vazio = itens antes do primeiro título. */
  title: string;
  level: number;
  items: ChecklistItem[];
}

export interface Checklist {
  path: Path;
  name: string;
  sections: ChecklistSection[];
}

// ------------------------------------------------------- tarefas agendadas

/** Quando a tarefa agendada dispara (espelha `schedules::Recurrence`). */
export type Recurrence =
  | { kind: "Once"; at: number }
  | { kind: "Daily"; time: string }
  | { kind: "Weekly"; days: number[]; time: string }
  | { kind: "EveryHours"; hours: number }
  | { kind: "Cron"; expr: string };

/** "Agent" cria uma conversa com o pedido; "Reminder" só mostra uma notificação. */
export type ScheduleKind = "Agent" | "Reminder";

export type RunStatus = "Running" | "Completed" | "Cancelled" | "Reminded" | { Failed: string };

export interface Schedule {
  /** 0 = novo. */
  id: number;
  name: string;
  kind: ScheduleKind;
  project: Path | null;
  provider: string;
  model: string | null;
  /** null = o padrão do projeto. */
  mode: WorkMode | null;
  prompt: string;
  recurrence: Recurrence;
  enabled: boolean;
  /** Segundos desde 1970 (como todos os instantes abaixo). */
  created_at: number;
  last_run: number | null;
  next_run: number | null;
  last_task: TaskId | null;
  last_status: RunStatus | null;
  /** A última execução recuperou um horário perdido com o Argus fechado. */
  last_late: boolean;
  /** "Se falhar, usar": CLI reserva, uma única tentativa após falha do principal. */
  fallback_provider?: string | null;
  fallback_model?: string | null;
  /** Reserva usada na última execução, com o motivo. */
  fallback_run?: { provider: string; model: string | null; task: number; motivo: string; at: number } | null;
}

/** Opção "Iniciar com o Windows". */
export interface AutostartInfo {
  enabled: boolean;
  /** false na cópia de desenvolvimento. */
  available: boolean;
  reason: string | null;
}

/** Limite de uso do plano (claude `rate_limit_event`). */
export interface RateLimitInfo {
  /** "five_hour", "seven_day", "seven_day_opus"... */
  window: string;
  /** Fração usada, de 0 a 1. */
  utilization: number | null;
  /** Quando reinicia (segundos desde 1970). */
  resets_at: number | null;
  /** "allowed", "allowed_warning" ou "rejected". */
  status: string;
  /**
   * Segundos desde 1970 em que esta leitura foi feita. Só vem quando o valor
   * saiu do banco porque a consulta ao vivo falhou (token vencido, rede fora,
   * app recém-aberto): é um número de antes, não de agora.
   */
  lido_em?: number | null;
}

/** Andamento de um subagente (só ao vivo). */
export interface SubagentProgress {
  id: string;
  /** O que ele está fazendo agora (ex.: "Finding" seguido do padrão buscado). */
  activity: string;
  tokens: number | null;
  tool_uses: number | null;
  duration_ms: number | null;
}

// ----------------------------------------------------------------- auditoria

/** Um evento da trilha de auditoria (`audit` no banco; modelo do 7.3 da spec). */
export interface AuditRecord {
  /** Posição na cadeia. É por ela que a paginação e a verificação andam. */
  seq: number;
  event_id: string;
  /** Segundos desde 1970. */
  occurred_at: number;
  /** "user" | "agent" | "system" | "device". */
  actor_type: string;
  actor_id: string | null;
  /** Ação padronizada ("tarefa.iniciou", "ferramenta.negada"...). */
  action: string;
  resource_type: string | null;
  resource_id: string | null;
  project_id: string | null;
  session_id: string | null;
  task_id: number | null;
  /** "desktop" | "mobile" | "cli" | "remote" | "module". */
  origin: string;
  /** "allowed" | "denied" | "not_applicable". */
  decision: string;
  /** "success" | "failure" | "partial". */
  result: string;
  correlation_id: string | null;
  /** Metadados, já redigidos na gravação. */
  details: Record<string, unknown> | null;
  schema_version: number;
  prev_hash: string;
  hash: string;
}

/** Filtros da tela. Campo ausente ou vazio = sem filtro. */
export interface AuditFilter {
  from?: number | null;
  to?: number | null;
  project_id?: string | null;
  session_id?: string | null;
  task_id?: number | null;
  actor_type?: string | null;
  origin?: string | null;
  action?: string | null;
  decision?: string | null;
  result?: string | null;
  correlation_id?: string | null;
  /** Busca livre: id do evento, da correlação, ação, recurso e metadados. */
  q?: string | null;
  /** Cursor: só o que vier antes deste `seq`. */
  before?: number | null;
  limit?: number | null;
}

export interface AuditPage {
  rows: AuditRecord[];
  /** `before` da próxima chamada; null = acabou. */
  next: number | null;
  /** Total que casa com o filtro, ignorando cursor e limite. */
  total: number;
}

/** Valores distintos para montar os seletores sem adivinhar. */
export interface AuditFacets {
  actions: string[];
  origins: string[];
  actor_types: string[];
  projects: string[];
}

/** Resultado da verificação da cadeia de hash. */
/** Onde a cadeia recomeça depois da última retenção. */
export interface AuditAnchor {
  seq: number;
  prev_hash: string;
  cut_at: number;
  /** Total já removido por retenções. */
  removed: number;
  /** Arquivo JSONL da última retenção. */
  archive: string;
}

/** Espelho de `audit::Alerta`: falhas repetidas ainda não dispensadas. */
export interface AuditAlert {
  tipo: "autenticacao" | "gravacao" | "integridade";
  mensagem: string;
  total: number;
  desde: number;
  ultimo: number;
}

export interface AuditIntegrity {
  checked: number;
  /** `seq` do primeiro evento que não bate; null = íntegra. */
  broken_at: number | null;
  problem: string | null;
}

export interface AuditExportResult {
  /** null = o usuário fechou o diálogo sem escolher arquivo. */
  path: string | null;
  count: number;
  /** Bateu no teto: saíram só os `count` eventos mais novos do filtro. */
  truncated: boolean;
}

/**
 * Gravação da trilha num arquivo de texto.
 *
 * Começa do presente: só entra o que chegar à trilha depois de ligar. Quem
 * quer o passado usa a exportação.
 */
export interface AuditRecording {
  arquivo: string;
  /** Segundos desde 1970. */
  inicio: number;
  fim: number;
  ultimo_seq: number;
  eventos: number;
  ativa: boolean;
}

// ------------------------------------------------------- trabalho em segundo plano

/**
 * Estado de um trabalho em segundo plano, nos nomes da especificação.
 *
 * `unknown` não é falha: é o Argus dizendo que perdeu de vista. Ele aparece
 * quando o processo some sem código de saída, quando o app foi fechado com o
 * trabalho andando ou quando o host foi descartado. Mostrar isso como "falhou"
 * apagaria a diferença que o resto do sistema toma o cuidado de guardar.
 */
export type BackgroundTaskState =
  | "created"
  | "starting"
  | "running"
  | "waiting_permission"
  | "waiting_child_process"
  | "completion_notified"
  | "succeeded"
  | "failed"
  | "cancel_requested"
  | "cancelled"
  | "interrupted"
  | "unknown";

export type TurnState =
  | "queued"
  | "starting"
  | "running"
  | "waiting_permission"
  | "completed"
  | "failed"
  | "cancel_requested"
  | "cancelled"
  | "interrupted"
  | "unknown";

export type SessionHostState =
  | "starting"
  | "ready"
  | "busy"
  | "idle"
  | "stopping"
  | "stopped"
  | "crashed"
  | "unknown";

/** Quem começou o trabalho. `external` = só detectado, não iniciado pelo Argus. */
export type BackgroundOrigin = "argus" | "agent" | "autowork" | "schedule" | "remote" | "mobile" | "external";

export type BackgroundKind = "agent_turn" | "subagent" | "shell" | "server" | "schedule" | "sync" | "other";

export interface BackgroundTask {
  id: string;
  parent_task_id: string | null;
  /** Raiz da árvore: é por ela que a tela agrupa. */
  root_task_id: string;
  origin: BackgroundOrigin;
  /** Conversa a que pertence; null no trabalho do próprio Argus. */
  conversa: number | null;
  project: string | null;
  session_id: string | null;
  process_id: number | null;
  kind: BackgroundKind;
  status: BackgroundTaskState;
  /** Segundos desde 1970. */
  created_at: number;
  started_at: number | null;
  updated_at: number;
  finished_at: number | null;
  summary: string;
  /** Por que parou, quando não foi um fim limpo. */
  motivo: string;
  /** Solto em segundo plano: o fim pode cair num turno seguinte. */
  solto: boolean;
  metadata: unknown;
}

/** Os três ciclos de vida de uma conversa. */
export interface TaskPanel {
  host: SessionHostState;
  turno: TurnState;
  tarefas: BackgroundTask[];
  turno_id: string | null;
  listadas: number;
}

/**
 * Um subagente que a CLI oferece por conta própria.
 *
 * `de_arquivo` separa o que veio de `.claude/agents` (e que o Argus também
 * sabe ler) do que é embutido da CLI — este último não está em arquivo nenhum,
 * e é por isso que vale perguntar a ela.
 */
export interface CliAgent {
  nome: string;
  descricao: string;
  de_arquivo: boolean;
}

/** Uma sessão viva da CLI (`claude agents --json`), inclusive fora do Argus. */
export interface CliSession {
  session_id: string;
  name: string;
  cwd: string;
  started_at: string;
  /** `interactive` ou `background`. */
  kind: string;
  pid: number | null;
  status: string | null;
  id: string | null;
  state: string | null;
}

// -------------------------------------------------------------------- enxame

/**
 * Um papel do elenco do Enxame: um pedaço de trabalho com nome, fronteira e
 * critério de pronto.
 *
 * O nome sai do pedaço de trabalho (`mural-core`, `git-area`), não da
 * criatividade do coordenador: é por ele que o agente é mencionado e acordado,
 * e nome instável quebra a menção.
 */
export interface Papel {
  nome: string;
  /** O que o agente principal lê para decidir chamá-lo. */
  descricao: string;
  /** Padrões dos arquivos por que ele responde (`src/core/**`). */
  arquivos: string[];
  /** Como se sabe que terminou. Texto livre. */
  criterio: string;
}

/** Plugin Vite do "Apontar" na Prévia (`argus_core::previa::EstadoPlugin`). */
/** Mockup em `.argus/mockups/` (ver `argus_core::previa::Mockup`). */
export interface Mockup {
  nome: string;
  /** Milissegundos desde 1970. */
  alterado: number;
  bytes: number;
}

/** Servidor do editor de mockup no navegador (`argus_core::mockup_editor::EditorInfo`). */
export interface MockupEditorInfo {
  /** URL da página, já com o token. */
  url: string;
  port: number;
}

/** Edição vinda do navegador (evento `mockup-edited`). */
export interface MockupEdited {
  nome: string;
  /** Conversa de destino: chave do chat (tarefa ou rascunho). */
  chave: string;
  /** Texto pronto para o agente. */
  resumo: string;
}

export interface PreviewPlugin {
  instalado: boolean;
  atualizado: boolean;
  /** vite.config encontrado, relativo ao projeto. */
  config: string | null;
  /** O vite.config menciona o plugin. */
  ligado: boolean;
  /** Linhas a acrescentar no vite.config. */
  trecho: string;
  /** Plugin e configuração do Argus desta versão estão em .argus/: o servidor sobe com o Apontar. */
  automatico: boolean;
  /** O projeto tem script de dev que roda o vite direto (aceita a configuração do Argus). */
  vite_dev: boolean;
  /** Nomes desses scripts; a Prévia sobe um deles quando o servidor no ar não é o Vite em modo dev. */
  scripts_vite: string[];
  /** Portas locais para onde o proxy do vite.config repassa (a Prévia sobe o servidor delas junto). */
  portas_proxy: number[];
}

// ---------------------------------------------------------------- mapa de qualidade (espelha argus_core::qualidade)

export interface QualidadeRotina {
  nome: string;
  linha: number;
  linhas: number;
  complexidade: number;
  aninhamento: number;
  /** 0 a 100: 20+ atenção, 50+ grave. */
  ruim: number;
}

export interface QualidadeUnidade {
  nome: string;
  pasta: string;
  caminho: string;
  linhas: number;
  /** 0 a 100: menos de 50 ruim, menos de 80 atenção. */
  nota: number;
  problemas: string[];
  opinioes: string[];
  rotinas: QualidadeRotina[];
  usa: string[];
}

export interface QualidadeMapa {
  raiz: string;
  resumo: { nota: number; vermelhas: number; amarelas: number; verdes: number; arquivos: number; linhas: number; ignorados: number };
  units: QualidadeUnidade[];
  arquitetura: QualidadeArquitetura;
}

/** Faltas da arquitetura de pastas e documentos (espelha argus_core::arquitetura). */
export interface QualidadeAchado {
  categoria: "documento" | "skill" | "frontmatter" | "memoria" | "projeto";
  nivel: "falta" | "aviso";
  caminho: string;
  mensagem: string;
}

export interface QualidadeArquitetura {
  pasta: string;
  achados: QualidadeAchado[];
  resumo: { achados: number; faltas: number; avisos: number };
}

// ---------------------------------------------------------------- lixeira (espelha argus_core::limpeza)

export interface LixoItem {
  caminho: string;
  rel: string;
  tipo: "build" | "cache" | "log";
  bytes: number;
  arquivos: number;
}

export interface Lixo {
  pasta: string;
  itens: LixoItem[];
  bytes: number;
  cortado: boolean;
}

export interface Limpo {
  removidos: number;
  bytes: number;
  erros: string[];
}

export interface HtmlAberto {
  caminho: string;
  conteudo: string;
}

/** Resultado da conferência da caracterização (`crates/core/src/caracterizacao.rs`). */
export interface Caracterizacao {
  /** "ok", "diferente", "erro" ou "aprovar" (falta ativar no projeto). */
  estado: "ok" | "diferente" | "erro" | "aprovar";
  comando: string;
  total: number;
  faltaram: string[];
  sobraram: string[];
  cortadas: number;
  /** Linhas diferentes (troca de uma linha conta uma vez); 0 em cartão antigo. */
  diferentes?: number;
  esperado_mudou: boolean;
  saida: string;
  /** Digital do registro quando o cartão foi gerado ("Ativar" manda de volta). */
  digital?: string;
  /** Caminhos comparados, relativos ao projeto. */
  esperado?: string;
  atual?: string | null;
}

// ------------------------------------------------------------------ cofre

export type CofreGaveta = "ferramenta" | "pessoal";
export type CofreTipo = "token" | "usuario_senha" | "par_chave" | "outro";

/** Estado do cofre (`argus_core::cofre::Estado`). */
export interface CofreEstado {
  gaveta: CofreGaveta;
  existe: boolean;
  aberto: boolean;
  caminho: string | null;
  expira_em_seg: number | null;
  aberto_ha_seg: number | null;
}

/** Registro sem segredo, como a lista mostra. */
export interface CofreResumo {
  id: string;
  nome: string;
  servico: string;
  tipo: CofreTipo;
  projeto: string | null;
  usuario: string | null;
  url: string | null;
  /** Variável de ambiente que a CLI espera (ex.: `OPENROUTER_API_KEY`). */
  env: string | null;
  atualizado: string | null;
}

/** Registro completo (só sai por `cofreRevelar`). */
export interface CofreRegistro extends CofreResumo {
  notas: string | null;
  segredo: string;
}

/** Entrada para criar ou atualizar. */
export interface CofreEntrada {
  nome: string;
  servico: string;
  tipo: CofreTipo;
  projeto: string | null;
  usuario: string | null;
  url: string | null;
  env: string | null;
  notas: string | null;
  segredo: string;
}

/** Uma linha do índice de conteúdo (FTS5): pedido ou resposta de uma conversa. */
export interface ConteudoHit {
  /** Id da tarefa (conversa) dona do texto. */
  tarefa: number;
  projeto: string;
  texto: string;
}

/** Peso do contexto de um projeto: contagens, por categoria. */
export interface PesoContexto {
  regras: number;
  memoria: number;
  skills: number;
  mcp: number;
}
