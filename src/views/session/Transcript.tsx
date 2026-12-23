/**
 * Transcrição de um chat (principal ou de subagente): coluna central, fala do
 * usuário em caixa, resposta em Markdown, ferramentas em linhas recolhidas e,
 * no turno terminado, os passos intermediários agrupados em "N passos".
 */
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api, errorMessage, formatIntPt, formatTokensPt, formatUsdPt, type Caracterizacao, type Path, type Pricing, type TokenUsage } from "@/api";
import { Icon } from "@/shell/icons";
import { useLayout, useTheme } from "@/store";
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
  capitalizeSentenceStart,
  splitTurns,
  stepsCut,
  stepsLabel,
  foldRuns,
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

/** Pedido de permissão do Claude (can_use_tool): cartão com permitir/negar. */
function PermissionCard({
  request,
  tool,
  input,
  pending,
  allowed,
  onAnswer,
}: {
  request: string;
  tool: string;
  input: unknown;
  pending: boolean;
  allowed: boolean | null;
  onAnswer?: (request: string, allow: boolean) => Promise<void> | void;
}) {
  const [busy, setBusy] = useState<"allow" | "deny" | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const answer = async (allow: boolean) => {
    if (!onAnswer || busy) return;
    setBusy(allow ? "allow" : "deny");
    setErr(null);
    try {
      await onAnswer(request, allow);
    } catch (e) {
      setErr(errorMessage(e));
      setBusy(null);
    }
  };
  const obj = input && typeof input === "object" ? (input as Record<string, unknown>) : null;
  const command = typeof obj?.command === "string" ? obj.command : typeof obj?.cmd === "string" ? obj.cmd : null;
  const path = typeof obj?.file_path === "string" ? obj.file_path : typeof obj?.path === "string" ? obj.path : null;
  const plan = tool === "ExitPlanMode" && typeof obj?.plan === "string" ? obj.plan : null;
  return (
    <TimelineItem dot={<Dot status={pending ? "warn" : allowed ? "ok" : "error"} />}>
      {plan ? (
        <div className="tl-plan">
          <div className="tl-plan-head">
            <Icon name="listChecks" size={13} /> {pending ? "Aprovar plano?" : allowed ? "Plano aprovado" : "Plano negado"}
          </div>
          <MessageView event={{ Text: plan }} />
          {pending && onAnswer && (
            <div style={{ display: "flex", gap: 8, marginTop: 8 }}>
              <button type="button" className="btn primary" disabled={!!busy} onClick={() => void answer(true)}>
                {busy === "allow" ? "Aprovando…" : "Aprovar plano"}
              </button>
              <button type="button" className="btn" disabled={!!busy} onClick={() => void answer(false)}>
                {busy === "deny" ? "Negando…" : "Negar"}
              </button>
            </div>
          )}
          {err && <div className="muted" style={{ color: "var(--danger)", marginTop: 6 }}>{err}</div>}
        </div>
      ) : (
        <>
          <div className={`tl-alert ${pending ? "info" : allowed ? "ok" : "warn"}`} role="status">
            <Icon name={pending ? "circleAlert" : allowed ? "check" : "circleAlert"} size={13} />
            <span className="tl-alert-text">
              <b>{pending ? "Permitir ação?" : allowed ? "Ação permitida" : "Ação negada"}</b>
              {` · ${tool}`}
              {command && <code className="tl-alert-cmd"> {command}</code>}
              {!command && path && <code className="tl-alert-cmd"> {path}</code>}
            </span>
            {pending && onAnswer && (
              <span style={{ display: "inline-flex", gap: 8, marginLeft: "auto" }}>
                <button type="button" className="btn primary" disabled={!!busy} onClick={() => void answer(true)}>
                  {busy === "allow" ? "Permitindo…" : "Permitir"}
                </button>
                <button type="button" className="btn" disabled={!!busy} onClick={() => void answer(false)}>
                  {busy === "deny" ? "Negando…" : "Negar"}
                </button>
              </span>
            )}
          </div>
          {err && <div className="muted" style={{ color: "var(--danger)", marginTop: 6 }}>{err}</div>}
        </>
      )}
    </TimelineItem>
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

/** Rótulo do resultado de um hook, como a CLI mostra no terminal. */
function hookOutcome(outcome: string, code: number | null): string {
  if (outcome === "started") return "rodando";
  if (outcome === "success") return "ok";
  if (outcome === "cancelled") return "cancelado";
  if (outcome === "error") return code != null && code !== 0 ? `erro (código ${code})` : "erro";
  return code != null ? `${outcome} (código ${code})` : outcome;
}

/**
 * Hook que disparou: nome, evento e resultado numa linha; a saída abre ao
 * clicar. Hook que passou recolhe junto com os comandos; o que falhou fica à vista.
 */
function HookLine({ entry }: { entry: Extract<ChatEntry, { type: "hook" }> }) {
  const [open, setOpen] = useState(false);
  const failed = entry.outcome === "error";
  const level = failed ? "warn" : "info";
  return (
    <TimelineItem dot={<Dot status={failed ? "warn" : "text"} />} className="tl-plain">
      <div className={`tl-alert tl-hook ${level}`} role={failed ? "status" : undefined}>
        <Icon name={failed ? "circleAlert" : entry.outcome === "cancelled" ? "circleSlash" : "loop"} size={13} />
        <span className="tl-alert-text">
          Hook <b>{entry.name}</b>
          {entry.event && !entry.name.startsWith(entry.event) && <span className="tl-hook-ev"> · {entry.event}</span>}
          <span className={`tl-hook-res ${entry.outcome}`}> · {hookOutcome(entry.outcome, entry.code)}</span>
          {(entry.count ?? 1) > 1 && (
            <span className="tl-hook-ev" title={`Passou ${formatIntPt(entry.count!)} vezes seguidas`}>
              {" "}
              · {formatIntPt(entry.count!)}×
            </span>
          )}
          {entry.detail && (
            <button type="button" className="tl-hook-mais" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
              {open ? "esconder saída" : "ver saída"}
            </button>
          )}
        </span>
      </div>
      {open && entry.detail && <pre className="tl-hook-saida">{entry.detail}</pre>}
    </TimelineItem>
  );
}

/**
 * Pasta ainda não confiada no Claude Code: a CLI em `-p` só avisa e ignora as
 * permissões do projeto. O cartão faz o papel do diálogo de confiança dela.
 */
function TrustCard({ folder, text, onRetry }: { folder: string; text: string; onRetry?: (text: string) => Promise<void> }) {
  const [state, setState] = useState<"checking" | "ask" | "saving" | "trusted" | "refused">("checking");
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    api.claudePastaConfiada(folder).then(
      (ok) => alive && setState(ok ? "trusted" : "ask"),
      () => alive && setState("ask"),
    );
    return () => {
      alive = false;
    };
  }, [folder]);
  const trust = async (retry: boolean) => {
    setState("saving");
    try {
      await api.claudeConfiarPasta(folder);
      setState("trusted");
      setError(null);
      if (retry && onRetry) await onRetry("Confiei nesta pasta; as permissões do .claude/settings.json valem agora. Continue de onde parou.");
    } catch (e) {
      setState("ask");
      setError(errorMessage(e));
    }
  };
  if (state === "checking") return null;
  const done = state === "trusted" || state === "refused";
  return (
    <TimelineItem dot={<Dot status={state === "trusted" ? "ok" : "warn"} />}>
      <div className={`cv-denied${done ? " done" : ""}`} role="status">
        <div className="cv-denied-h">
          <span className="cv-denied-ic">
            <Icon name="shield" size={13} />
          </span>
          <span className="cv-denied-t">
            <b>{state === "trusted" ? "Pasta confiada" : state === "refused" ? "Pasta não confiada" : "Confiar nesta pasta?"}</b>
            <span className="cv-denied-tool">{folder}</span>
          </span>
          {(state === "ask" || state === "saving") && (
            <span className="cv-denied-acts">
              <button
                type="button"
                className="ui-btn g sm"
                disabled={state === "saving"}
                title="Grava a confiança desta pasta em ~/.claude.json, como o diálogo da CLI"
                onClick={() => void trust(false)}
              >
                {state === "saving" ? "Gravando…" : "Confiar"}
              </button>
              {onRetry && (
                <button type="button" className="ui-btn sm" disabled={state === "saving"} onClick={() => void trust(true)}>
                  Confiar e continuar
                </button>
              )}
              <button type="button" className="ui-btn g sm" disabled={state === "saving"} onClick={() => setState("refused")}>
                Não confiar
              </button>
            </span>
          )}
        </div>
        <p className="cv-denied-why">
          {state === "trusted"
            ? "As permissões e os hooks do .claude/settings.json desta pasta valem a partir do próximo turno."
            : state === "refused"
              ? "A CLI continua ignorando as permissões do .claude/settings.json desta pasta."
              : "A CLI está ignorando as permissões do .claude/settings.json porque a pasta ainda não foi confiada. Confie só em pasta cujo conteúdo você conhece."}
          {error && <span className="err"> {error}</span>}
        </p>
        {state === "ask" && <p className="cv-denied-why" title={text}>Aviso da CLI: {text.length > 160 ? `${text.slice(0, 160)}…` : text}</p>}
      </div>
    </TimelineItem>
  );
}

/** Título do cartão da caracterização por estado. */
function caracTitulo(r: Caracterizacao): string {
  // Mesmo número do recado ao agente; cartão gravado antes do campo usa a soma.
  const dif = r.diferentes || Math.max(r.faltaram.length, r.sobraram.length) + r.cortadas;
  switch (r.estado) {
    case "ok":
      return `Caracterização sem diferenças (${formatIntPt(r.total)} verificações)`;
    case "diferente":
      return `Caracterização mudou: ${formatIntPt(dif)} ${dif === 1 ? "linha diferente" : "linhas diferentes"} de ${formatIntPt(r.total)}`;
    case "erro":
      return "Caracterização não rodou até o fim";
    default:
      return "Ativar a conferência da caracterização?";
  }
}

/**
 * Conferência que o Argus fez depois do turno: rodou o comando de
 * `.argus/caracterizacao.json` e comparou o esperado com o atual. Antes da
 * primeira vez num projeto, pede para ativar (o comando vem de um arquivo do
 * repositório e não roda sem o usuário aprovar).
 */
function CaracCard({ r, taskId }: { r: Caracterizacao; taskId: number | null }) {
  const [busy, setBusy] = useState(false);
  const [feito, setFeito] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [aberto, setAberto] = useState(r.estado !== "ok");
  const agir = async (fn: (id: number) => Promise<void>, msg: string) => {
    if (taskId == null) return;
    setBusy(true);
    setError(null);
    try {
      await fn(taskId);
      setFeito(msg);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };
  const ok = r.estado === "ok" && !r.esperado_mudou;
  const temDetalhe = r.faltaram.length > 0 || r.sobraram.length > 0 || r.saida.trim() !== "";
  return (
    <TimelineItem dot={<Dot status={ok ? "ok" : r.estado === "aprovar" ? "warn" : "error"} />}>
      <div className={`cv-denied${ok ? " done" : ""}`} role="status">
        <div className="cv-denied-h">
          <span className="cv-denied-ic">
            <Icon name={ok ? "circleCheck" : "circleAlert"} size={13} />
          </span>
          <span className="cv-denied-t">
            <b>{caracTitulo(r)}</b>
            {r.comando && <span className="cv-denied-tool">{r.comando}</span>}
          </span>
          {taskId != null && !feito && (
            <span className="cv-denied-acts">
              {r.estado === "aprovar" && error && (
                // Ativação recusada (o registro mudou depois deste cartão, ou o
                // cartão é antigo): confere de novo para mostrar o comando atual.
                <button type="button" className="ui-btn g sm" disabled={busy} onClick={() => void agir(api.caracterizacaoConferir, "Conferindo…")}>
                  Conferir de novo
                </button>
              )}
              {r.estado === "aprovar" ? (
                <button
                  type="button"
                  className="ui-btn sm"
                  disabled={busy}
                  title="Libera este comando neste projeto; se o comando mudar, o Argus pergunta de novo"
                  onClick={() => void agir((id) => api.caracterizacaoAprovar(id, r.digital), "Ativada; conferindo…")}
                >
                  {busy ? "Ativando…" : "Ativar e conferir"}
                </button>
              ) : (
                <button type="button" className="ui-btn g sm" disabled={busy} onClick={() => void agir(api.caracterizacaoConferir, "Conferindo…")}>
                  Conferir de novo
                </button>
              )}
            </span>
          )}
        </div>
        {r.esperado_mudou && (
          <p className="cv-denied-why">
            O arquivo esperado foi alterado neste turno. Ele só deve mudar quando você aceitar uma diferença.
          </p>
        )}
        {r.estado === "aprovar" && (
          <p className="cv-denied-why">
            O projeto registrou testes de caracterização em .argus/caracterizacao.json. Ativando, o Argus roda este comando na pasta da conversa no fim de cada turno que mexer em arquivo e mostra o que mudou aqui.
          </p>
        )}
        {r.esperado && (
          <p className="cv-denied-why">
            Compara <code>{r.esperado}</code> com {r.atual ? <code>{r.atual}</code> : "a saída do comando"}.
          </p>
        )}
        {r.estado === "diferente" && (
          <p className="cv-denied-why">Comportamento mudou. O resultado vai junto com o seu próximo pedido ao agente.</p>
        )}
        {(feito || error) && (
          <p className="cv-denied-why">
            {feito}
            {error && <span className="err"> {error}</span>}
          </p>
        )}
        {temDetalhe && r.estado !== "aprovar" && (
          <>
            <button type="button" className="tl-hook-mais" aria-expanded={aberto} onClick={() => setAberto((v) => !v)}>
              {aberto ? "esconder detalhes" : "ver detalhes"}
            </button>
            {aberto && (
              <pre className="tl-hook-saida">
                {[
                  ...r.faltaram.map((l) => `- esperado: ${l}`),
                  ...r.sobraram.map((l) => `+ atual:    ${l}`),
                  ...(r.cortadas > 0 ? [`… e mais ${formatIntPt(r.cortadas)}`] : []),
                  ...(r.saida.trim() ? ["", r.saida.trim()] : []),
                ].join("\n")}
              </pre>
            )}
          </>
        )}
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
      // Cartões que esperam você: o nome interno do pedido não vai para a tela.
      if (e.name === "__permission__") return "esperando sua permissão…";
      if (e.name === "AskUserQuestion") return "esperando sua resposta…";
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
          {activity ? ` · último passo: ${capitalizeSentenceStart(activity)}` : ""}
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
      <span className="cv-working-text">{capitalizeSentenceStart(activity ?? "trabalhando…")}</span>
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
  /** Conversa exibida (para os botões do cartão da caracterização). */
  taskId?: number | null;
  /**
   * Responde a uma pergunta de múltipla escolha do agente. Sem isto (chat de
   * subagente, histórico) os cartões de pergunta ficam só de leitura.
   */
  onAnswer?(text: string, picked: string[][], extra: string[]): Promise<void> | void;
  /** Responde a uma pergunta ACP pelo protocolo (sem criar novo turno). */
  onAcpAnswer?(request: string, groups: string[][], extras: string[]): Promise<void> | void;
  /** Responde a um pedido de permissão do Claude (can_use_tool). */
  onPermissionAnswer?(request: string, allow: boolean): Promise<void> | void;
  /** Responde a um AskUserQuestion do Claude (control_request) com answers. */
  onClaudeAskAnswer?(request: string, answers: unknown): Promise<void> | void;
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
const TRAILING = new Set(["alert", "notices", "usage", "result", "hook"]);

/** Passos que ficam à vista enquanto o turno roda. */
const LIVE_KEEP = 8;

/**
 * Turno em andamento: índice a partir do qual os itens ficam à vista. -1
 * enquanto couber tudo (não vale recolher 1 ou 2 linhas).
 */
function liveCut(items: ChatEntry[]): number {
  return items.length > LIVE_KEEP + 2 ? items.length - LIVE_KEEP : -1;
}

/**
 * Rolagem que acompanha o fim enquanto o usuário não sobe para ler. Devolve o
 * `onScroll` que decide quando soltar e quando voltar a acompanhar.
 */
function useSegueFim(ref: React.RefObject<HTMLDivElement | null>, resetKey: string | undefined, deps: unknown[]) {
  /** Só acompanha o fim se o usuário não rolou para cima para ler. */
  const stick = useRef(true);
  /** Última posição vista; só uma subida real desliga o `stick` (ver `onScroll`). */
  const lastTop = useRef(0);
  /** Quando o usuário mexeu na rolagem por último (roda, toque, tecla) e se está arrastando a barra. */
  const userAt = useRef(0);
  const arrastando = useRef(false);
  const toBottom = (el: HTMLElement) => {
    el.scrollTop = el.scrollHeight;
    lastTop.current = el.scrollTop;
  };

  useEffect(() => {
    stick.current = true;
  }, [resetKey]);

  useLayoutEffect(() => {
    const el = ref.current;
    if (el && stick.current) toBottom(el);
    // `deps` vem de quem chama: número de entradas, conversa, `after` e `follow`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, deps);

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
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /**
   * Marca o que é rolagem do usuário. A posição também sobe sem ninguém mexer:
   * quando os passos do turno se recolhem no fim, o navegador ajusta o
   * `scrollTop` para manter o trecho à vista (scroll anchoring), e isso parecia
   * "subiu para ler" — a tela parava e o cartão da caracterização chegava fora
   * dela.
   */
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const marca = () => {
      userAt.current = performance.now();
    };
    const desce = () => {
      arrastando.current = true;
      marca();
    };
    const solta = () => {
      arrastando.current = false;
    };
    el.addEventListener("wheel", marca, { passive: true });
    el.addEventListener("touchmove", marca, { passive: true });
    el.addEventListener("keydown", marca);
    el.addEventListener("pointerdown", desce);
    window.addEventListener("pointerup", solta);
    window.addEventListener("pointercancel", solta);
    return () => {
      el.removeEventListener("wheel", marca);
      el.removeEventListener("touchmove", marca);
      el.removeEventListener("keydown", marca);
      el.removeEventListener("pointerdown", desce);
      window.removeEventListener("pointerup", solta);
      window.removeEventListener("pointercancel", solta);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return () => {
    const el = ref.current;
    if (!el) return;
    // O evento da rolagem automática chega um quadro depois, quando a saída
    // nova já aumentou a altura: medir só a distância até o fim dava "rolou
    // para cima" e a tela parava. Desliga só quando a posição subiu de fato,
    // por ação do usuário; subida sem ação dele volta ao fim.
    const top = el.scrollTop;
    const doUsuario = arrastando.current || performance.now() - userAt.current < 800;
    if (el.scrollHeight - top - el.clientHeight < 40) stick.current = true;
    else if (top < lastTop.current - 2) {
      if (doUsuario) stick.current = false;
      else if (stick.current) {
        toBottom(el);
        return;
      }
    }
    lastTop.current = top;
  };
}

/** A conversa recém-aberta aparece de uma vez; só o que chega depois anima a entrada. */
function usePronto(resetKey: string | undefined): boolean {
  const [ready, setReady] = useState(false);
  useEffect(() => {
    setReady(false);
    const id = requestAnimationFrame(() => requestAnimationFrame(() => setReady(true)));
    return () => cancelAnimationFrame(id);
  }, [resetKey]);
  return ready;
}

type Resposta = Extract<ChatEntry, { type: "answer" }>;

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
function ligarRespostas(entries: ChatEntry[]): { answerOf: Map<ChatEntry, Resposta>; abertaAgora: ChatEntry | null } {
  const map = new Map<ChatEntry, Resposta>();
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
}

/** O que cada item da linha do tempo precisa saber além da própria entrada. */
interface ItemCtx {
  props: TranscriptProps;
  answerOf: Map<ChatEntry, Resposta>;
  /** Quem decide se uma pergunta aceita clique é `perguntaViva`, não a posição dela. */
  perguntaViva: ChatEntry | null;
  nameOf(id: string): string;
}

/** Texto do agente, com os cartões de pergunta e de sudo que vierem nele. */
function ItemTexto({ entry, live, ctx }: { entry: Extract<ChatEntry, { type: "text" }>; live: boolean; ctx: ItemCtx }) {
  const { props } = ctx;
  // Perguntas com opções escritas no bloco ```argus-ask viram o cartão clicável.
  // `argus-feito: N` marca um item da lista do usuário (painel Agentes); não é para ler.
  const semAsk = splitAskBlock(entry.text.replace(/^\s*`?argus-feito:\s*\d+`?\s*$/gm, "").trim());
  const { ask, quebrado, bruto } = semAsk;
  // Comando com sudo vira cartão para o usuário rodar no terminal (ver SudoCard).
  const { text, comandos } = splitSudoBlocks(semAsk.text);
  return (
    <TimelineItem dot={<Dot status="text" />} className="tl-text">
      {text && <MessageView event={{ Text: text }} />}
      {comandos.length > 0 && <SudoCard comandos={comandos} project={props.project ?? null} onDone={live ? undefined : props.onRetry} />}
      {ask && <AskCard questions={ask} pending={entry === ctx.perguntaViva} answered={ctx.answerOf.get(entry)} onAnswer={props.onAnswer} />}
      {quebrado && (
        <div className="tl-ask-quebrado">
          <div className="tl-alert warn" role="status">
            <Icon name="circleAlert" size={13} />
            <span className="tl-alert-text">O agente mandou uma pergunta com opções que não deu para ler. Peça para ele repetir.</span>
          </div>
          {/* O conteúdo continua legível: a pergunta pode ser respondida por texto. */}
          {bruto && (
            <details className="tl-ask-bruto">
              <summary>Ver a pergunta como veio</summary>
              <pre>{bruto}</pre>
            </details>
          )}
        </div>
      )}
    </TimelineItem>
  );
}

/** Ferramenta: pergunta (cartão), plano proposto ou a linha comum de ferramenta. */
function itemFerramenta(entry: Extract<ChatEntry, { type: "tool" }>, key: string, live: boolean, ctx: ItemCtx): ReactNode {
  const { props } = ctx;
  if (entry.name === "__permission__") {
    const inp = entry.input as { request?: string; tool?: string; input?: unknown } | null;
    const request = typeof inp?.request === "string" ? inp.request : "";
    const tool = typeof inp?.tool === "string" ? inp.tool : "ferramenta";
    const pending = entry.result == null;
    const allowed = entry.result == null ? null : !!entry.result.ok;
    return <PermissionCard key={key} request={request} tool={tool} input={inp?.input} pending={pending} allowed={allowed} onAnswer={props.onPermissionAnswer} />;
  }
  // Pergunta de múltipla escolha: cartão com as opções, não linha de ferramenta.
  const ask = isAskTool(entry.name) ? parseAsk(entry.input) : null;
  const acp = acpAskRef(entry.input);
  const claudeAsk = !acp && entry.input && typeof entry.input === "object" && typeof (entry.input as Record<string, unknown>).__claude_ask_request === "string"
    ? ((entry.input as Record<string, unknown>).__claude_ask_request as string)
    : null;
  const pending = entry.result == null && (live || entry === ctx.perguntaViva);
  if (ask && acp) {
    return <AskCard key={key} questions={ask} pending={pending} onPick={(groups, extras) => props.onAcpAnswer?.(acp, groups, extras) ?? Promise.resolve()} />;
  }
  if (ask && claudeAsk) {
    return (
      <AskCard
        key={key}
        questions={ask}
        pending={pending}
        onAnswer={async (_text, picked, extra) => {
          const answers: Record<string, string> = {};
          ask.forEach((q, i) => {
            const sel = (picked[i] ?? []).filter(Boolean);
            const note = extra[i]?.trim();
            const parts = note ? [...sel, note] : sel;
            if (parts.length > 0) answers[q.question] = parts.join(", ");
          });
          await props.onClaudeAskAnswer?.(claudeAsk, answers);
        }}
      />
    );
  }
  if (ask) {
    // No modo sem terminal a CLI recusa a pergunta na hora e o turno termina;
    // a última pergunta do último turno continua respondível (vira mensagem nova).
    return <AskCard key={key} questions={ask} pending={pending} answered={ctx.answerOf.get(entry)} onAnswer={props.onAnswer} />;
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

function TurnoFalhou({ summary }: { summary: string | null | undefined }) {
  return (
    <TimelineItem dot={<Dot status="error" />}>
      <div className="cv-fail" role="alert">
        <Icon name="alert" size={14} />
        <span>
          <b>Erro: o turno falhou.</b>
          {summary && <span className="cv-fail-text"> {summary}</span>}
        </span>
      </div>
    </TimelineItem>
  );
}

function Aviso({ level, text }: { level: string; text: string }) {
  return (
    <TimelineItem dot={<Dot status={level === "info" ? "text" : "warn"} />} className="tl-plain">
      <div className={`tl-alert ${level}`} role={level === "info" ? undefined : "status"}>
        <Icon name={level === "info" ? "circleDot" : "circleAlert"} size={13} />
        <span className="tl-alert-text" title={text}>
          {text}
        </span>
      </div>
    </TimelineItem>
  );
}

/** Divisórias da conversa: compactação e troca de agente. */
function separador(entry: Extract<ChatEntry, { type: "compacted" | "switch" }>, key: string, nameOf: (id: string) => string): ReactNode {
  if (entry.type === "compacted") {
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
  }
  return (
    <div key={key} className="cv-switch" role="separator" title="A partir daqui, outro agente atende esta conversa. Ele recebeu um resumo do que veio antes.">
      <span>
        Agente trocado: {nameOf(entry.from)} → {nameOf(entry.to)}
      </span>
    </div>
  );
}

/** Um item da linha do tempo. `live` = o turno do item ainda roda; `last` = é o último item do turno. */
function desenharItem(entry: ChatEntry, key: string, live: boolean, last: boolean, ctx: ItemCtx): ReactNode {
  const { props } = ctx;
  switch (entry.type) {
    case "user":
      return <MessageView key={key} event={{ User: entry.text }} />;
    // Não desenha nada: a resposta aparece no cartão que a pediu (`answerOf`).
    case "answer":
      return null;
    case "text":
      return <ItemTexto key={key} entry={entry} live={live} ctx={ctx} />;
    case "thinking":
      return <ThinkingRow key={key} text={entry.text} live={live && last} />;
    case "tool":
      return itemFerramenta(entry, key, live, ctx);
    case "result":
      // Sucesso não precisa de linha própria: a resposta já está acima.
      return entry.ok ? null : <TurnoFalhou key={key} summary={entry.summary} />;
    case "usage":
      return (
        <TimelineItem key={key} dot={null} className="tl-plain tl-usage">
          <UsageLine usage={entry.usage} pricing={props.pricing} />
        </TimelineItem>
      );
    case "alert":
      return <Aviso key={key} level={entry.level} text={entry.text} />;
    case "hook":
      return <HookLine key={key} entry={entry} />;
    case "trust":
      return <TrustCard key={key} folder={entry.folder} text={entry.text} onRetry={props.onRetry} />;
    case "carac":
      return <CaracCard key={key} r={entry.r} taskId={props.taskId ?? null} />;
    case "notices":
      return (
        <TimelineItem key={key} dot={null} className="tl-plain">
          <Notices lines={entry.lines} />
        </TimelineItem>
      );
    case "subagent": {
      const node = props.subagents.get(entry.id);
      return node ? <SubagentCard key={key} node={node} taskActive={props.taskActive} now={props.now} onOpen={props.onOpenSubagent} /> : null;
    }
    case "denied":
      if (props.hideDenied) return null;
      return <DeniedLine key={key} tool={entry.tool} command={entry.command} reason={entry.reason} project={props.project ?? null} onRetry={props.onRetry} />;
    case "compacted":
    case "switch":
      return separador(entry, key, ctx.nameOf);
    case "unknown":
      return (
        <div key={key} className="small muted">
          (evento {entry.kind || "desconhecido"})
        </div>
      );
  }
}

/**
 * O pedido do usuário, com "Voltar a este ponto" quando há ponto de retorno.
 * No tema VS Code, como na extensão, clicar no pedido o leva de volta à caixa
 * para editar e mandar de novo (a conversa segue; o "Voltar" desfaz a pasta).
 */
function Pedido({ text, onRestore }: { text: string; onRestore: (() => void) | null }) {
  const editavel = useTheme((s) => s.theme === "vscode");
  const editar = () => {
    // seleção de texto não é clique de editar
    if (window.getSelection()?.toString()) return;
    useLayout.getState().insertInComposer(text);
  };
  const msg = editavel ? (
    <div
      className="cv-user-edit"
      role="button"
      tabIndex={0}
      title="Editar e mandar de novo"
      onClick={editar}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          editar();
        }
      }}
    >
      <MessageView event={{ User: text }} />
    </div>
  ) : (
    <MessageView event={{ User: text }} />
  );
  if (!onRestore) return msg;
  return (
    <div className="cv-user">
      {msg}
      <button
        type="button"
        className="cv-restore"
        title="Desfaz na pasta tudo o que mudou a partir deste pedido (arquivos editados voltam, os criados depois somem). A conversa não muda."
        onClick={onRestore}
      >
        <Icon name="undo" size={12} /> Voltar a este ponto
      </button>
    </div>
  );
}

type Turn = ReturnType<typeof splitTurns>[number];

/** Um turno: o pedido, os passos recolhidos e o que fica à vista. */
function Turno({
  turn,
  ordinal,
  live,
  finished,
  tail,
  ctx,
}: {
  turn: Turn;
  ordinal: number;
  live: boolean;
  finished: boolean;
  tail: ReactNode;
  ctx: ItemCtx;
}) {
  const { props, perguntaViva } = ctx;
  const group = props.group ?? true;
  const canRestore = ordinal > 0 && !props.taskActive && !!props.onRestore && !!props.checkpoints?.includes(ordinal);
  // Turno terminado: tudo antes da resposta final vira "N passos".
  // Turno em andamento: só os últimos passos ficam à vista; o resto
  // recolhe, para a conversa não virar uma lista sem fim.
  // A pergunta ainda sem resposta nunca entra no recolhido: para ser
  // clicada ela precisa estar à vista, mesmo que a conversa já tenha
  // seguido — e agora ela continua clicável fora do último turno.
  const openAsk = perguntaViva ? turn.items.indexOf(perguntaViva) : -1;
  const cut0 = group ? (finished ? stepsCut(turn.items) : liveCut(turn.items)) : -1;
  const cut = openAsk >= 0 && cut0 > openAsk ? openAsk : cut0;
  const steps = cut > 0 ? turn.items.slice(0, cut) : [];
  const rest = cut > 0 ? turn.items.slice(cut) : turn.items;
  // "Último" ignora avisos e linhas de uso que chegam depois da resposta (hook do Stop,
  // notificação): uma pergunta no fim do turno continua sendo a última coisa dita.
  const lastContent = rest.map((e) => !TRAILING.has(e.type)).lastIndexOf(true);
  return (
    <div className="cv-turn">
      {turn.user != null && <Pedido text={turn.user} onRestore={canRestore ? () => props.onRestore!(ordinal) : null} />}
      {(steps.length > 0 || rest.length > 0 || tail) && (
        <div className="tl">
          {/* Só os comandos (e a saída deles) recolhem; texto e avisos entre eles ficam à vista. */}
          {foldRuns(steps).map((seg) =>
            seg.fold ? (
              <TimelineItem key={`g${seg.start}`} dot={<Dot status="text" />} className="tl-steps">
                <details className="cv-steps">
                  <summary title={live ? "Mostrar os passos anteriores deste turno" : "Mostrar os comandos que o agente rodou aqui"}>
                    {live && seg.start === 0 ? `${stepsLabel(seg.items)} antes` : stepsLabel(seg.items)}
                    <Icon name="chevronRight" size={12} className="cv-steps-chev" />
                  </summary>
                  <div className="cv-steps-body tl">{seg.items.map((e, i) => desenharItem(e, `i${seg.start + i}`, false, false, ctx))}</div>
                </details>
              </TimelineItem>
            ) : (
              desenharItem(seg.entry, `i${seg.index}`, false, false, ctx)
            ),
          )}
          {/* Chave = posição do item no turno inteiro (não no recorte): um item novo
              monta uma vez e os que já estavam não trocam de conteúdo no lugar. */}
          {rest.map((e, i) => desenharItem(e, `i${Math.max(cut, 0) + i}`, live, i === lastContent, ctx))}
          {tail}
        </div>
      )}
    </div>
  );
}

export function Transcript(props: TranscriptProps) {
  const { entries, taskActive, before, after, liveItem, resetKey } = props;
  const nameOf = props.providerName ?? ((id: string) => id);
  const ref = useRef<HTMLDivElement>(null);
  const seguir = useSegueFim(ref, resetKey, [entries.length, resetKey, after != null, props.follow]);
  const ready = usePronto(resetKey);
  const [spot, limparSpot] = useQuoteSelection(ref, !!props.onQuote);

  // Perguntas ACP já respondidas vêm como evento `AcpAnswered` no histórico
  // (`events.ts` fecha o cartão do pedido certo). Nada de estado local: um
  // recarregamento não pode reabrir uma pergunta que já foi enviada.
  const { answerOf, abertaAgora } = useMemo(() => ligarRespostas(entries), [entries]);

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
  const ctx: ItemCtx = { props, answerOf, perguntaViva, nameOf };

  const onScroll = () => {
    seguir();
    // O botão é posicionado em coordenadas de viewport: rolou, saiu do lugar.
    if (spot) limparSpot();
  };

  const turns = splitTurns(entries);

  return (
    <div ref={ref} className="cv-scroll" onScroll={onScroll}>
      <div className="cv-col cv-log" data-ready={ready || undefined} data-root={props.project ?? undefined}>
        {before}
        {turns.map((turn, t, all) => {
          const finished = t < turns.length - 1 || !taskActive;
          return (
            <Turno
              key={t}
              turn={turn}
              // Número do pedido na conversa (1 = o primeiro): é a chave do ponto de retorno.
              ordinal={turn.user == null ? 0 : all.slice(0, t + 1).filter((x) => x.user != null).length}
              live={!finished}
              finished={finished}
              // O rascunho entra na mesma linha do tempo em que a resposta final vai cair:
              // mesmo espaçamento, sem salto quando ele vira o texto definitivo.
              tail={!finished && t === turns.length - 1 ? liveItem : null}
              ctx={ctx}
            />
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
