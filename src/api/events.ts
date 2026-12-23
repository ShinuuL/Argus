/**
 * Eventos do backend (src-tauri/src/events.rs).
 *
 * Os helpers `on*` globais devolvem `Promise<Unlisten>`; num `useEffect`:
 *
 *   useEffect(() => {
 *     const off = onOrch((ev) => ...);
 *     return () => void off.then((f) => f());
 *   }, []);
 *
 * Os de terminal (`onPtyOutput`, `onPtyExit`) são síncronos e devolvem `Unlisten` direto.
 */
import { emit, listen as listenReal } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listenDaGaleria } from "@/dev/galeria";
import { decodeBase64 } from "./util";

/** Sem cenário de galeria, é o `listen` do Tauri (ver src/dev/galeria.ts). */
const listen = listenDaGaleria(listenReal);
import type {
  AgentEvent,
  AutoWorkEvent,
  LocalMediaEvent,
  MockupEdited,
  OrchEvent,
  ProjectChanged,
  PtyExit,
  PtyId,
  PtyMissingCommand,
  PtyOutput,
  RootInfo,
  ServerInfo,
  RunInfo,
  TaskId,
  TaskState,
} from "./types";

export type Unlisten = () => void;

/** Nomes dos eventos, iguais aos de src-tauri/src/events.rs. */
export const EVENTS = {
  orch: "orch",
  orchLagged: "orch-lagged",
  projectChanged: "project-changed",
  workspaceChanged: "workspace-changed",
  ptyOutput: "pty-output",
  ptyExit: "pty-exit",
  ptyMissingCommand: "pty-missing-command",
  serversChanged: "servers-changed",
  mediaLocal: "media-local",
  runsChanged: "runs-changed",
  runFinished: "run-finished",
  mockupEdited: "mockup-edited",
  schedulesChanged: "schedules-changed",
  ilhaNav: "ilha-nav",
  ilhaReposicionar: "ilha-reposicionar",
  ilhaQuadro: "ilha-quadro",
  ilhaPonteiro: "ilha-ponteiro",
  opcoesTarefa: "opcoes-tarefa",
  opcoesAcao: "opcoes-acao",
  sessaoOpcoes: "sessao-opcoes",
} as const;

function on<T>(event: string, cb: (payload: T) => void): Promise<Unlisten> {
  return listen<T>(event, (e) => cb(e.payload));
}

// ---------------------------------------------------------------- orquestrador

/** Todos os eventos do orquestrador (estado das tarefas, eventos de agente, stderr, auto-work). */
export const onOrch = (cb: (ev: OrchEvent) => void): Promise<Unlisten> => on(EVENTS.orch, cb);
/** A janela perdeu eventos do orquestrador: quem mostra histórico deve relê-lo. */
export const onOrchLagged = (cb: () => void): Promise<Unlisten> => on(EVENTS.orchLagged, () => cb());

/** Só as mudanças de estado das tarefas. */
export const onTaskState = (cb: (task: TaskId, state: TaskState) => void): Promise<Unlisten> =>
  onOrch((ev) => {
    if ("StateChanged" in ev) cb(ev.StateChanged.task, ev.StateChanged.state);
  });

/** Eventos de agente de uma tarefa; o stderr chega como `{ Raw: linha }`, como no chat antigo. */
export const onTaskEvent = (task: TaskId, cb: (event: AgentEvent) => void): Promise<Unlisten> =>
  onOrch((ev) => {
    if ("Agent" in ev) {
      if (ev.Agent.task === task) cb(ev.Agent.event);
    } else if ("Stderr" in ev) {
      if (ev.Stderr.task === task) cb({ Raw: ev.Stderr.line });
    }
  });

/** Só o progresso do auto-work. */
export const onAutoWork = (cb: (ev: AutoWorkEvent) => void): Promise<Unlisten> =>
  onOrch((ev) => {
    if ("AutoWork" in ev) cb(ev.AutoWork);
  });

// ------------------------------------------------------------------ projetos

/** Status git recalculado de um projeto (ao abrir a raiz e a cada mudança em disco). */
export const onProjectChanged = (cb: (ev: ProjectChanged) => void): Promise<Unlisten> =>
  on(EVENTS.projectChanged, cb);

/** A lista de projetos da pasta raiz mudou (subpasta criada, removida ou renomeada). */
export const onWorkspaceChanged = (cb: (info: RootInfo) => void): Promise<Unlisten> =>
  on(EVENTS.workspaceChanged, cb);

// ---------------------------------------------------------------- servidores

/** Lista completa de servidores sempre que ela muda. */
export const onServersChanged = (cb: (servers: ServerInfo[]) => void): Promise<Unlisten> =>
  on(EVENTS.serversChanged, cb);

// --------------------------------------------------------------------- mídia

/** Fim de faixa e erros do player de arquivos locais. */
export const onMediaLocal = (cb: (ev: LocalMediaEvent) => void): Promise<Unlisten> => on(EVENTS.mediaLocal, cb);

// ------------------------------------------------------------------ terminal

/** O terminal informou "comando não encontrado" para uma ferramenta instalável (uma vez por comando). */
export const onPtyMissingCommand = (cb: (ev: PtyMissingCommand) => void): Promise<Unlisten> =>
  on(EVENTS.ptyMissingCommand, cb);

interface PtyChannel {
  output: Set<(bytes: Uint8Array) => void>;
  exit: Set<(code: number | null) => void>;
  /** Saída recebida antes de alguém assinar. */
  pending: Uint8Array[];
  pendingBytes: number;
  exited: { code: number | null } | null;
}

/** Limite do que fica guardado por terminal enquanto ninguém assina. */
const MAX_PENDING_BYTES = 4 * 1024 * 1024;
const channels = new Map<PtyId, PtyChannel>();
const anyExit = new Set<(id: PtyId, code: number | null) => void>();
let ptyReady: Promise<void> | null = null;

function channel(id: PtyId): PtyChannel {
  let c = channels.get(id);
  if (!c) {
    c = { output: new Set(), exit: new Set(), pending: [], pendingBytes: 0, exited: null };
    channels.set(id, c);
  }
  return c;
}

/**
 * Registra (uma vez) os ouvintes globais de terminal. `ptySpawn` espera por
 * isto antes de criar o processo, então nenhuma saída inicial se perde.
 */
export function ensurePtyListeners(): Promise<void> {
  ptyReady ??= Promise.all([
    listen<PtyOutput>(EVENTS.ptyOutput, ({ payload }) => {
      const c = channel(payload.id);
      const bytes = decodeBase64(payload.data);
      if (c.output.size > 0) {
        c.output.forEach((cb) => cb(bytes));
      } else if (c.pendingBytes + bytes.length <= MAX_PENDING_BYTES) {
        c.pending.push(bytes);
        c.pendingBytes += bytes.length;
      }
    }),
    listen<PtyExit>(EVENTS.ptyExit, ({ payload }) => {
      const c = channel(payload.id);
      c.exited = { code: payload.code };
      c.exit.forEach((cb) => cb(payload.code));
      anyExit.forEach((cb) => cb(payload.id, payload.code));
    }),
  ]).then(() => undefined);
  return ptyReady;
}

/** Saída (bytes) de um terminal; entrega primeiro o que chegou antes da assinatura. */
export function onPtyOutput(id: PtyId, cb: (bytes: Uint8Array) => void): Unlisten {
  void ensurePtyListeners();
  const c = channel(id);
  const pending = c.pending;
  c.pending = [];
  c.pendingBytes = 0;
  pending.forEach(cb);
  c.output.add(cb);
  return () => void c.output.delete(cb);
}

/** Fim do processo de um terminal (chama na hora se ele já terminou). */
export function onPtyExit(id: PtyId, cb: (code: number | null) => void): Unlisten {
  void ensurePtyListeners();
  const c = channel(id);
  if (c.exited) cb(c.exited.code);
  c.exit.add(cb);
  return () => void c.exit.delete(cb);
}

/** Fim de qualquer terminal (ex.: reconsultar o login depois que a CLI termina). */
export function onAnyPtyExit(cb: (id: PtyId, code: number | null) => void): Unlisten {
  void ensurePtyListeners();
  anyExit.add(cb);
  return () => void anyExit.delete(cb);
}

/** Descarta assinantes e saída guardada de um terminal (chamado por `ptyKill`). */
export function forgetPty(id: PtyId): void {
  channels.delete(id);
}

// --------------------------------------------- builds e servidores de dev

/** Lista de execuções (builds e servidores de dev) sempre que muda. */
export const onRunsChanged = (cb: (runs: RunInfo[]) => void): Promise<Unlisten> => on(EVENTS.runsChanged, cb);

/** Resumo das edições feitas no mockup aberto no navegador (o arquivo não foi gravado). */
export const onMockupEdited = (cb: (ev: MockupEdited) => void): Promise<Unlisten> => on(EVENTS.mockupEdited, cb);

/** Uma execução terminou (ok, falhou, parada ou encerrada). */
export const onRunFinished = (cb: (run: RunInfo) => void): Promise<Unlisten> => on(EVENTS.runFinished, cb);

/** A lista de tarefas agendadas mudou (disparo, término, edição). */
export const onSchedulesChanged = (cb: () => void): Promise<Unlisten> => on(EVENTS.schedulesChanged, () => cb());

/** A ilha pediu para abrir uma conversa ou uma área na janela principal. */
export const onIlhaNav = (cb: (nav: { task: TaskId | null; area: string | null }) => void): Promise<Unlisten> =>
  on(EVENTS.ilhaNav, cb);

/** Configurações pediram para devolver a ilha à posição padrão. */
export const onIlhaReposicionar = (cb: () => void): Promise<Unlisten> => on(EVENTS.ilhaReposicionar, () => cb());
/** Moldura da ilha dentro da superfície de camada do Wayland (px CSS); ver `camada.rs`. */
export interface IlhaQuadro {
  x: number;
  y: number;
  largura: number;
  altura: number;
}
/** Só chega quando a ilha é superfície do gtk-layer-shell: a janela cobre o monitor e a moldura anda pelo CSS. */
export const onIlhaQuadro = (cb: (q: IlhaQuadro) => void): Promise<Unlisten> => on<IlhaQuadro>(EVENTS.ilhaQuadro, cb);
/**
 * Ponteiro entrou (`true`) ou saiu (`false`) da ilha. Só chega na superfície do
 * gtk-layer-shell, onde o `mouseleave` da página não dispara.
 */
export const onIlhaPonteiro = (cb: (dentro: boolean) => void): Promise<Unlisten> => on<boolean>(EVENTS.ilhaPonteiro, cb);

// ------------------------------------------------- opções da conversa (janela flutuante)

/** Ação da sessão pedida pela janela flutuante à principal (src-tauri/src/commands/opcoes.rs). */
export type OpcoesAcao = "sessao" | "mapa" | "servidores" | "configuracoes";

/** A janela flutuante deve mostrar outra conversa. */
export const onOpcoesTarefa = (cb: (task: TaskId) => void): Promise<Unlisten> =>
  on<{ task: TaskId }>(EVENTS.opcoesTarefa, (p) => cb(p.task));

/** A janela flutuante pediu à principal uma ação da sessão. */
export const onOpcoesAcao = (cb: (p: { task: TaskId; acao: OpcoesAcao }) => void): Promise<Unlisten> =>
  on(EVENTS.opcoesAcao, cb);

/**
 * Mudança nas opções de uma conversa (acesso, modelo, esforço…) ou no
 * auto-work de um projeto. O core não emite nada nesses casos, então a janela
 * que gravou avisa as outras; quem recebe relê.
 */
export interface SessaoOpcoes {
  task: TaskId | null;
  project: string | null;
}

function rotuloDaJanela(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    return "main";
  }
}

/** Avisa as outras janelas (a principal e a flutuante) que as opções mudaram. */
export function emitSessaoOpcoes(p: SessaoOpcoes): void {
  void emit(EVENTS.sessaoOpcoes, { ...p, origem: rotuloDaJanela() }).catch(() => undefined);
}

/** Mudanças feitas em outra janela (as desta janela não voltam). */
export const onSessaoOpcoes = (cb: (p: SessaoOpcoes) => void): Promise<Unlisten> => {
  const eu = rotuloDaJanela();
  return on<SessaoOpcoes & { origem?: string }>(EVENTS.sessaoOpcoes, (p) => {
    if (p.origem !== eu) cb({ task: p.task, project: p.project });
  });
};

/** Segue a conversa ativa da principal na janela flutuante (só ela ouve). */
export function emitOpcoesTarefa(task: TaskId): void {
  void emit(EVENTS.opcoesTarefa, { task }).catch(() => undefined);
}
