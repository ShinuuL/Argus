/**
 * Estado global da IDE: pasta raiz, projetos, status git, tarefas, auto-work,
 * servidores e uso do sistema. É alimentado por `bootstrap.ts` (eventos do backend).
 *
 * Zustand 5: selecione um campo por vez (`useApp((s) => s.tasks)`); um seletor
 * que monta objeto/array novo a cada chamada causa laço de renderização
 * (use `useShallow` nesses casos).
 */
import { create } from "zustand";
import {
  api,
  errorMessage,
  samePath,
  type AutoWorkEvent,
  type InstallPlan,
  type Path,
  type Project,
  type ProjectStatus,
  type RootInfo,
  type ServerInfo,
  type SystemUsage,
  type Task,
  type TaskId,
  type TodayUsage,
} from "@/api";

/** Instalação aguardando confirmação explícita do usuário (modal global). */
export interface PendingInstall {
  title: string;
  reason: string;
  plan: InstallPlan;
}

export interface AppState {
  /** true depois da carga inicial (`startApp`). */
  ready: boolean;
  /** Erro global exibido na faixa do topo. */
  error: string | null;
  root: Path | null;
  projects: Project[];
  /** Status git por caminho de projeto; `undefined` = ainda calculando, `null` = sem git. */
  statuses: Record<Path, ProjectStatus | null>;
  /** Projeto ativo (o da aba em foco ou o clicado na barra esquerda): base do painel direito e dos terminais novos. */
  selected: Path | null;
  tasks: Task[];
  /** Pasta do chat geral (conversa fora de projeto); null até o backend responder. */
  chatDir: Path | null;
  /** Último progresso de auto-work por tarefa. */
  autowork: Record<TaskId, AutoWorkEvent>;
  servers: ServerInfo[];
  usage: SystemUsage;
  /** Tokens e custo equivalente em API de hoje. */
  today: TodayUsage;
  /** Momento (ms) da última tarefa concluída / com erro, para o humor do pet. */
  lastOkAt: number | null;
  lastErrAt: number | null;
  pendingInstall: PendingInstall | null;
  /** Sessões com atividade nova que o usuário ainda não abriu. */
  unread: Record<TaskId, true>;
  /** Sessões cujo último turno teve um comando negado (texto do comando); some no turno seguinte. */
  attention: Record<TaskId, string>;
  /** Subagente aberto (somente leitura) em cada sessão; ausente = chat principal. */
  subagentOf: Record<TaskId, string>;

  markUnread(task: TaskId): void;
  markSeen(task: TaskId): void;
  /** Marca (texto) ou limpa (null) o "precisa de atenção" de uma sessão. */
  setAttention(task: TaskId, what: string | null): void;
  selectSubagent(task: TaskId, subagent: string | null): void;
  setError(error: string | null): void;
  /** Abre o seletor de pasta e, se o usuário escolher, abre como raiz. */
  pickRoot(): Promise<void>;
  /** Cria uma pasta de projeto dentro da raiz aberta e devolve o projeto criado. */
  createProject(name: string): Promise<Project>;
  openRoot(path: Path): Promise<void>;
  applyRoot(info: RootInfo): void;
  /** Troca só a lista de projetos (varredura nova da mesma raiz), sem mexer no erro global. */
  setProjects(info: RootInfo): void;
  /** Varre a raiz de novo e recalcula branch/alterados (botão "Atualizar" e foco da janela). */
  refreshRoot(): Promise<void>;
  /** Tira a tarefa excluída das listas (não lida, auto-work, subagente aberto). */
  forgetTask(task: TaskId): void;
  select(path: Path | null): void;
  setStatus(path: Path, status: ProjectStatus | null): void;
  /** Recarrega a lista de tarefas do backend. */
  refreshTasks(): Promise<void>;
  refreshToday(): Promise<void>;
  /** Pede confirmação para um plano de instalação (abre o modal; não executa nada). */
  requestInstall(install: PendingInstall): void;
  clearInstall(): void;
}

/** Cópia de `r` sem a chave `k` (o mesmo objeto, se ela não estava lá). */
function semChave<T>(r: Record<TaskId, T>, k: TaskId): Record<TaskId, T> {
  if (!(k in r)) return r;
  const out = { ...r };
  delete out[k];
  return out;
}

/** `r` com `k` = `v`, ou sem `k` quando `v` é null. */
function comChave<T>(r: Record<TaskId, T>, k: TaskId, v: T | null | undefined): Record<TaskId, T> {
  if (v == null) return semChave(r, k);
  return { ...r, [k]: v };
}

/**
 * Lista nova de projetos: o status já conhecido dos que continuam fica, e a
 * seleção só sobrevive se o projeto ainda estiver lá.
 */
function comProjetos(s: AppState, projects: Project[]): Pick<AppState, "projects" | "statuses" | "selected"> {
  return {
    projects,
    statuses: Object.fromEntries(projects.filter((p) => p.path in s.statuses).map((p) => [p.path, s.statuses[p.path]])),
    selected: projects.some((p) => samePath(p.path, s.selected)) ? s.selected : null,
  };
}

/** Roda uma leitura e põe o erro na barra do app se ela falhar. */
async function tentar(set: (p: Partial<AppState>) => void, f: () => Promise<void>): Promise<void> {
  try {
    await f();
  } catch (e) {
    set({ error: errorMessage(e) });
  }
}

const INICIAL = {
  ready: false,
  error: null,
  root: null,
  projects: [],
  statuses: {},
  selected: null,
  tasks: [],
  chatDir: null,
  autowork: {},
  servers: [],
  usage: { cpu: 0, mem_used_mb: 0, mem_total_mb: 0 },
  today: { tokens: 0, cost: 0 },
  lastOkAt: null,
  lastErrAt: null,
  pendingInstall: null,
  unread: {},
  attention: {},
  subagentOf: {},
} satisfies Partial<AppState>;

export const useApp = create<AppState>()((set, get) => ({
  ...INICIAL,

  markUnread: (task) => set((s) => (s.unread[task] ? s : { unread: { ...s.unread, [task]: true } })),
  markSeen: (task) => set((s) => (s.unread[task] ? { unread: semChave(s.unread, task) } : s)),
  setAttention: (task, what) => set((s) => ((s.attention[task] ?? null) === what ? s : { attention: comChave(s.attention, task, what) })),
  selectSubagent: (task, subagent) => set((s) => ({ subagentOf: comChave({ ...s.subagentOf }, task, subagent || null) })),
  setError: (error) => set({ error }),

  pickRoot: () =>
    tentar(set, async () => {
      const dir = await api.workspacePickRoot();
      if (dir) await get().openRoot(dir);
    }),

  createProject: async (name) => {
    const criado = name.trim();
    const info = await api.workspaceCreateProject(criado);
    get().applyRoot(info);
    const projeto = info.projects.find((p) => p.name === criado);
    if (!projeto) throw new Error("O projeto foi criado, mas não apareceu na lista.");
    return projeto;
  },

  openRoot: (path) => tentar(set, async () => get().applyRoot(await api.workspaceOpenRoot(path))),

  applyRoot: (info) => set((s) => ({ root: info.root, ...comProjetos(s, info.projects), error: info.watch_error })),

  setProjects: (info) => set((s) => (samePath(info.root, s.root) ? comProjetos(s, info.projects) : s)),

  refreshRoot: async () => {
    if (!get().root) return;
    await tentar(set, async () => {
      const info = await api.workspaceRefresh();
      if (info) get().setProjects(info);
    });
  },

  forgetTask: (task) =>
    set((s) => ({
      tasks: s.tasks.filter((t) => t.id !== task),
      unread: semChave(s.unread, task),
      attention: semChave(s.attention, task),
      autowork: semChave(s.autowork, task),
      subagentOf: semChave(s.subagentOf, task),
    })),

  select: (selected) => set({ selected }),

  setStatus: (path, status) => set((s) => ({ statuses: { ...s.statuses, [path]: status } })),

  refreshTasks: () =>
    tentar(set, async () => {
      const tasks = await api.tasksList();
      tasks.sort((a, b) => b.id - a.id);
      set({ tasks });
    }),

  refreshToday: async () => {
    try {
      set({ today: await api.metricsToday() });
    } catch {
      // Sem banco ou erro de leitura: mantém o último valor.
    }
  },

  requestInstall: (pendingInstall) => {
    if (!get().pendingInstall) set({ pendingInstall });
  },
  clearInstall: () => set({ pendingInstall: null }),
}));

/** Pasta de trabalho padrão para terminais novos: projeto selecionado ou a raiz. */
export function defaultCwd(): Path | null {
  const s = useApp.getState();
  return s.selected ?? s.root;
}
