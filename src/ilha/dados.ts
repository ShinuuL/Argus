/**
 * Estado da ilha. A ilha é outra janela (outro contexto JS), então não
 * compartilha o zustand da principal: lê pelos mesmos comandos e ouve os
 * mesmos eventos do orquestrador. Uma única assinatura de `orch` aqui.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import * as api from "@/api/commands";
import { onOrch } from "@/api/events";
import { isTaskActive, isTaskFinished } from "@/api/util";
import type { AgentEvent, RateLimitInfo, SystemMedia, Task, TaskId, TaskState, TodayUsage } from "@/api/types";
import { acpAskRef, isAskTool, parseAsk, type AskQuestion } from "@/views/session/ask";

export interface Aviso {
  task: TaskId;
  titulo: string;
  resultado: "ok" | "falhou" | "parou";
  detalhe: string;
  quando: number;
}

export interface Pedido {
  /** Chave local: o request ACP, ou tarefa + ordem de chegada. */
  chave: string;
  task: TaskId;
  questions: AskQuestion[];
  /** Id do pedido ACP; null = pergunta da CLI respondida por novo turno. */
  acp: string | null;
  permissao: boolean;
}

export function tituloDa(t: Task | undefined, id: TaskId): string {
  if (!t) return `Conversa #${id}`;
  const own = t.title?.trim();
  if (own) return own;
  const first = t.prompt.split("\n").find((l) => l.trim())?.trim();
  return first ? (first.length > 70 ? `${first.slice(0, 69)}…` : first) : `Conversa #${id}`;
}

function resultadoDe(s: TaskState): Aviso["resultado"] | null {
  if (s === "Completed") return "ok";
  if (s === "Cancelled") return "parou";
  if (typeof s === "object" && "Failed" in s) return "falhou";
  return null;
}

/** Um ToolUse de pergunta vira pedido; o resto devolve null. */
function pedidoDe(task: TaskId, ev: AgentEvent, seq: number): Pedido | null {
  if (!("ToolUse" in ev) || !isAskTool(ev.ToolUse.name)) return null;
  const questions = parseAsk(ev.ToolUse.input);
  if (!questions) return null;
  const acp = acpAskRef(ev.ToolUse.input);
  const kind = (ev.ToolUse.input as Record<string, unknown> | null)?.acp_kind;
  return { chave: acp ?? `${task}:${seq}`, task, questions, acp, permissao: kind === "permission" };
}

export function useIlhaDados(onAviso: (a: Aviso) => void) {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [atividade, setAtividade] = useState<Record<TaskId, number>>({});
  const [today, setToday] = useState<TodayUsage>({ tokens: 0, cost: 0 });
  const [limite5h, setLimite5h] = useState<RateLimitInfo | null>(null);
  const [media, setMedia] = useState<SystemMedia | null>(null);
  const [capa, setCapa] = useState<string | null>(null);
  const [pedidos, setPedidos] = useState<Pedido[]>([]);

  const estados = useRef<Record<TaskId, TaskState>>({});
  const tasksRef = useRef<Task[]>([]);
  const avisoRef = useRef(onAviso);
  avisoRef.current = onAviso;
  const seq = useRef(0);

  const recarregarTarefas = useCallback(async () => {
    try {
      const lista = await api.tasksList();
      tasksRef.current = lista;
      for (const t of lista) estados.current[t.id] ??= t.state;
      setTasks(lista);
    } catch {
      // a próxima mudança de estado tenta de novo
    }
  }, []);

  const recarregarUso = useCallback(async () => {
    const [hoje, limites] = await Promise.allSettled([api.metricsToday(), api.rateLimits()]);
    if (hoje.status === "fulfilled") setToday(hoje.value);
    if (limites.status === "fulfilled") setLimite5h(limites.value.find((l) => l.window === "five_hour") ?? null);
  }, []);

  // Tarefas, uso e eventos do orquestrador.
  useEffect(() => {
    void recarregarTarefas();
    void recarregarUso();
    let tarefasPend: number | undefined;
    let usoPend: number | undefined;
    const agendarTarefas = () => {
      window.clearTimeout(tarefasPend);
      tarefasPend = window.setTimeout(() => void recarregarTarefas(), 200);
    };
    const agendarUso = () => {
      window.clearTimeout(usoPend);
      usoPend = window.setTimeout(() => void recarregarUso(), 800);
    };
    const tocar = (task: TaskId) => setAtividade((a) => ({ ...a, [task]: Date.now() }));
    const off = onOrch((ev) => {
      if ("StateChanged" in ev) {
        const { task, state } = ev.StateChanged;
        const antes = estados.current[task];
        estados.current[task] = state;
        tocar(task);
        agendarTarefas();
        const res = resultadoDe(state);
        if (res && antes && isTaskActive(antes)) {
          const t = tasksRef.current.find((x) => x.id === task);
          const detalhe = typeof state === "object" && "Failed" in state ? String(state.Failed) : "";
          avisoRef.current({ task, titulo: tituloDa(t, task), resultado: res, detalhe, quando: Date.now() });
          agendarUso();
        }
        // Turno encerrado: pedido ACP pendente morre com ele.
        if (isTaskFinished(state)) setPedidos((p) => p.filter((x) => x.task !== task || !x.acp));
      } else if ("Removed" in ev) {
        agendarTarefas();
        setPedidos((p) => p.filter((x) => x.task !== ev.Removed.task));
      } else if ("Agent" in ev) {
        const { task, event } = ev.Agent;
        if ("Usage" in event || "RateLimit" in event) agendarUso();
        const novo = pedidoDe(task, event, ++seq.current);
        if (novo) {
          tocar(task);
          setPedidos((p) => [...p.filter((x) => x.chave !== novo.chave), novo]);
        } else if ("AcpAnswered" in event) {
          const req = event.AcpAnswered.request;
          setPedidos((p) => p.filter((x) => x.acp !== req));
        } else if ("AskAnswered" in event || "User" in event) {
          setPedidos((p) => p.filter((x) => x.task !== task || x.acp != null));
        }
      }
    });
    const relogio = window.setInterval(() => void recarregarUso(), 60_000);
    return () => {
      window.clearTimeout(tarefasPend);
      window.clearTimeout(usoPend);
      window.clearInterval(relogio);
      void off.then((f) => f());
    };
  }, [recarregarTarefas, recarregarUso]);

  // Mídia: consulta a cada 2,5 s; a capa só quando a faixa muda.
  const faixa = useRef("");
  const lerMedia = useCallback(async () => {
    let m: SystemMedia | null = null;
    try {
      m = await api.mediaIlhaCurrent();
    } catch {
      m = null;
    }
    setMedia(m);
    const chave = m ? `${m.app}|${m.title}|${m.artist}` : "";
    if (chave !== faixa.current) {
      faixa.current = chave;
      if (!m || m.app === "Argus") setCapa(null);
      else void api.mediaSystemArt().then((c) => faixa.current === chave && setCapa(c), () => setCapa(null));
    }
  }, []);
  useEffect(() => {
    void lerMedia();
    const id = window.setInterval(() => void lerMedia(), 2500);
    return () => window.clearInterval(id);
  }, [lerMedia]);

  const comandoMedia = useCallback(
    async (cmd: "PlayPause" | "Next" | "Previous") => {
      try {
        if (media?.app === "Argus") {
          if (cmd === "PlayPause") await api.mediaLocalToggle();
        } else {
          setMedia(await api.mediaSystemCommand(cmd));
        }
      } finally {
        window.setTimeout(() => void lerMedia(), 350);
      }
    },
    [media, lerMedia],
  );

  const tirarPedido = useCallback((chave: string) => setPedidos((p) => p.filter((x) => x.chave !== chave)), []);

  // Cinco não arquivadas, pela atividade mais recente (id maior desempata).
  const recentes = tasks
    .filter((t) => !t.archived)
    .sort((a, b) => (atividade[b.id] ?? 0) - (atividade[a.id] ?? 0) || b.id - a.id)
    .slice(0, 5);
  const ativas = tasks.filter((t) => !t.archived && isTaskActive(t.state)).length;

  return { tasks, recentes, ativas, today, limite5h, media, capa, comandoMedia, pedidos, tirarPedido };
}
