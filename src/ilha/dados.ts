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

/** Pedidos depois de um evento do agente; null = o evento não mexe neles. */
function pedidosAposAgente(task: TaskId, event: AgentEvent, novo: Pedido | null): ((p: Pedido[]) => Pedido[]) | null {
  if (novo) return (p) => [...p.filter((x) => x.chave !== novo.chave), novo];
  if ("AcpAnswered" in event) {
    const req = event.AcpAnswered.request;
    return (p) => p.filter((x) => x.acp !== req);
  }
  if ("AskAnswered" in event || "User" in event) return (p) => p.filter((x) => x.task !== task || x.acp != null);
  return null;
}

/** Tarefas, uso do dia, limite de 5 h e pedidos, pelos eventos do orquestrador. */
function useOrquestrador(onAviso: (a: Aviso) => void) {
  const [tasks, setTasks] = useState<Task[]>([]);
  const [atividade, setAtividade] = useState<Record<TaskId, number>>({});
  const [today, setToday] = useState<TodayUsage>({ tokens: 0, cost: 0 });
  const [limite5h, setLimite5h] = useState<RateLimitInfo | null>(null);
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

    const mudouEstado = (task: TaskId, state: TaskState) => {
      const antes = estados.current[task];
      estados.current[task] = state;
      tocar(task);
      // O estado novo entra na lista na hora; a recarga completa vem 200 ms
      // depois. Sem isto o aviso dizia "Turno concluído" com a linha ainda
      // em "Rodando" (visto na validação de 10/12/2026).
      if (tasksRef.current.some((x) => x.id === task)) {
        const lista = tasksRef.current.map((x) => (x.id === task ? { ...x, state } : x));
        tasksRef.current = lista;
        setTasks(lista);
      }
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
    };

    const eventoDoAgente = (task: TaskId, event: AgentEvent) => {
      if ("Usage" in event || "RateLimit" in event) agendarUso();
      const novo = pedidoDe(task, event, ++seq.current);
      if (novo) tocar(task);
      const mudar = pedidosAposAgente(task, event, novo);
      if (mudar) setPedidos(mudar);
    };

    const off = onOrch((ev) => {
      if ("StateChanged" in ev) mudouEstado(ev.StateChanged.task, ev.StateChanged.state);
      else if ("Removed" in ev) {
        agendarTarefas();
        setPedidos((p) => p.filter((x) => x.task !== ev.Removed.task));
      } else if ("Agent" in ev) eventoDoAgente(ev.Agent.task, ev.Agent.event);
    });
    const relogio = window.setInterval(() => void recarregarUso(), 60_000);
    return () => {
      window.clearTimeout(tarefasPend);
      window.clearTimeout(usoPend);
      window.clearInterval(relogio);
      void off.then((f) => f());
    };
  }, [recarregarTarefas, recarregarUso]);

  const tirarPedido = useCallback((chave: string) => setPedidos((p) => p.filter((x) => x.chave !== chave)), []);

  // Cinco não arquivadas, pela atividade mais recente (id maior desempata).
  const recentes = tasks
    .filter((t) => !t.archived)
    .sort((a, b) => (atividade[b.id] ?? 0) - (atividade[a.id] ?? 0) || b.id - a.id)
    .slice(0, 5);
  const ativas = tasks.filter((t) => !t.archived && isTaskActive(t.state)).length;
  return { tasks, recentes, ativas, today, limite5h, pedidos, tirarPedido };
}

type Base = { chave: string; bruta: number; pos: number; t: number; tocando: boolean };

/**
 * Onde a contagem da posição recomeça. Só continua se já estava tocando: ao
 * sair da pausa o relógio recomeça agora, não da última consulta pausada (a
 * barra pulava até 2,5 s).
 */
function novaBase(b: Base | null, m: SystemMedia | null, chave: string): Base | null {
  const bruta = m?.position_ms;
  if (!m || bruta == null) return null;
  const mesma = b && b.chave === chave && b.bruta === bruta && m.playing && b.tocando;
  if (!mesma) return { chave, bruta, pos: bruta, t: Date.now(), tocando: m.playing };
  b.bruta = bruta;
  return b;
}

/** Posição atual da faixa, avançada no relógio local desde a última consulta. */
function comPosicao(media: SystemMedia | null, b: Base | null): SystemMedia | null {
  if (!media || !b || media.position_ms == null) return media;
  const posicao = Math.min(media.duration_ms ?? Infinity, b.pos + (media.playing ? Math.max(0, Date.now() - b.t) : 0));
  return { ...media, position_ms: Math.round(posicao) };
}

/**
 * Mídia: consulta a cada 2,5 s; a capa só quando a faixa muda.
 * A posição avança no relógio local entre as consultas. Alguns players
 * (Chromium, Brave) devolvem em `Position` o valor da última mudança de
 * estado, não o atual: posição repetida tocando não reinicia a contagem.
 */
function useMidia() {
  const [media, setMedia] = useState<SystemMedia | null>(null);
  const [capa, setCapa] = useState<string | null>(null);
  const faixa = useRef("");
  const base = useRef<Base | null>(null);
  const receberMedia = useCallback((m: SystemMedia | null) => {
    setMedia(m);
    const chave = m ? `${m.app}|${m.title}|${m.artist}` : "";
    base.current = novaBase(base.current, m, chave);
    // A capa segue o endereço publicado pelo player, não só a faixa: o Brave
    // troca o título antes e publica a miniatura nova depois, e a ilha ficava
    // com a capa do vídeo anterior.
    const chaveCapa = m ? `${chave}|${m.art_key ?? ""}` : "";
    if (chaveCapa !== faixa.current) {
      faixa.current = chaveCapa;
      if (!m || m.app === "Argus") setCapa(null);
      else void api.mediaSystemArt().then((c) => faixa.current === chaveCapa && setCapa(c), () => setCapa(null));
    }
  }, []);
  const lerMedia = useCallback(async () => {
    let m: SystemMedia | null = null;
    try {
      m = await api.mediaIlhaCurrent();
    } catch {
      m = null;
    }
    receberMedia(m);
  }, [receberMedia]);
  useEffect(() => {
    void lerMedia();
    const id = window.setInterval(() => void lerMedia(), 2500);
    return () => window.clearInterval(id);
  }, [lerMedia]);
  // Relógio da barra de progresso: só corre com mídia tocando.
  const [, setTique] = useState(0);
  const tocandoAgora = media?.playing ?? false;
  useEffect(() => {
    if (!tocandoAgora) return;
    const id = window.setInterval(() => setTique((n) => n + 1), 1000);
    return () => window.clearInterval(id);
  }, [tocandoAgora]);
  /**
   * A capa não carregou (o player ainda gravava o arquivo, ou trocou): volta ao
   * ícone e pede de novo na próxima consulta, no máximo duas vezes por faixa.
   */
  const tentativasCapa = useRef<{ chave: string; n: number }>({ chave: "", n: 0 });
  const capaFalhou = useCallback(() => {
    setCapa(null);
    const t = tentativasCapa.current;
    if (t.chave !== faixa.current) tentativasCapa.current = { chave: faixa.current, n: 0 };
    if (tentativasCapa.current.n < 2) {
      tentativasCapa.current.n += 1;
      faixa.current = "";
    }
  }, []);

  const comandoMedia = useCallback(
    async (cmd: "PlayPause" | "Next" | "Previous") => {
      try {
        if (media?.app === "Argus") {
          if (cmd === "PlayPause") await api.mediaLocalToggle();
        } else {
          receberMedia(await api.mediaSystemCommand(cmd));
        }
      } finally {
        window.setTimeout(() => void lerMedia(), 350);
      }
    },
    [media, lerMedia, receberMedia],
  );

  return { media: comPosicao(media, base.current), capa, capaFalhou, comandoMedia };
}

export function useIlhaDados(onAviso: (a: Aviso) => void) {
  const o = useOrquestrador(onAviso);
  const m = useMidia();
  return { ...o, ...m };
}
