/**
 * Estado do chat por conversa: rascunho, anexos da caixa e fila de mensagens.
 *
 * Fica fora dos componentes para sobreviver à troca de aba. A fila vive só na
 * memória desta janela: não sobrevive a reinício nem aparece no acesso remoto.
 *
 * A fila sai sozinha: este módulo ouve o estado das tarefas e, quando um turno
 * termina bem, manda a próxima mensagem com `api.taskReply` 400 ms depois. Se o
 * turno falhou ou foi cancelado, a fila fica pausada até o usuário retomar.
 */
import { create } from "zustand";
import { api, errorMessage, isTaskActive, isTauri, onTaskState, variantOf, type TaskId, type TaskState } from "@/api";
import { asQuote } from "@/views/session/quote";
import { buildPrompt, discard, type ChatAttachment } from "./attachments";

/**
 * Chave de conversa: o id da tarefa ou, na conversa ainda não criada, `new:<rascunho>`
 * (cada aba tem o seu). `"new"` sozinho é só a passagem de texto do `/nova` para
 * a aba nova, que o adota ao abrir.
 */
export type ChatKey = string;
export const chatKey = (taskId: TaskId | null | undefined, draft?: string | null): ChatKey =>
  taskId != null ? String(taskId) : draft ? `new:${draft}` : "new";

/** Prefixo aleatório desta execução: rascunhos de execuções anteriores nunca coincidem. */
const RUN = Math.random().toString(36).slice(2, 10);
/** Id de rascunho da aba de conversa nova (vira a pasta `anexos/novo/<id>`). Estável na aba. */
export const draftIdFor = (tabId: number): string => `${RUN}-${tabId}`;

export interface QueueItem {
  id: string;
  text: string;
  attachments: ChatAttachment[];
  /** Trecho citado que ia junto da mensagem (vai ao agente só no envio). */
  quote?: string;
}

interface ChatState {
  drafts: Record<ChatKey, string>;
  attachments: Record<ChatKey, ChatAttachment[]>;
  queue: Record<ChatKey, QueueItem[]>;
  /** Fila parada (turno falhou ou foi cancelado); o valor é o motivo mostrado. */
  paused: Record<ChatKey, string>;
  /**
   * Trecho da conversa que o "Responder" trouxe, ainda sem enviar.
   *
   * É estado à parte e não texto no rascunho: como citação colada na caixa, um
   * trecho longo tomava a caixa inteira e a pessoa perdia de vista o que estava
   * escrevendo — e ainda dava para editar o `>` até deixar de ser citação. Aqui
   * ele fica numa bolha, como os anexos, e só entra no pedido no envio.
   */
  quotes: Record<ChatKey, string>;

  setDraft(key: ChatKey, text: string): void;
  /** Põe (ou tira, com null) a citação da caixa. Uma por vez: a última vence. */
  setQuote(key: ChatKey, text: string | null): void;
  addAttachment(key: ChatKey, att: ChatAttachment): void;
  updateAttachment(key: ChatKey, att: ChatAttachment): void;
  removeAttachment(key: ChatKey, id: string): void;
  setAttachments(key: ChatKey, list: ChatAttachment[]): void;
  enqueue(key: ChatKey, item: Omit<QueueItem, "id">, first?: boolean): void;
  /** Tira um item da fila e o devolve (para editar ou enviar). */
  takeQueued(key: ChatKey, id?: string): QueueItem | null;
  setPaused(key: ChatKey, reason: string | null): void;
  /** Esquece rascunho, anexos, fila e pausa da conversa (sessão excluída). */
  forget(key: ChatKey): void;
}

const EMPTY_ATTACHMENTS: ChatAttachment[] = [];
const EMPTY_QUEUE: QueueItem[] = [];
/** Listas vazias estáveis para os seletores (zustand 5 compara por referência). */
export const selectAttachments = (key: ChatKey) => (s: ChatState) => s.attachments[key] ?? EMPTY_ATTACHMENTS;
export const selectQueue = (key: ChatKey) => (s: ChatState) => s.queue[key] ?? EMPTY_QUEUE;

let seq = 0;

export const useChat = create<ChatState>()((set, get) => ({
  drafts: {},
  attachments: {},
  queue: {},
  paused: {},
  quotes: {},

  setDraft: (key, text) => set((s) => (s.drafts[key] === text ? s : { drafts: { ...s.drafts, [key]: text } })),

  setQuote: (key, text) =>
    set((s) => {
      const quotes = { ...s.quotes };
      if (text) quotes[key] = text;
      else delete quotes[key];
      return { quotes };
    }),

  addAttachment: (key, att) =>
    set((s) => ({ attachments: { ...s.attachments, [key]: [...(s.attachments[key] ?? []), att] } })),

  updateAttachment: (key, att) =>
    set((s) => ({
      attachments: { ...s.attachments, [key]: (s.attachments[key] ?? []).map((a) => (a.id === att.id ? att : a)) },
    })),

  removeAttachment: (key, id) =>
    set((s) => ({ attachments: { ...s.attachments, [key]: (s.attachments[key] ?? []).filter((a) => a.id !== id) } })),

  setAttachments: (key, list) => set((s) => ({ attachments: { ...s.attachments, [key]: list } })),

  enqueue: (key, item, first = false) =>
    set((s) => {
      const queued: QueueItem = { ...item, id: `q${Date.now().toString(36)}${(seq++).toString(36)}` };
      const list = s.queue[key] ?? [];
      return { queue: { ...s.queue, [key]: first ? [queued, ...list] : [...list, queued] } };
    }),

  takeQueued: (key, id) => {
    const list = get().queue[key] ?? [];
    const item = id ? list.find((q) => q.id === id) : list[0];
    if (!item) return null;
    set((s) => ({ queue: { ...s.queue, [key]: (s.queue[key] ?? []).filter((q) => q.id !== item.id) } }));
    return item;
  },

  setPaused: (key, reason) =>
    set((s) => {
      const paused = { ...s.paused };
      if (reason) paused[key] = reason;
      else delete paused[key];
      return { paused };
    }),

  forget: (key) =>
    set((s) => {
      if (!(key in s.drafts || key in s.attachments || key in s.queue || key in s.paused || key in s.quotes)) return s;
      const drop = <T,>(r: Record<ChatKey, T>) => {
        const out = { ...r };
        delete out[key];
        return out;
      };
      (s.attachments[key] ?? []).forEach(discard);
      return {
        drafts: drop(s.drafts),
        attachments: drop(s.attachments),
        queue: drop(s.queue),
        paused: drop(s.paused),
        quotes: drop(s.quotes),
      };
    }),
}));

// ------------------------------------------------------------ saída da fila

/** Espera entre o fim do turno e o envio da próxima mensagem. */
const DRAIN_DELAY_MS = 400;
/** Tarefas com envio da fila agendado ou em andamento. */
const draining = new Set<TaskId>();
/** Tarefas em que o usuário pediu "parar e enviar": a fila sai mesmo com o turno cancelado. */
const urgent = new Set<TaskId>();

/** Marca que a próxima mensagem da fila deve sair mesmo se o turno for cancelado. */
export function markUrgent(task: TaskId): void {
  urgent.add(task);
}

/**
 * Manda a primeira mensagem da fila da tarefa. Devolve false se não havia o que
 * mandar. Em caso de erro a mensagem volta para a frente da fila, que fica pausada.
 */
export async function sendNextQueued(task: TaskId): Promise<boolean> {
  const key = chatKey(task);
  const item = useChat.getState().takeQueued(key);
  if (!item) return false;
  useChat.getState().setPaused(key, null);
  try {
    // A citação vira markdown aqui, como no envio direto da caixa.
    await api.taskReply(task, buildPrompt(item.quote ? asQuote(item.quote) + item.text : item.text, item.attachments));
    return true;
  } catch (e) {
    useChat.getState().enqueue(key, { text: item.text, attachments: item.attachments, quote: item.quote }, true);
    useChat.getState().setPaused(key, errorMessage(e));
    return false;
  }
}

function onState(task: TaskId, state: TaskState): void {
  if (isTaskActive(state)) return;
  const key = chatKey(task);
  if (!(useChat.getState().queue[key] ?? []).length) {
    urgent.delete(task);
    return;
  }
  const { kind } = variantOf(state);
  const forced = urgent.delete(task) && kind === "Cancelled";
  if (kind !== "Completed" && !forced) {
    const reason =
      kind === "Failed"
        ? "o turno falhou"
        : kind === "Cancelled"
          ? "o turno foi interrompido"
          : "a tarefa foi encerrada";
    useChat.getState().setPaused(key, reason);
    return;
  }
  if (draining.has(task)) return;
  draining.add(task);
  window.setTimeout(() => {
    void sendNextQueued(task).finally(() => draining.delete(task));
  }, DRAIN_DELAY_MS);
}

let started = false;
/** Liga (uma vez) a saída automática da fila. Chamado ao carregar o chat. */
export function startQueueDrain(): void {
  if (started || !isTauri()) return;
  started = true;
  onTaskState(onState).catch(() => {
    started = false;
  });
}
