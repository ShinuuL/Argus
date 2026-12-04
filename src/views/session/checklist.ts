/**
 * Funções puras do painel Pendências: a lista TodoWrite do agente no turno
 * atual e os itens do markdown de pendências que o agente acabou de editar.
 */
import type { AgentEvent } from "@/api";
import { unwrap } from "./events";

export type TodoStatus = "pending" | "in_progress" | "completed";

export interface AgentTodo {
  content: string;
  /** Texto no gerúndio ("Corrigindo…"), quando a CLI manda. */
  activeForm: string;
  status: TodoStatus;
}

/** Eventos do agente principal desde a última mensagem do usuário (o turno atual ou o último). */
function lastTurn(events: AgentEvent[]): AgentEvent[] {
  let start = 0;
  for (let i = events.length - 1; i >= 0; i--) {
    const { owner, event } = unwrap(events[i]);
    if (owner == null && ("User" in event || "AskAnswered" in event)) {
      start = i + 1;
      break;
    }
  }
  return events.slice(start);
}

function asRecord(v: unknown): Record<string, unknown> | null {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

/** Lista inteira de um `TodoWrite` (claude) ou `todowrite` (opencode). */
function todosDaLista(input: unknown): AgentTodo[] | null {
  const list = asRecord(input)?.todos;
  if (!Array.isArray(list)) return null;
  return list
    .map(asRecord)
    .filter((t): t is Record<string, unknown> => t != null && typeof t.content === "string")
    // O opencode tem "cancelled": passo abandonado não é passo a fazer.
    .filter((t) => t.status !== "cancelled")
    .map((t) => ({
      content: String(t.content),
      activeForm: typeof t.activeForm === "string" ? t.activeForm : "",
      status: t.status === "in_progress" || t.status === "completed" ? t.status : "pending",
    }));
}

const STATUS_TASK = new Set(["pending", "in_progress", "completed"]);

/**
 * Passos do agente principal; null se ele não usou lista nenhuma no turno.
 *
 * Dois formatos convivem na CLI do claude 2.1.335:
 *
 * - `TodoWrite` (e o `todowrite` do opencode) manda a lista **inteira** a cada
 *   chamada: vale a última do turno.
 * - `TaskCreate`/`TaskUpdate` mexem num item por vez e a lista dura a conversa
 *   toda. O id do item só aparece na **saída** do `TaskCreate` ("Task #3
 *   created…"); a saída chega na ordem dos `ToolUse` do mesmo dono, então a
 *   fila de chamadas sem saída faz o par. Sem número na saída, vale a ordem de
 *   criação (a CLI numera a partir de 1).
 *
 * Vence o formato tocado por último. A lista de tarefas só aparece se foi
 * tocada neste turno: uma lista velha com passo aberto ficaria na tela para
 * sempre.
 */
export function agentTodos(events: AgentEvent[]): AgentTodo[] | null {
  const inicioTurno = events.length - lastTurn(events).length;
  let lista: AgentTodo[] | null = null;
  let listaEm = -1;
  const tarefas = new Map<string, AgentTodo>();
  let tarefasEm = -1;
  let criadas = 0;
  const pendentes: { name: string; input: unknown }[] = [];

  events.forEach((ev, i) => {
    const { owner, event } = unwrap(ev);
    if (owner != null) return;
    if ("ToolUse" in event) {
      const { name, input } = event.ToolUse;
      pendentes.push({ name, input });
      if (name.toLowerCase() === "todowrite") {
        if (i >= inicioTurno) {
          const l = todosDaLista(input);
          if (l) {
            lista = l;
            listaEm = i;
          }
        }
      } else if (name === "TaskUpdate") {
        const r = asRecord(input);
        const id = r?.taskId != null ? String(r.taskId) : null;
        const t = id != null ? tarefas.get(id) : undefined;
        if (id != null && r) {
          if (r.status === "deleted") tarefas.delete(id);
          else if (t) {
            if (typeof r.status === "string" && STATUS_TASK.has(r.status)) t.status = r.status as TodoStatus;
            if (typeof r.subject === "string") t.content = r.subject;
            if (typeof r.activeForm === "string") t.activeForm = r.activeForm;
          }
          tarefasEm = i;
        }
      }
      return;
    }
    if ("ToolResult" in event) {
      // Ferramenta especial (subagente, pergunta) pode não ter saída própria e
      // desalinhar a fila. Saída que se anuncia como criação de tarefa vai
      // para o primeiro TaskCreate pendente, descartando o que ficou antes.
      const criou = /\bTask #\d+ created/i.test(event.ToolResult.output);
      const k = criou ? pendentes.findIndex((c) => c.name === "TaskCreate") : -1;
      const chamada = k >= 0 ? pendentes.splice(0, k + 1)[k] : pendentes.shift();
      if (!chamada || chamada.name !== "TaskCreate" || !event.ToolResult.ok) return;
      const r = asRecord(chamada.input);
      if (!r || typeof r.subject !== "string") return;
      criadas += 1;
      const id = /#(\d+)/.exec(event.ToolResult.output)?.[1] ?? String(criadas);
      tarefas.set(id, {
        content: r.subject,
        activeForm: typeof r.activeForm === "string" ? r.activeForm : "",
        status: "pending",
      });
      tarefasEm = i;
      return;
    }
    // Mensagem nova do usuário: chamada sem saída não vai mais receber a dela.
    if ("User" in event || "AskAnswered" in event) pendentes.length = 0;
  });

  if (tarefasEm >= inicioTurno && tarefasEm > listaEm && tarefas.size > 0) {
    return [...tarefas.entries()].sort((a, b) => Number(a[0]) - Number(b[0])).map(([, t]) => t);
  }
  return lista;
}

/** Normaliza o texto de um item para comparar (sem marcador, ênfase e espaços repetidos). */
export function itemKey(text: string): string {
  return text
    .replace(/^\s*[-*+]\s+\[[ xX]\]\s*/, "")
    .replace(/\*\*|__|`/g, "")
    .replace(/\s+/g, " ")
    .trim()
    .toLowerCase();
}

const ITEM_LINE = /^\s*[-*+]\s+\[[ xX]\]\s+\S/;

/** Linhas de item que aparecem em `next` e não estavam iguais em `prev`. */
export function changedItems(prev: string, next: string): string[] {
  const before = new Set(prev.split(/\r?\n/).filter((l) => ITEM_LINE.test(l)).map((l) => l.trim()));
  return next
    .split(/\r?\n/)
    .filter((l) => ITEM_LINE.test(l) && !before.has(l.trim()))
    .map(itemKey);
}

/** Nome do arquivo de um caminho (Windows ou Unix), em minúsculas. */
function fileName(p: string): string {
  return (p.split(/[\\/]/).pop() ?? "").toLowerCase();
}

export interface ChecklistTouch {
  /** Itens (normalizados por `itemKey`) que o agente mudou na última edição. */
  keys: string[];
  /** true quando o arquivo foi reescrito inteiro (Write) e não dá para saber o item. */
  whole: boolean;
}

/**
 * Última edição (Edit, MultiEdit ou Write) do agente no arquivo de pendências
 * durante o turno. Compara só o nome (`name`): a sessão pode estar num
 * worktree isolado, com outro caminho para o mesmo arquivo.
 */
export function checklistTouch(events: AgentEvent[], name: string): ChecklistTouch | null {
  const turn = lastTurn(events);
  for (let i = turn.length - 1; i >= 0; i--) {
    const { owner, event } = unwrap(turn[i]);
    if (owner != null || !("ToolUse" in event)) continue;
    const input = asRecord(event.ToolUse.input);
    const file = input?.file_path ?? input?.path;
    if (typeof file !== "string" || fileName(file) !== name.toLowerCase()) continue;
    const tool = event.ToolUse.name;
    if (tool === "Write") return { keys: [], whole: true };
    const edits = tool === "MultiEdit" && Array.isArray(input?.edits) ? input.edits.map(asRecord) : [input];
    const keys: string[] = [];
    for (const e of edits) {
      if (e && typeof e.old_string === "string" && typeof e.new_string === "string") keys.push(...changedItems(e.old_string, e.new_string));
    }
    return { keys, whole: false };
  }
  return null;
}
