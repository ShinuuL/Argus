/**
 * Funções puras sobre a lista de eventos de uma tarefa: separar o chat
 * principal do chat de cada subagente, montar a árvore e somar o consumo.
 */
import { variantOf, type AgentEvent, type Caracterizacao, type ModelPrice, type Pricing, type SubagentInfo, type TokenUsage } from "@/api";
import { splitPrompt } from "@/views/chat/attachments";

/**
 * Aviso da CLI que cita a organização da conta ("Warning: claude.ai MCP servers
 * blocked ..."): nunca é mostrado.
 */
export function isHiddenNotice(line: string): boolean {
  let text = line.trim();
  if (text.startsWith("[stderr]")) text = text.slice("[stderr]".length).trim();
  return /^warning:\s*claude\.ai mcp servers blocked/i.test(text);
}

/**
 * Nome de uma sessão na tela: o título próprio, quando existe, senão a primeira
 * linha do primeiro pedido.
 *
 * O título gravado já vem cortado em 80 caracteres pelo core (`TITLE_MAX`);
 * `max` aqui é só para quem mostra num espaço menor, como a barra de status.
 */
export function taskTitle(task: { prompt: string; title?: string | null }, max = 80): string {
  const own = semRepeticao(task.title?.trim() ?? "");
  // Pedido só com anexos: o core titulou com o cabeçalho do bloco.
  if (!own || own.startsWith("Arquivos anexados pelo caminho")) return sessionTitle(task.prompt, max);
  const chars = Array.from(own);
  return chars.length > max ? `${chars.slice(0, max).join("")}…` : own;
}

/**
 * Título gravado em dobro ("Assunto XAssunto X", ou cortado no meio da
 * segunda cópia). Até 03/12/2026 o titler juntava o texto em pedaços e o
 * texto inteiro da CLI; o core já não grava assim, e isto conserta na tela
 * os títulos antigos. Só conta como repetição uma segunda cópia de 8 letras
 * ou mais que comece logo depois da primeira, colada.
 */
export function semRepeticao(titulo: string): string {
  const c = Array.from(titulo);
  for (let k = Math.ceil(c.length / 2); k < c.length - 7; k++) {
    const resto = c.slice(k).join("");
    if (resto.length >= 8 && c.slice(0, k).join("").startsWith(resto) && c[k - 1] !== " ") return c.slice(0, k).join("");
  }
  return titulo;
}

/** Título de uma sessão: a primeira linha do primeiro pedido, sem o bloco de anexos. */
export function sessionTitle(prompt: string, max = 80): string {
  const { text: digitado, attachments } = splitPrompt(prompt);
  const soAnexos = attachments.length ? `Anexos: ${attachments.map((a) => a.name).join(", ")}` : "";
  const text = digitado.trim() || soAnexos || prompt.trim();
  const first = (text.split(/\r?\n/).find((l) => l.trim()) ?? "").replace(/\s+/g, " ").trim();
  if (!first) return "(sem texto)";
  const chars = Array.from(first);
  return chars.length > max ? `${chars.slice(0, max).join("")}…` : first;
}

/** Item exibido num chat. */
export type ChatEntry =
  | { type: "user"; text: string }
  /**
   * Resposta a um cartão de pergunta. Abre um turno como o `user`, mas não
   * desenha balão nenhum: quem mostra a resposta é o cartão logo acima, que
   * acha esta entrada e marca as opções escolhidas.
   */
  | { type: "answer"; text: string; picked: string[][]; extra: string[] }
  | { type: "text"; text: string }
  /** `result` chega depois (ToolResult); null = ainda sem saída (rodando, ou histórico antigo). */
  | { type: "tool"; name: string; input: unknown; result: { ok: boolean; output: string } | null }
  | { type: "thinking"; text: string }
  | { type: "result"; ok: boolean; summary: string }
  | { type: "usage"; usage: TokenUsage }
  | { type: "notices"; lines: string[] }
  | { type: "subagent"; id: string }
  /** Linha divisória "Conversa compactada: antes → depois". */
  | { type: "compacted"; pre: number; post: number; trigger: string }
  /** Linha divisória "Agente trocado: X → Y" (ids de provedor). */
  | { type: "switch"; from: string; to: string }
  /** Ferramenta negada por falta de permissão. */
  | { type: "denied"; tool: string; command: string; reason?: string | null }
  /** Aviso da CLI: nova tentativa na API, hook com falha, notificação. */
  | { type: "alert"; level: "info" | "warn" | "err"; text: string }
  /**
   * Hook que disparou: nome ("PreToolUse:Bash"), evento, resultado e o começo da saída.
   * `count` > 1 quando o mesmo hook passou várias vezes seguidas e virou uma linha só.
   */
  | { type: "hook"; name: string; event: string; outcome: string; code: number | null; detail: string; count?: number }
  /** Pasta ainda não confiada no Claude Code: o cartão oferece confiar, como o diálogo da CLI. */
  | { type: "trust"; folder: string; text: string }
  /** Conferência da caracterização que o Argus fez depois do turno. */
  | { type: "carac"; r: Caracterizacao }
  | { type: "unknown"; kind: string };

/** Ferramentas que criam subagente: o `SubagentStart` já vira o cartão. */
export const SPAWN_TOOLS = new Set(["agent", "task"]);

/** Dono do evento (null = agente principal) e o evento sem o invólucro `Scoped`. */
export function unwrap(event: AgentEvent): { owner: string | null; event: AgentEvent } {
  let owner: string | null = null;
  let cur = event;
  // O invólucro mais interno é o dono direto do evento.
  while ("Scoped" in cur) {
    owner = cur.Scoped.subagent;
    cur = cur.Scoped.event;
  }
  return { owner, event: cur };
}

/**
 * Pasta do aviso "this workspace has not been trusted ... set
 * projects["<pasta>"].hasTrustDialogAccepted" da CLI; null em outro texto.
 */
export function untrustedFolder(line: string): string | null {
  if (!line.includes("has not been trusted")) return null;
  const m = /projects\["([^"]+)"\]/.exec(line);
  return m ? m[1] : null;
}

function pushNotice(out: ChatEntry[], line: string): void {
  const text = line
    .split(/\r?\n/)
    .filter((l) => !isHiddenNotice(l))
    .join("\n")
    .trim();
  if (!text) return;
  const last = out[out.length - 1];
  if (last?.type === "notices") last.lines.push(text);
  else out.push({ type: "notices", lines: [text] });
}

/**
 * Itens do chat de `owner` (null = agente principal). Subagentes criados por
 * `owner` viram um cartão; o que acontece dentro deles fica fora.
 */
export function chatEntries(events: AgentEvent[], owner: string | null): ChatEntry[] {
  const out: ChatEntry[] = [];
  /** Posições dos `ToolUse` de criação ainda sem cartão; o `SubagentStart` os substitui. */
  const spawnTools: number[] = [];
  /** Ferramentas comuns ainda sem saída, em ordem: o próximo `ToolResult` é da primeira. */
  const pending: Extract<ChatEntry, { type: "tool" }>[] = [];
  /** Avisos já mostrados: um hook que falha em todo turno aparece só na primeira vez. */
  const seenAlerts = new Set<string>();
  /** Cartões criados por um PermissionRequest (não por um ToolUse). */
  const synthetic = new Set<ChatEntry>();
  for (const raw of events) {
    const { owner: evOwner, event } = unwrap(raw);
    const { kind } = variantOf(event);
    if ("SubagentStart" in event) {
      if (event.SubagentStart.parent !== owner) continue;
      const card: ChatEntry = { type: "subagent", id: event.SubagentStart.id };
      const at = spawnTools.shift();
      if (at != null) out[at] = card;
      else out.push(card);
      continue;
    }
    // Fim, números e "foi para o segundo plano" de um subagente: o cartão dele
    // (subagentTree) mostra; no chat viravam "(evento SubagentDetached)".
    if ("SubagentEnd" in event || "SubagentStats" in event || "SubagentDetached" in event) continue;
    if (evOwner !== owner) continue;
    // Resposta ACP: fecha o cartão do pedido, não o próximo da fila. Vai ao
    // histórico para o cartão não voltar clicável depois de recarregar a janela.
    if ("AcpAnswered" in event) {
      const request = event.AcpAnswered.request;
      const at = out.findIndex(
        (e) =>
          e.type === "tool" &&
          !!e.input &&
          typeof e.input === "object" &&
          (e.input as Record<string, unknown>).acp_request === request,
      );
      const card = at >= 0 ? out[at] : null;
      if (card && card.type === "tool") {
        card.result = { ok: true, output: "" };
        // O cartão é um ToolUse sintético: tirá-lo da fila evita que o próximo
        // ToolResult real seja atribuído a ele.
        const q = pending.indexOf(card);
        if (q >= 0) pending.splice(q, 1);
      }
      continue;
    }
    // Pedido do Claude (control_request can_use_tool): AskUserQuestion vira cartão de pergunta; o resto vira permissão.
    if ("PermissionRequest" in event) {
      const r = event.PermissionRequest;
      const tool = r.tool.toLowerCase();
      // O ToolUse da mesma chamada já está na tela (chega antes do pedido): o
      // pedido entra nele em vez de abrir um segundo cartão igual.
      const same = [...pending].reverse().find((e) => e.name.toLowerCase() === tool && e.result === null);
      if (tool === "askuserquestion") {
        const base = same ? same.input : r.input;
        const input = (base && typeof base === "object" && !Array.isArray(base)) ? { ...(base as Record<string, unknown>) } : {};
        input.__claude_ask_request = r.request;
        if (same) {
          // Fica na fila: o ToolResult da pergunta ainda vem e é dele.
          same.input = input;
        } else {
          const card = out[out.push({ type: "tool", name: "AskUserQuestion", input, result: null }) - 1] as Extract<ChatEntry, { type: "tool" }>;
          synthetic.add(card);
          pending.push(card);
        }
        continue;
      }
      const card = { type: "tool", name: "__permission__", input: r, result: null } as Extract<ChatEntry, { type: "tool" }>;
      const at = tool === "exitplanmode" && same ? out.indexOf(same) : -1;
      if (at >= 0) {
        // O plano já aparecia como "Plano proposto": o cartão de aprovação toma
        // o lugar dele. O ToolUse sai da tela mas continua na fila para receber
        // o ToolResult do ExitPlanMode.
        out[at] = card;
      } else {
        out.push(card);
        pending.push(card);
      }
      synthetic.add(card);
      continue;
    }
    // Resposta de permissão/pergunta do Claude: fecha o cartão do pedido.
    if ("PermissionAnswered" in event) {
      const request = event.PermissionAnswered.request;
      const allowed = event.PermissionAnswered.allowed;
      const at = out.findIndex((e) => {
        if (e.type !== "tool" || !e.input || typeof e.input !== "object") return false;
        const inp = e.input as Record<string, unknown>;
        return (e.name === "__permission__" && inp.request === request) || (e.name === "AskUserQuestion" && inp.__claude_ask_request === request);
      });
      const card = at >= 0 ? out[at] : null;
      if (card && card.type === "tool") {
        card.result = { ok: allowed, output: allowed ? "Respondido" : "Negado" };
        // Só o cartão criado pelo pedido sai da fila; o ToolUse real que
        // recebeu o pedido espera o ToolResult dele.
        const q = synthetic.has(card) ? pending.indexOf(card) : -1;
        if (q >= 0) pending.splice(q, 1);
      }
      continue;
    }
    // Um turno novo descarta saídas que nunca vieram (turno interrompido).
    // A resposta de um cartão abre turno igual, então limpa igual.
    // Fim de turno também zera: um turno cancelado deixa ferramenta sem saída, e a
    // saída de um "!" rodado depois seria pendurada nela.
    if ("User" in event || "AskAnswered" in event || "Result" in event) pending.length = 0;
    if ("AskAnswered" in event) {
      out.push({ type: "answer", ...event.AskAnswered });
      continue;
    }
    if ("Denied" in event) {
      out.push({ type: "denied", ...event.Denied });
      continue;
    }
    if ("Hook" in event) {
      // O mesmo hook passando várias vezes seguidas (um PreToolUse por comando de
      // um subagente, por exemplo) vira uma linha "· ok · 13×", não uma lista.
      const prev = out[out.length - 1];
      const same = prev?.type === "hook" && prev.name === event.Hook.name && prev.event === event.Hook.event ? prev : null;
      // "started" logo depois do mesmo hook: o fim dele vem a seguir e entra na contagem.
      if (event.Hook.outcome === "started" && same && (same.outcome === "success" || same.outcome === "started")) continue;
      if (event.Hook.outcome === "success" && same && (same.outcome === "success" || same.outcome === "started")) {
        const count = same.outcome === "success" ? (same.count ?? 1) + 1 : (same.count ?? 0) + 1;
        out[out.length - 1] = { ...same, outcome: "success", count, detail: event.Hook.detail || same.detail };
        continue;
      }
      // hook_started seguido de hook_response do mesmo hook: atualiza a linha (fica "rodando" -> resultado).
      if (event.Hook.outcome !== "started" && prev?.type === "hook" && prev.outcome === "started" && prev.name === event.Hook.name && prev.event === event.Hook.event) {
        out[out.length - 1] = { ...prev, ...event.Hook };
        continue;
      }
      out.push({ type: "hook", ...event.Hook });
      continue;
    }
    if ("Caracterizacao" in event) {
      out.push({ type: "carac", r: event.Caracterizacao });
      continue;
    }
    if ("Notice" in event) {
      if (seenAlerts.has(event.Notice.text)) continue;
      seenAlerts.add(event.Notice.text);
      out.push({ type: "alert", ...event.Notice });
      continue;
    }
    if ("Compacted" in event) {
      const c = event.Compacted;
      out.push({ type: "compacted", pre: c.pre_tokens, post: c.post_tokens, trigger: c.trigger });
      continue;
    }
    if ("ProviderSwitch" in event) {
      const last = out[out.length - 1];
      // Trocas seguidas sem nenhuma mensagem no meio viram uma divisória só.
      if (last?.type === "switch") {
        if (last.from === event.ProviderSwitch.to) out.pop();
        else last.to = event.ProviderSwitch.to;
      } else out.push({ type: "switch", ...event.ProviderSwitch });
      continue;
    }
    if ("User" in event) out.push({ type: "user", text: event.User });
    else if ("Text" in event) {
      if (event.Text.trim()) out.push({ type: "text", text: event.Text });
    } else if ("ToolUse" in event) {
      const tool: Extract<ChatEntry, { type: "tool" }> = { type: "tool", name: event.ToolUse.name, input: event.ToolUse.input, result: null };
      if (SPAWN_TOOLS.has(event.ToolUse.name.toLowerCase())) spawnTools.push(out.length);
      else pending.push(tool);
      out.push(tool);
    } else if ("ToolResult" in event) {
      const tool = pending.shift();
      if (tool) tool.result = { ok: event.ToolResult.ok, output: event.ToolResult.output };
    } else if ("Thinking" in event) {
      if (event.Thinking.trim()) out.push({ type: "thinking", text: event.Thinking });
    } else if ("Result" in event) {
      // O turno de compactação termina com um resultado vazio: a divisória já diz tudo.
      if (out[out.length - 1]?.type === "compacted" && !event.Result.summary.trim()) continue;
      out.push({ type: "result", ok: event.Result.ok, summary: event.Result.summary });
    }
    else if ("Usage" in event) out.push({ type: "usage", usage: event.Usage });
    else if ("Raw" in event) {
      const folder = untrustedFolder(event.Raw);
      if (folder == null) pushNotice(out, event.Raw);
      else if (!seenAlerts.has(`trust:${folder}`)) {
        seenAlerts.add(`trust:${folder}`);
        out.push({ type: "trust", folder, text: event.Raw.replace(/^\s*\[stderr\]\s*/, "").trim() });
      }
    }
    // Eventos que não são conversa: id de sessão, ocupação do contexto, limite
    // do plano e o aviso de compactação em andamento. Cada um tem o seu lugar
    // na interface (pílula, popover); no meio do chat viravam "(evento …)".
    else if ("Session" in event || "Context" in event || "RateLimit" in event || "Compacting" in event) continue;
    else out.push({ type: "unknown", kind });
  }
  return out;
}

/** Subagente com os horários que a tela conhece (ms). */
export interface SubagentNode extends SubagentInfo {
  startedAt: number | null;
  endedAt: number | null;
  depth: number;
}

/** Início e fim (ms) de cada subagente, por id; null = desconhecido. */
export type SubagentTimes = Record<string, { startedAt: number | null; endedAt: number | null }>;

/**
 * Subagentes da tarefa em ordem de árvore (pai antes dos filhos), com a
 * profundidade de cada um. Mesma regra de `provider::subagents_of` do core.
 */
export function subagentTree(events: AgentEvent[], times: SubagentTimes = {}): SubagentNode[] {
  const flat: SubagentNode[] = [];
  const byId = new Map<string, SubagentNode>();
  for (const raw of events) {
    const { event } = unwrap(raw);
    if ("SubagentStart" in event) {
      const s = event.SubagentStart;
      const t = times[s.id];
      const node: SubagentNode = {
        ...s,
        done: false,
        background: false,
        ok: null,
        result: null,
        model: null,
        duration_ms: null,
        startedAt: t?.startedAt ?? null,
        endedAt: null,
        depth: 0,
      };
      byId.set(s.id, node);
      flat.push(node);
    } else if ("SubagentDetached" in event) {
      const node = byId.get(event.SubagentDetached.id);
      if (node) node.background = true;
    } else if ("SubagentEnd" in event) {
      const node = byId.get(event.SubagentEnd.id);
      if (node) {
        node.done = true;
        node.background = false;
        node.ok = event.SubagentEnd.ok;
        node.result = event.SubagentEnd.result;
        node.endedAt = times[node.id]?.endedAt ?? null;
      }
    } else if ("SubagentStats" in event) {
      const node = byId.get(event.SubagentStats.id);
      if (node) {
        node.model = event.SubagentStats.model;
        node.duration_ms = event.SubagentStats.duration_ms;
      }
    }
  }
  const out: SubagentNode[] = [];
  const placed = new Set<SubagentNode>();
  const visit = (parent: string | null, depth: number) => {
    for (const node of flat) {
      if (node.parent !== parent || placed.has(node)) continue;
      node.depth = depth;
      placed.add(node);
      out.push(node);
      visit(node.id, depth + 1);
    }
  };
  visit(null, 0);
  // Pai desconhecido (histórico cortado): mostra na raiz em vez de sumir.
  for (const node of flat) if (!placed.has(node)) out.push(node);
  return out;
}

export type SubagentStatus = "running" | "background" | "ok" | "error" | "interrupted";

/**
 * `taskActive` = o turno ainda roda.
 *
 * Subagente sem fim com a tarefa parada só é interrupção se ele estava preso ao
 * turno. Quem foi solto em segundo plano (`background`) continua vivo depois que
 * a CLI devolve o turno — marcá-lo como "interrompido" fazia relançar trabalho
 * que estava andando.
 */
export function subagentStatus(node: Pick<SubagentInfo, "done" | "ok" | "background">, taskActive: boolean): SubagentStatus {
  if (node.done) return node.ok === false ? "error" : "ok";
  if (node.background) return taskActive ? "running" : "background";
  return taskActive ? "running" : "interrupted";
}

export function subagentStatusLabel(status: SubagentStatus): string {
  switch (status) {
    case "running":
      return "rodando";
    case "background":
      return "em segundo plano";
    case "ok":
      return "concluído";
    case "error":
      return "falhou";
    case "interrupted":
      return "interrompido";
  }
}

/** 8s, 2min 05s, 1h 03min. */
export function formatDuration(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}min ${String(s % 60).padStart(2, "0")}s`;
  return `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}min`;
}

/** Duração do subagente; null quando a tela não conhece o início (ou o fim de um já terminado). */
export function subagentDuration(node: SubagentNode, status: SubagentStatus, nowMs: number): string | null {
  if (status !== "running" && status !== "background" && node.duration_ms != null) {
    return formatDuration(node.duration_ms);
  }
  if (node.startedAt == null) return null;
  // "em segundo plano" também é tempo correndo: ele não parou, só saiu do turno.
  if (status === "running" || status === "background") return formatDuration(nowMs - node.startedAt);
  if (node.endedAt == null) return null;
  return formatDuration(node.endedAt - node.startedAt);
}

export function subagentModelLabel(model: string | null): string | null {
  if (!model) return null;
  const match = /^claude-(opus|sonnet|haiku|fable)-(\d+)-(\d+)/i.exec(model);
  if (!match) return model;
  const family = match[1][0].toUpperCase() + match[1].slice(1).toLowerCase();
  return `${family} ${match[2]}.${match[3]}`;
}

export function capitalizeSentenceStart(text: string): string {
  return text.replace(/^(\s*\p{Ll})/u, (first) => first.toLocaleUpperCase("pt-BR"));
}

/** Resumo de um aviso (stderr/sistema): primeira linha, até 90 caracteres. */
export function noticeSummary(raw: string): string {
  const lines = raw.trim().split(/\r?\n/);
  let first = (lines[0] ?? "").trim();
  if (first.startsWith("[stderr]")) first = first.slice("[stderr]".length).trim();
  const chars = Array.from(first);
  const cut = chars.slice(0, 90).join("");
  return chars.length > 90 || lines.length > 1 ? `${cut}…` : cut;
}

/** Preço de um modelo gratuito: o mesmo zero de `is_free_model` em `metrics.rs`. */
const FREE_PRICE: ModelPrice = { input: 0, output: 0, cache_read: 0, cache_write: 0 };

/** Mesma regra de `Pricing::price_for` do core: a chave mais longa contida no nome do modelo. */
function priceFor(pricing: Pricing, model: string | null) {
  if (!model) return pricing.fallback;
  const m = model.toLowerCase();
  // Modelos `-free` (OpenCode), `:free` (OpenRouter) e `/free` custam 0. Sem
  // isto a tela mostrava "equivalente em API" para `opencode/beam-free`, mesmo
  // com a CLI reportando `cost: 0`: o frontend recalculava pelo fallback.
  if (m.endsWith("-free") || m.endsWith(":free") || m.endsWith("/free")) return FREE_PRICE;
  let best: string | null = null;
  for (const key of Object.keys(pricing.models)) {
    if (m.includes(key.toLowerCase()) && (best == null || key.length > best.length)) best = key;
  }
  return best ? pricing.models[best] : pricing.fallback;
}

/** Custo equivalente em API (USD) de um uso; mesma regra de `Pricing::cost` do core. */
export function usageCost(usage: TokenUsage, pricing: Pricing): number {
  if (pricing.prefer_reported && usage.cost_usd != null && usage.cost_usd > 0) return usage.cost_usd;
  const p = priceFor(pricing, usage.model);
  return (
    (usage.input_tokens * p.input +
      usage.output_tokens * p.output +
      usage.cache_read * p.cache_read +
      usage.cache_write * p.cache_write) /
    1e6
  );
}

export interface UsageTotals {
  input_tokens: number;
  output_tokens: number;
  cache_read: number;
  cache_write: number;
  turns: number;
  /** Custo equivalente em API (USD); null sem tabela de preços. */
  cost: number | null;
}

/** Média do contexto ocupado por chamada principal (entrada + cache). */
export function averageContext(events: AgentEvent[]): number | null {
  const contexts = events.flatMap((event) => "Context" in event ? [event.Context] : []);
  if (!contexts.length) return null;
  return Math.round(contexts.reduce((sum, ctx) => sum + ctx.input_tokens + ctx.cache_read + ctx.cache_write, 0) / contexts.length);
}

/** Soma dos `Usage` do agente principal (o do claude já inclui os subagentes). */
export function usageTotals(events: AgentEvent[], pricing: Pricing | null): UsageTotals {
  const t: UsageTotals = { input_tokens: 0, output_tokens: 0, cache_read: 0, cache_write: 0, turns: 0, cost: pricing ? 0 : null };
  for (const event of events) {
    if (!("Usage" in event)) continue;
    const u = event.Usage;
    t.input_tokens += u.input_tokens;
    t.output_tokens += u.output_tokens;
    t.cache_read += u.cache_read;
    t.cache_write += u.cache_write;
    t.turns += 1;
    if (pricing && t.cost != null) t.cost += usageCost(u, pricing);
  }
  return t;
}

/** Um turno da conversa: a fala do usuário (se houver) e o que o agente fez até a próxima. */
export interface Turn {
  user: string | null;
  items: ChatEntry[];
}

export function splitTurns(entries: ChatEntry[]): Turn[] {
  const turns: Turn[] = [];
  for (const entry of entries) {
    if (entry.type === "user") turns.push({ user: entry.text, items: [] });
    // Resposta de cartão: abre um turno como a fala do usuário (senão o que o
    // agente responde depois ficaria colado no turno anterior), mas sem texto —
    // ela não é um balão, e sim o cartão acima ficando preenchido.
    else if (entry.type === "answer") turns.push({ user: null, items: [entry] });
    // A divisória de troca de agente fica entre os turnos, fora do agrupamento de passos.
    else if (entry.type === "switch") turns.push({ user: null, items: [entry] }, { user: null, items: [] });
    else {
      if (turns.length === 0) turns.push({ user: null, items: [] });
      turns[turns.length - 1].items.push(entry);
    }
  }
  return turns.filter((t) => t.user != null || t.items.length > 0);
}

/**
 * Num turno terminado, o que veio antes da resposta final (ferramentas, textos
 * intermediários, subagentes) vira um grupo "N passos" recolhido. Devolve o
 * índice da resposta final em `items`, ou -1 quando não há o que agrupar.
 */
export function stepsCut(items: ChatEntry[]): number {
  let last = -1;
  for (let i = items.length - 1; i >= 0; i--) {
    if (items[i].type === "text") {
      last = i;
      break;
    }
  }
  if (last <= 0) return -1;
  const before = items.slice(0, last);
  return before.some((e) => e.type === "tool" || e.type === "subagent") ? last : -1;
}

export function stepsLabel(items: ChatEntry[]): string {
  const steps = items.filter((e) => e.type === "tool" || e.type === "text" || e.type === "subagent").length;
  const subs = items.filter((e) => e.type === "subagent").length;
  const label = steps === 1 ? "1 passo" : `${steps} passos`;
  return subs > 0 ? `${label} · ${subs === 1 ? "1 subagente" : `${subs} subagentes`}` : label;
}

/** Itens que o grupo "N passos" recolhe: o comando e a saída dele, raciocínio, uso e hook que passou. */
const FOLDABLE = new Set<ChatEntry["type"]>(["tool", "subagent", "thinking", "usage"]);
const foldable = (e: ChatEntry) => FOLDABLE.has(e.type) || (e.type === "hook" && e.outcome === "success");

export type StepSegment =
  | { fold: true; start: number; items: ChatEntry[] }
  | { fold: false; index: number; entry: ChatEntry };

/**
 * Divide os passos em trechos recolhíveis (ferramentas seguidas) e itens que
 * ficam sempre à vista (texto do agente, avisos, negações). Antes o grupo
 * inteiro recolhia, e recolher um bloco de comandos escondia junto o texto e
 * os avisos entre eles.
 *
 * Um trecho vira grupo quando tem ao menos uma ferramenta ou subagente, mesmo
 * que seja uma só: se a primeira ficasse avulsa e a segunda criasse o grupo, o
 * bloco remontaria no meio do turno (fechando o que estava aberto). Trecho só
 * de raciocínio, uso ou hook fica avulso, em vez de virar "0 passos".
 */
export function foldRuns(items: ChatEntry[]): StepSegment[] {
  const out: StepSegment[] = [];
  let run: { start: number; items: ChatEntry[] } | null = null;
  const flush = () => {
    if (!run) return;
    if (run.items.some((e) => e.type === "tool" || e.type === "subagent")) out.push({ fold: true, start: run.start, items: run.items });
    else run.items.forEach((entry, k) => out.push({ fold: false, index: run!.start + k, entry }));
    run = null;
  };
  items.forEach((entry, i) => {
    if (foldable(entry)) {
      if (!run) run = { start: i, items: [] };
      run.items.push(entry);
    } else {
      flush();
      out.push({ fold: false, index: i, entry });
    }
  });
  flush();
  return out;
}
