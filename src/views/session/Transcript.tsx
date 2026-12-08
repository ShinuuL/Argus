/**
 * Transcrição de um chat (principal ou de subagente): coluna central, fala do
 * usuário em caixa, resposta em Markdown, ferramentas em linhas recolhidas e,
 * no turno terminado, os passos intermediários agrupados em "N passos".
 */
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, errorMessage, formatTokensPt, formatUsdPt, type Path, type Pricing, type TokenUsage } from "@/api";
import { Icon } from "@/shell/icons";
import { MessageView } from "@/views/chat";
import { acpAskRef, isAskTool, parseAsk, splitAskBlock } from "./ask";
import { AskCard } from "./AskCard";
import { SudoCard, splitSudoBlocks } from "./SudoCard";
import { allowAndRetry } from "./actions";
import { QuoteAction, SelectionBar, useQuoteSelection } from "./quote";
import { CavemanAction } from "./caveman";
import { Dot, ThinkingRow, TimelineItem, ToolRow, toolSummary } from "./ToolRow";
import {
  noticeSummary,
  splitTurns,
  stepsCut,
  stepsLabel,
  subagentDuration,
  subagentStatus,
  subagentStatusLabel,
  usageCost,
  type ChatEntry,
  type SubagentNode,
} from "./events";

/** Avisos da CLI (stderr/sistema): discretos e recolhidos, com o texto completo ao expandir. */
function Notices({ lines }: { lines: string[] }) {
  return (
    <details className="wb-notice">
      <summary>
        <Icon name="alert" size={12} /> {noticeSummary(lines[0])}
        {lines.length > 1 && ` (+${lines.length - 1})`}
      </summary>
      <pre>{lines.join("\n")}</pre>
    </details>
  );
}

function UsageLine({ usage, pricing }: { usage: TokenUsage; pricing: Pricing | null }) {
  return (
    <div className="cv-usage" tabIndex={0}>
      {formatTokensPt(usage.input_tokens)} entrada · {formatTokensPt(usage.output_tokens)} saída · cache{" "}
      {formatTokensPt(usage.cache_read)} lido · {formatTokensPt(usage.cache_write)} gravado
      {usage.model && ` · ${usage.model}`}
      {pricing && ` · ${formatUsdPt(usageCost(usage, pricing))} equivalente em API`}
    </div>
  );
}

/**
 * Ferramenta negada por falta de permissão: diz qual comando foi negado e
 * oferece liberá-lo no projeto (entra em "Comandos permitidos ao agente").
 */
function DeniedLine({
  tool,
  command,
  reason,
  project,
  onRetry,
}: {
  tool: string;
  command: string;
  /** Motivo dado pela CLI quando não foi a lista de comandos liberados. */
  reason?: string | null;
  project: Path | null;
  onRetry?: (text: string) => Promise<void>;
}) {
  const [state, setState] = useState<"idle" | "saving" | "done">("idle");
  const [error, setError] = useState<string | null>(null);
  const shell = tool === "Bash" || tool === "PowerShell";
  const canAllow = shell && !!command && !command.includes("\n") && project != null;
  const allow = async () => {
    if (!project) return;
    setState("saving");
    try {
      await api.permissionsAllowDenied(project, tool, command);
      setState("done");
      setError(null);
    } catch (e) {
      setState("idle");
      setError(errorMessage(e));
    }
  };
  const [retried, setRetried] = useState(false);
  const allowRetry = async () => {
    if (!project || !onRetry) return;
    setState("saving");
    try {
      await allowAndRetry(project, tool, command, onRetry);
      setRetried(true);
      setState("done");
      setError(null);
    } catch (e) {
      setState("idle");
      setError(errorMessage(e));
    }
  };
  // Comando grande (heredoc, script colado) não pode virar uma parede no meio
  // da conversa: mostra as primeiras linhas e abre o resto sob pedido.
  const long = command.length > 180 || command.split("\n").length > 3;
  const [open, setOpen] = useState(false);
  const why =
    state === "done"
      ? retried
        ? "Liberado neste projeto; o agente foi avisado para rodar de novo."
        : "Liberado neste projeto. Vale a partir do próximo turno: peça de novo."
      : reason
        ? reason
        : shell
        ? "Não está entre os comandos liberados ao agente."
        : "O agente não tem permissão para isso nesta pasta.";
  return (
    <TimelineItem dot={<Dot status="warn" />}>
      <div className={`cv-denied${state === "done" ? " done" : ""}`} role="status">
        <div className="cv-denied-h">
          <span className="cv-denied-ic">
            <Icon name="shield" size={13} />
          </span>
          <span className="cv-denied-t">
            <b>{shell ? "Comando negado" : "Ferramenta negada"}</b>
            {!shell && <span className="cv-denied-tool">{tool}</span>}
          </span>
          {canAllow && state !== "done" && (
            <span className="cv-denied-acts">
              <button
                type="button"
                className="ui-btn g sm"
                disabled={state === "saving"}
                title="Acrescenta este comando exato aos comandos permitidos do projeto (aba Configurações)"
                onClick={() => void allow()}
              >
                {state === "saving" ? "Liberando…" : "Liberar no projeto"}
              </button>
              {onRetry && (
                <button
                  type="button"
                  className="ui-btn sm"
                  disabled={state === "saving"}
                  title="Libera este comando no projeto e pede ao agente que rode de novo"
                  onClick={() => void allowRetry()}
                >
                  Liberar e repetir
                </button>
              )}
            </span>
          )}
        </div>
        {command && (
          <div className={`cv-denied-cmd${long && !open ? " fechado" : ""}`}>
            <pre>{command}</pre>
            {long && (
              <button type="button" className="cv-denied-mais" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
                {open ? "Recolher" : `Ver tudo (${command.split("\n").length > 1 ? `${command.split("\n").length} linhas` : `${command.length} caracteres`})`}
              </button>
            )}
          </div>
        )}
        <p className="cv-denied-why">
          {why}
          {error && <span className="err"> {error}</span>}
        </p>
      </div>
    </TimelineItem>
  );
}

export interface SubagentCardProps {
  node: SubagentNode;
  taskActive: boolean;
  now: number;
  onOpen(id: string): void;
}

/** Linha "subagente X" no chat de quem o criou; clicar abre o chat dele (somente leitura). */
export function SubagentCard({ node, taskActive, now, onOpen }: SubagentCardProps) {
  const status = subagentStatus(node, taskActive);
  const duration = subagentDuration(node, status, now);
  return (
    <TimelineItem
      dot={
        <Dot
          status={status === "interrupted" ? "none" : status === "background" ? "warn" : status}
          title={subagentStatusLabel(status)}
        />
      }
    >
      <button type="button" className="tl-row ses-sub-card" title="Abrir o chat do subagente (somente leitura)" onClick={() => onOpen(node.id)}>
        <Icon name="bot" size={13} className="tl-row-ic" />
        <b>{node.subagent_type || "Agent"}</b>
        <span className="tl-row-sum ses-sub-desc">{node.description || node.id}</span>
        <span className="ses-sub-meta">
          <span className={`ses-st ${status}`}>{subagentStatusLabel(status)}</span>
          {duration && ` · ${duration}`}
        </span>
        <Icon name="chevronRight" size={12} className="tl-chev" />
      </button>
    </TimelineItem>
  );
}

/**
 * O que o agente está fazendo agora, em uma linha: a última ferramenta sem
 * saída, o raciocínio ou a resposta sendo escrita.
 */
export function liveActivity(entries: ChatEntry[], base: string | null): string {
  for (let i = entries.length - 1; i >= 0; i--) {
    const e = entries[i];
    // A resposta de um cartão abre turno como a fala do usuário: pára aqui.
    if (e.type === "user" || e.type === "answer") break;
    if (e.type === "tool") {
      if (e.result) break;
      const sum = toolSummary(e.name, e.input, base);
      return sum ? `${e.name} · ${sum}` : e.name;
    }
    if (e.type === "thinking") return "pensando…";
    if (e.type === "text") return "escrevendo a resposta…";
    if (e.type === "subagent") return "esperando o subagente…";
  }
  return "trabalhando…";
}

/**
 * Linha "o agente está trabalhando…", com o passo atual e o sinal de vida.
 *
 * O sinal é a esteira, não os três pontos pulando que todo chat usa: um traço
 * que se desenha, fica pronto e sai pela esquerda enquanto o próximo entra
 * pela direita — o gesto conclui, como um passo do agente conclui.
 *
 * São duas cópias do mesmo caminho (a segunda com meio ciclo de atraso); o CSS
 * em session.css cuida do desenho e do deslize.
 */
/**
 * Linha "trabalhando" com a esteira. Com `stalledMin` (CLI muda há N minutos)
 * a esteira para e o texto diz isso: uma sessão travada não pode parecer igual
 * a uma que está trabalhando.
 */
export function WorkingLine({ activity, stalledMin }: { activity?: string; stalledMin?: number }) {
  if (stalledMin != null) {
    return (
      <div className="cv-working stalled" role="status" aria-live="polite">
        <Icon name="clock" size={14} />
        <span className="cv-working-text">
          {`Parado: a CLI não responde há ${stalledMin < 1 ? "menos de 1" : stalledMin} min`}
          {activity ? ` · último passo: ${activity}` : ""}
        </span>
      </div>
    );
  }
  return (
    <div className="cv-working" role="status" aria-live="polite">
      <span className="cv-belt" aria-hidden="true">
        <svg viewBox="0 0 26 18" width="26" height="18" fill="none">
          <path d="M2 13l4-6 4 4 4-7 4 5" />
          <path d="M2 13l4-6 4 4 4-7 4 5" />
        </svg>
      </span>
      <span className="cv-working-text">{activity ?? "trabalhando…"}</span>
    </div>
  );
}

/** Texto do agente ainda sendo gerado: o mesmo visual do bloco de texto final. */
export function DraftText({ text }: { text: string }) {
  return (
    <TimelineItem dot={<Dot status="text" />} className="tl-text tl-draft">
      <MessageView event={{ Text: text }} />
    </TimelineItem>
  );
}

export interface TranscriptProps {
  entries: ChatEntry[];
  /** Subagentes por id, para os cartões. */
  subagents: Map<string, SubagentNode>;
  taskActive: boolean;
  now: number;
  pricing: Pricing | null;
  onOpenSubagent(id: string): void;
  /** Agrupa os passos dos turnos terminados (desligado no chat de subagente). */
  group?: boolean;
  /** Conteúdo fixo antes e depois das mensagens (prompt do subagente, "trabalhando…"). */
  before?: ReactNode;
  after?: ReactNode;
  /** Item ao vivo no fim da linha do tempo do último turno (texto ainda sendo gerado). */
  liveItem?: ReactNode;
  /** Muda enquanto o conteúdo de `after` cresce (texto sendo gerado): acompanha o fim. */
  follow?: number;
  /** Muda quando o chat exibido troca: volta a rolagem para o fim. */
  resetKey?: string;
  /** Nome de exibição de um provedor (para a divisória de troca de agente). */
  providerName?(id: string): string;
  /** Projeto da conversa (para liberar um comando negado). */
  project?: Path | null;
  /**
   * Responde a uma pergunta de múltipla escolha do agente. Sem isto (chat de
   * subagente, histórico) os cartões de pergunta ficam só de leitura.
   */
  onAnswer?(text: string, picked: string[][], extra: string[]): Promise<void> | void;
  /** Responde a uma pergunta ACP pelo protocolo (sem criar novo turno). */
  onAcpAnswer?(request: string, groups: string[][], extras: string[]): Promise<void> | void;
  /** Pedidos com ponto de retorno (1 = o primeiro) e a ação de voltar a um deles. */
  checkpoints?: number[];
  onRestore?(n: number): void;
  /** Planejar: as negativas são o próprio modo funcionando; não viram aviso. */
  hideDenied?: boolean;
  /** Envia um turno (para "Liberar e repetir" no comando negado). Sem isto, só "Liberar". */
  onRetry?(text: string): Promise<void>;
  /**
   * Leva um trecho marcado para a caixa, como citação (bolha). Sem isto (chat
   * de subagente, conversa encerrada) a seleção não oferece a barra de ações.
   */
  onQuote?(trecho: string): void;
  /** Põe texto no rascunho; é por aqui que volta o trecho comprimido. */
  onInsert?(text: string): void;
}

/** Entradas que podem vir depois da resposta final sem fazer parte dela. */
const TRAILING = new Set(["alert", "notices", "usage", "result"]);

/** Passos que ficam à vista enquanto o turno roda. */
const LIVE_KEEP = 8;

/**
 * Turno em andamento: índice a partir do qual os itens ficam à vista. -1
 * enquanto couber tudo (não vale recolher 1 ou 2 linhas).
 */
function liveCut(items: ChatEntry[]): number {
  return items.length > LIVE_KEEP + 2 ? items.length - LIVE_KEEP : -1;
}

export function Transcript(props: TranscriptProps) {
  const { entries, subagents, taskActive, now, pricing, onOpenSubagent, group = true, before, after, liveItem, resetKey } = props;
  const nameOf = props.providerName ?? ((id: string) => id);
  const ref = useRef<HTMLDivElement>(null);
  /** Só acompanha o fim se o usuário não rolou para cima para ler. */
  const stick = useRef(true);
  /** Última posição vista; só uma subida real desliga o `stick` (ver `onScroll`). */
  const lastTop = useRef(0);
  const toBottom = (el: HTMLElement) => {
    el.scrollTop = el.scrollHeight;
    lastTop.current = el.scrollTop;
  };

  useEffect(() => {
    stick.current = true;
  }, [resetKey]);

  // A conversa recém-aberta aparece de uma vez; só o que chega depois anima a entrada.
  const [ready, setReady] = useState(false);
  useEffect(() => {
    setReady(false);
    const id = requestAnimationFrame(() => requestAnimationFrame(() => setReady(true)));
    return () => cancelAnimationFrame(id);
  }, [resetKey]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (el && stick.current) toBottom(el);
  }, [entries.length, resetKey, after != null, props.follow]);

  /**
   * Acompanha o fim também quando a altura muda sem entrada nova: o texto que
   * chega no mesmo item, o markdown e o código que terminam de desenhar depois
   * do efeito acima, o turno que se recolhe ao terminar. Sem isto a resposta
   * aparecia com a tela parada no começo dela, e era preciso rolar até o fim.
   * Quem rolou para cima para ler (`stick` falso) continua onde está.
   */
  useEffect(() => {
    const el = ref.current;
    const conteudo = el?.firstElementChild;
    if (!el || !conteudo || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      if (stick.current) toBottom(el);
    });
    ro.observe(conteudo);
    return () => ro.disconnect();
  }, []);

  const [spot, limparSpot] = useQuoteSelection(ref, !!props.onQuote);

  // Perguntas ACP já respondidas vêm como evento `AcpAnswered` no histórico
  // (`events.ts` fecha o cartão do pedido certo). Nada de estado local: um
  // recarregamento não pode reabrir uma pergunta que já foi enviada.

  /**
   * Liga cada cartão de pergunta à resposta que ele recebeu.
   *
   * A resposta é o turno seguinte ao cartão, então "a primeira entrada
   * `answer` depois dele, sem outro cartão no meio" identifica o par sem
   * precisar de id — que o bloco ```argus-ask não tem.
   *
   * Sem isto o cartão sabia que fora respondido mas não o que fora escolhido:
   * quem guardava a escolha era o balão de fala do usuário, que saiu.
   */
  const { answerOf, abertaAgora } = useMemo(() => {
    const map = new Map<ChatEntry, Extract<ChatEntry, { type: "answer" }>>();
    let aberto: ChatEntry | null = null;
    for (const e of entries) {
      if (e.type === "answer") {
        if (aberto) map.set(aberto, e);
        aberto = null;
      } else if (e.type === "tool" ? isAskTool(e.name) : e.type === "text" && e.text.includes("```argus-ask")) {
        aberto = e;
      }
    }
    return { answerOf: map, abertaAgora: aberto };
  }, [entries]);

  /**
   * A pergunta sem resposta continua clicável, mesmo que a conversa tenha
   * seguido.
   *
   * Antes a regra era "está no último turno": bastava escrever qualquer coisa
   * na caixa para a pergunta morrer calada — opções apagadas, "já respondida" no
   * canto e nenhuma marcada. Quem tinha acabado de receber a pergunta já não
   * podia clicar nela, e era preciso responder por escrito.
   *
   * Agora quem fecha o cartão é a resposta (`AskAnswered`), não a passagem do
   * tempo. Só a última pergunta ainda aberta aceita clique: as anteriores que
   * ficaram sem resposta a conversa já deixou para trás.
   */
  const perguntaViva = taskActive ? null : abertaAgora;

  const onScroll = () => {
    const el = ref.current;
    if (el) {
      // O evento da rolagem automática chega um quadro depois, quando a saída
      // nova já aumentou a altura: medir só a distância até o fim dava "rolou
      // para cima" e a tela parava. Desliga só quando a posição subiu de fato.
      const top = el.scrollTop;
      if (el.scrollHeight - top - el.clientHeight < 40) stick.current = true;
      else if (top < lastTop.current - 2) stick.current = false;
      lastTop.current = top;
    }
    // O botão é posicionado em coordenadas de viewport: rolou, saiu do lugar.
    if (spot) limparSpot();
  };

  /** `live` = o turno do item ainda roda; `last` = é o último item do turno. */
  /** Quem decide se uma pergunta aceita clique é `perguntaViva`, não a posição dela. */
  const item = (entry: ChatEntry, key: string, live: boolean, last: boolean): ReactNode => {
    switch (entry.type) {
      case "user":
        return <MessageView key={key} event={{ User: entry.text }} />;
      // Não desenha nada: a resposta aparece no cartão que a pediu (`answerOf`).
      case "answer":
        return null;
      case "text": {
        // Perguntas com opções escritas no bloco ```argus-ask viram o cartão clicável.
        // `argus-feito: N` marca um item da lista do usuário (painel Agentes); não é para ler.
        const semAsk = splitAskBlock(entry.text.replace(/^\s*`?argus-feito:\s*\d+`?\s*$/gm, "").trim());
        const { ask, quebrado } = semAsk;
        // Comando com sudo vira cartão para o usuário rodar no terminal (ver SudoCard).
        const { text, comandos } = splitSudoBlocks(semAsk.text);
        return (
          <TimelineItem key={key} dot={<Dot status="text" />} className="tl-text">
            {text && <MessageView event={{ Text: text }} />}
            {comandos.length > 0 && (
              <SudoCard comandos={comandos} project={props.project ?? null} onDone={live ? undefined : props.onRetry} />
            )}
            {ask && (
              <AskCard
                questions={ask}
                pending={entry === perguntaViva}
                answered={answerOf.get(entry)}
                onAnswer={props.onAnswer}
              />
            )}
            {quebrado && (
              <div className="tl-alert warn" role="status">
                <Icon name="circleAlert" size={13} />
                <span className="tl-alert-text">O agente mandou uma pergunta com opções que não deu para ler. Peça para ele repetir.</span>
              </div>
            )}
          </TimelineItem>
        );
      }
      case "thinking":
        return <ThinkingRow key={key} text={entry.text} live={live && last} />;
      case "tool": {
        // Pergunta de múltipla escolha: cartão com as opções, não linha de ferramenta.
        const ask = isAskTool(entry.name) ? parseAsk(entry.input) : null;
        const acp = acpAskRef(entry.input);
        if (ask && acp) {
          return (
            <AskCard
              key={key}
              questions={ask}
              pending={entry.result == null && (live || entry === perguntaViva)}
              onPick={(groups, extras) => props.onAcpAnswer?.(acp, groups, extras) ?? Promise.resolve()}
            />
          );
        }
        if (ask) {
          // No modo sem terminal a CLI recusa a pergunta na hora e o turno termina;
          // a última pergunta do último turno continua respondível (vira mensagem nova).
          return (
            <AskCard
              key={key}
              questions={ask}
              pending={entry.result == null && (live || entry === perguntaViva)}
              answered={answerOf.get(entry)}
              onAnswer={props.onAnswer}
            />
          );
        }
        // Plano entregue pelo modo plan da CLI: o texto do plano, não o JSON.
        if (entry.name === "ExitPlanMode") {
          const plan = typeof (entry.input as { plan?: unknown } | null)?.plan === "string" ? (entry.input as { plan: string }).plan : "";
          if (plan)
            return (
              <TimelineItem key={key} dot={<Dot status="text" />}>
                <div className="tl-plan">
                  <div className="tl-plan-head">
                    <Icon name="listChecks" size={13} /> Plano proposto
                  </div>
                  <MessageView event={{ Text: plan }} />
                </div>
              </TimelineItem>
            );
        }
        return <ToolRow key={key} name={entry.name} input={entry.input} result={entry.result} live={live} base={props.project ?? null} />;
      }
      case "result":
        // Sucesso não precisa de linha própria: a resposta já está acima.
        return entry.ok ? null : (
          <TimelineItem key={key} dot={<Dot status="error" />}>
            <div className="cv-fail" role="alert">
              <Icon name="alert" size={14} />
              <span>
                <b>Erro: o turno falhou.</b>
                {entry.summary && <span className="cv-fail-text"> {entry.summary}</span>}
              </span>
            </div>
          </TimelineItem>
        );
      case "usage":
        return (
          <TimelineItem key={key} dot={null} className="tl-plain tl-usage">
            <UsageLine usage={entry.usage} pricing={pricing} />
          </TimelineItem>
        );
      case "alert":
        return (
          <TimelineItem key={key} dot={<Dot status={entry.level === "info" ? "text" : "warn"} />} className="tl-plain">
            <div className={`tl-alert ${entry.level}`} role={entry.level === "info" ? undefined : "status"}>
              <Icon name={entry.level === "info" ? "circleDot" : "circleAlert"} size={13} />
              <span className="tl-alert-text" title={entry.text}>
                {entry.text}
              </span>
            </div>
          </TimelineItem>
        );
      case "notices":
        return (
          <TimelineItem key={key} dot={null} className="tl-plain">
            <Notices lines={entry.lines} />
          </TimelineItem>
        );
      case "subagent": {
        const node = subagents.get(entry.id);
        return node ? <SubagentCard key={key} node={node} taskActive={taskActive} now={now} onOpen={onOpenSubagent} /> : null;
      }
      case "denied":
        if (props.hideDenied) return null;
        return <DeniedLine key={key} tool={entry.tool} command={entry.command} reason={entry.reason} project={props.project ?? null} onRetry={props.onRetry} />;
      case "compacted":
        return (
          <div
            key={key}
            className="cv-switch"
            role="separator"
            title={entry.trigger === "manual" ? "O Argus compactou a conversa antes deste turno: o agente segue com um resumo do que veio antes." : "A CLI compactou a conversa sozinha: o agente segue com um resumo do que veio antes."}
          >
            <span>
              Conversa compactada: {Math.round(entry.pre / 1000)} mil → {Math.round(entry.post / 1000)} mil tokens
            </span>
          </div>
        );
      case "switch":
        return (
          <div key={key} className="cv-switch" role="separator" title="A partir daqui, outro agente atende esta conversa. Ele recebeu um resumo do que veio antes.">
            <span>
              Agente trocado: {nameOf(entry.from)} → {nameOf(entry.to)}
            </span>
          </div>
        );
      case "unknown":
        return (
          <div key={key} className="small muted">
            (evento {entry.kind || "desconhecido"})
          </div>
        );
    }
  };

  const turns = splitTurns(entries);

  return (
    <div ref={ref} className="cv-scroll" onScroll={onScroll}>
      <div className="cv-col cv-log" data-ready={ready || undefined}>
        {before}
        {turns.map((turn, t, all) => {
          // Número do pedido na conversa (1 = o primeiro): é a chave do ponto de retorno.
          const ordinal = turn.user == null ? 0 : all.slice(0, t + 1).filter((x) => x.user != null).length;
          const canRestore = ordinal > 0 && !taskActive && !!props.onRestore && !!props.checkpoints?.includes(ordinal);
          const finished = t < turns.length - 1 || !taskActive;
          const live = !finished;
          // Turno terminado: tudo antes da resposta final vira "N passos".
          // Turno em andamento: só os últimos passos ficam à vista; o resto
          // recolhe, para a conversa não virar uma lista sem fim.
          // A pergunta ainda sem resposta nunca entra no recolhido: para ser
          // clicada ela precisa estar à vista, mesmo que a conversa já tenha
          // seguido — e agora ela continua clicável fora do último turno.
          const openAsk = perguntaViva ? turn.items.indexOf(perguntaViva) : -1;
          const cut0 = group ? (finished ? stepsCut(turn.items) : liveCut(turn.items)) : -1;
          const cut = openAsk >= 0 && cut0 > openAsk ? openAsk : cut0;
          const restItems = cut > 0 ? turn.items.slice(cut) : turn.items;
          // "Último" ignora avisos e linhas de uso que chegam depois da resposta (hook do Stop,
          // notificação): uma pergunta no fim do turno continua sendo a última coisa dita.
          const lastContent = restItems.map((e) => !TRAILING.has(e.type)).lastIndexOf(true);
          const steps = cut > 0 ? turn.items.slice(0, cut) : [];
          const rest = cut > 0 ? turn.items.slice(cut) : turn.items;
          // O rascunho entra na mesma linha do tempo em que a resposta final vai cair:
          // mesmo espaçamento, sem salto quando ele vira o texto definitivo.
          const tail = live && t === turns.length - 1 ? liveItem : null;
          return (
            <div key={t} className="cv-turn">
              {turn.user != null &&
                (canRestore ? (
                  <div className="cv-user">
                    <MessageView event={{ User: turn.user }} />
                    <button
                      type="button"
                      className="cv-restore"
                      title="Desfaz na pasta tudo o que mudou a partir deste pedido (arquivos editados voltam, os criados depois somem). A conversa não muda."
                      onClick={() => props.onRestore!(ordinal)}
                    >
                      <Icon name="undo" size={12} /> Voltar a este ponto
                    </button>
                  </div>
                ) : (
                  <MessageView event={{ User: turn.user }} />
                ))}
              {(steps.length > 0 || rest.length > 0 || tail) && (
                <div className="tl">
                  {steps.length > 0 && (
                    <TimelineItem dot={<Dot status="text" />} className="tl-steps">
                      <details className="cv-steps">
                        <summary title={live ? "Mostrar os passos anteriores deste turno" : "Mostrar o que o agente fez antes de responder"}>
                          {live ? `${stepsLabel(steps)} antes` : stepsLabel(steps)}
                          <Icon name="chevronRight" size={12} className="cv-steps-chev" />
                        </summary>
                        <div className="cv-steps-body tl">{steps.map((e, i) => item(e, `i${i}`, false, false))}</div>
                      </details>
                    </TimelineItem>
                  )}
                  {/* Chave = posição do item no turno inteiro (não no recorte): um item novo
                      monta uma vez e os que já estavam não trocam de conteúdo no lugar. */}
                  {rest.map((e, i) =>
                    item(e, `i${Math.max(cut, 0) + i}`, live, i === lastContent),
                  )}
                  {tail}
                </div>
              )}
            </div>
          );
        })}
        {after}
      </div>
      {spot && props.onQuote && (
        <SelectionBar spot={spot}>
          <QuoteAction spot={spot} onQuote={props.onQuote} onClose={limparSpot} />
          {props.onInsert && <CavemanAction spot={spot} onPick={props.onInsert} onClose={limparSpot} />}
        </SelectionBar>
      )}
    </div>
  );
}
