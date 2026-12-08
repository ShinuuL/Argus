/**
 * Área "Auditoria": a trilha do 7.4 da especificação — timeline cronológica
 * com filtros, busca, detalhe ao lado, exportação e verificação de integridade.
 *
 * Só lê. Não há botão de editar nem de apagar evento, e não existe comando por
 * trás que fizesse isso: o que a tela não oferece, o backend também não tem.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { CircleCheck, Download, ScrollText, ShieldAlert } from "lucide-react";
import {
  api,
  baseName,
  errorMessage,
  type AuditFacets,
  type AuditFilter,
  type AuditIntegrity,
  type AuditRecord,
} from "@/api";
import { useWorkbench } from "@/store";
import { AreaHeader, AreaStatus, Btn, Chip, Empty, Seg, StatusDot, type Tone } from "@/ui";
import Registro from "./Registro";
import { useAuditAlerts } from "./alertas";
import { ACTION_LABELS, actorLabel, decisionLabel, originLabel, resultLabel } from "./rotulos";
import "./audit.css";

type Period = "1" | "7" | "30" | "0";

const PERIODS: { value: Period; label: string }[] = [
  { value: "1", label: "24 h" },
  { value: "7", label: "7 dias" },
  { value: "30", label: "30 dias" },
  { value: "0", label: "Tudo" },
];

/** Uma página. 100 cabe numa tela alta e ainda sobra cursor para rolar. */
const PAGE = 100;

/** Começo do período em segundos, ou null para "tudo". */
function periodStart(p: Period): number | null {
  if (p === "0") return null;
  return Math.floor(Date.now() / 1000) - Number(p) * 86400;
}

function hora(sec: number): string {
  return new Date(sec * 1000).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

function diaCompleto(sec: number): string {
  const d = new Date(sec * 1000);
  const hoje = new Date();
  const ontem = new Date(hoje.getTime() - 86400_000);
  if (d.toDateString() === hoje.toDateString()) return "Hoje";
  if (d.toDateString() === ontem.toDateString()) return "Ontem";
  return d.toLocaleDateString("pt-BR", { weekday: "long", day: "2-digit", month: "long" });
}

function diaChave(sec: number): string {
  return new Date(sec * 1000).toDateString();
}

/**
 * Cor da linha. Negado e falha são o que a tela existe para achar, então são
 * os únicos que ganham cor; o resto fica neutro para não virar árvore de natal.
 */
function tom(r: AuditRecord): Tone | undefined {
  if (r.decision === "denied") return "bad";
  if (r.result === "failure") return "bad";
  if (r.result === "partial") return "warn";
  return undefined;
}

/** Ação privilegiada: mexe em política, acesso remoto ou processo do sistema. */
function privilegiada(action: string): boolean {
  return (
    action.startsWith("permissao.") ||
    action.startsWith("remoto.") ||
    action === "processo.encerrou" ||
    action === "servidor.reiniciou"
  );
}

function acaoLabel(a: string): string {
  return ACTION_LABELS[a] ?? a;
}

/** Alvo da ação em uma linha, para a coluna do meio. */
function alvo(r: AuditRecord): string {
  const d = r.details ?? {};
  const cmd = typeof d.comando === "string" ? d.comando : null;
  if (cmd) return cmd;
  if (r.resource_id) return r.resource_id;
  return r.project_id ? baseName(r.project_id) : "";
}

export default function AuditArea() {
  const [period, setPeriod] = useState<Period>("7");
  const [q, setQ] = useState("");
  const [busca, setBusca] = useState("");
  const [origin, setOrigin] = useState("");
  const [actorType, setActorType] = useState("");
  const [action, setAction] = useState("");
  const [decision, setDecision] = useState("");
  const [result, setResult] = useState("");
  const [project, setProject] = useState("");

  const [rows, setRows] = useState<AuditRecord[]>([]);
  const [total, setTotal] = useState(0);
  const [next, setNext] = useState<number | null>(null);
  const [carregando, setCarregando] = useState(true);
  const [erro, setErro] = useState<string | null>(null);
  const [sel, setSel] = useState<AuditRecord | null>(null);
  const [facets, setFacets] = useState<AuditFacets | null>(null);
  const [integridade, setIntegridade] = useState<AuditIntegrity | null>(null);
  const [conferindo, setConferindo] = useState(false);
  const [aviso, setAviso] = useState<string | null>(null);
  const alertas = useAuditAlerts((s) => s.lista);
  const dispensarAlertas = useAuditAlerts((s) => s.dispensar);

  // A busca livre vai para o banco com atraso: cada tecla seria uma varredura
  // com LIKE nos dois lados em cima da trilha inteira.
  useEffect(() => {
    const t = setTimeout(() => setBusca(q.trim()), 300);
    return () => clearTimeout(t);
  }, [q]);

  const filtro: AuditFilter = useMemo(
    () => ({
      from: periodStart(period),
      q: busca || null,
      origin: origin || null,
      actor_type: actorType || null,
      action: action || null,
      decision: decision || null,
      result: result || null,
      project_id: project || null,
      limit: PAGE,
    }),
    [period, busca, origin, actorType, action, decision, result, project],
  );

  // Identidade do filtro: `filtro` é objeto novo a cada render do memo, e o
  // efeito abaixo precisa de uma chave estável para não recarregar sozinho.
  const chave = JSON.stringify(filtro);
  const vivo = useRef(0);

  useEffect(() => {
    const geracao = ++vivo.current;
    setCarregando(true);
    api.auditList(filtro).then(
      (p) => {
        if (vivo.current !== geracao) return;
        setRows(p.rows);
        setTotal(p.total);
        setNext(p.next);
        setErro(null);
        setCarregando(false);
        // A seleção some quando o filtro deixa de incluí-la: o painel ao lado
        // mostrando um evento fora da lista é pior que painel vazio.
        setSel((s) => (s && p.rows.some((r) => r.seq === s.seq) ? s : null));
      },
      (e) => {
        if (vivo.current !== geracao) return;
        setErro(errorMessage(e));
        setCarregando(false);
      },
    );
    // `chave` cobre todos os campos de `filtro`; é ela que decide quando recarregar.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chave]);

  // As facetas são de toda a trilha, não do filtro: refazê-las a cada tecla
  // esvaziaria o seletor justamente quando o filtro não casa com nada.
  useEffect(() => {
    api.auditFacets().then(setFacets, () => undefined);
  }, []);

  const mais = useCallback(() => {
    if (next == null) return;
    const geracao = vivo.current;
    api.auditList({ ...filtro, before: next }).then(
      (p) => {
        if (vivo.current !== geracao) return;
        setRows((r) => [...r, ...p.rows]);
        setNext(p.next);
      },
      (e) => setErro(errorMessage(e)),
    );
  }, [filtro, next]);

  const conferir = useCallback(() => {
    setConferindo(true);
    api.auditVerify().then(
      (i) => {
        setIntegridade(i);
        setConferindo(false);
      },
      (e) => {
        setErro(errorMessage(e));
        setConferindo(false);
      },
    );
  }, []);

  const exportar = useCallback(
    (formato: "jsonl" | "csv") => {
      setAviso(null);
      api.auditExport(filtro, formato).then(
        (r) => {
          if (!r.path) return;
          setAviso(
            `${r.count} evento${r.count === 1 ? "" : "s"} em ${r.path}.` +
              (r.truncated ? " Bateu no teto de 50.000: saíram só os mais novos." : "") +
              " O arquivo sai sem proteção: contém caminhos de projeto, comandos e nomes de sessão.",
          );
        },
        (e) => setErro(errorMessage(e)),
      );
    },
    [filtro],
  );

  const limpar = useCallback(() => {
    setQ("");
    setOrigin("");
    setActorType("");
    setAction("");
    setDecision("");
    setResult("");
    setProject("");
    setPeriod("7");
  }, []);

  const filtrando = !!(busca || origin || actorType || action || decision || result || project) || period !== "7";

  // Separadores de dia: a timeline do 7.4 se lê por dia, não por linha solta.
  const comDias = useMemo(() => {
    const out: { dia: string | null; r: AuditRecord }[] = [];
    let ultimo = "";
    for (const r of rows) {
      const k = diaChave(r.occurred_at);
      out.push({ dia: k === ultimo ? null : diaCompleto(r.occurred_at), r });
      ultimo = k;
    }
    return out;
  }, [rows]);

  return (
    <div className="ui-area">
      <div className="ui-area-main">
        <AreaHeader
          title="Auditoria"
          sub={total > 0 ? `${total.toLocaleString("pt-BR")} eventos no filtro` : undefined}
          actions={
            <div className="ad-acoes">
              <Registro />
              <Btn variant="ghost" small onClick={conferir} disabled={conferindo}>
                {conferindo ? "Conferindo…" : "Conferir integridade"}
              </Btn>
              <Btn variant="ghost" small onClick={() => exportar("jsonl")} title="Exporta o que casa com os filtros atuais">
                <Download size={13} aria-hidden="true" /> JSONL
              </Btn>
              <Btn variant="ghost" small onClick={() => exportar("csv")} title="Exporta o que casa com os filtros atuais">
                <Download size={13} aria-hidden="true" /> CSV
              </Btn>
            </div>
          }
        >
          <Seg<Period> label="Período" value={period} onChange={setPeriod} options={PERIODS} />
        </AreaHeader>

        <div className="ad-filtros" role="search">
          <input
            className="ad-busca"
            type="search"
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder="Buscar por id de evento, correlação, sessão, comando…"
            aria-label="Buscar na trilha"
          />
          <Sel label="Origem" value={origin} onChange={setOrigin} options={facets?.origins ?? []} rotulo={originLabel} />
          <Sel label="Ator" value={actorType} onChange={setActorType} options={facets?.actor_types ?? []} rotulo={actorLabel} />
          <Sel label="Ação" value={action} onChange={setAction} options={facets?.actions ?? []} rotulo={acaoLabel} />
          <Sel
            label="Decisão"
            value={decision}
            onChange={setDecision}
            options={["allowed", "denied", "not_applicable"]}
            rotulo={decisionLabel}
          />
          <Sel label="Resultado" value={result} onChange={setResult} options={["success", "failure", "partial"]} rotulo={resultLabel} />
          <Sel label="Projeto" value={project} onChange={setProject} options={facets?.projects ?? []} rotulo={baseName} />
          {filtrando && (
            <Btn variant="ghost" small onClick={limpar}>
              Limpar
            </Btn>
          )}
        </div>

        {alertas.length > 0 && (
          <div className="ad-alertas" role="alert">
            <ul>
              {alertas.map((a) => (
                <li key={a.tipo}>
                  <ShieldAlert size={14} aria-hidden="true" /> {a.mensagem}
                </li>
              ))}
            </ul>
            <Btn variant="ghost" small onClick={() => void dispensarAlertas().catch((e) => setErro(errorMessage(e)))}>
              Dispensar
            </Btn>
          </div>
        )}
        {erro && <p className="ad-err">{erro}</p>}
        {aviso && (
          <p className="ad-aviso" role="status">
            {aviso}
          </p>
        )}
        {integridade && (
          <p className={integridade.broken_at == null ? "ad-integra ok" : "ad-integra bad"} role="status">
            {integridade.broken_at == null ? (
              <>
                <CircleCheck size={14} aria-hidden="true" /> Cadeia íntegra: {integridade.checked.toLocaleString("pt-BR")} eventos
                conferidos. Isso pega alteração feita por fora do Argus; não é imutabilidade criptográfica.
              </>
            ) : (
              <>
                <ShieldAlert size={14} aria-hidden="true" /> {integridade.problem} ({integridade.checked.toLocaleString("pt-BR")}{" "}
                eventos conferidos antes da quebra.)
              </>
            )}
          </p>
        )}

        <div className="ad-lista">
          {rows.length === 0 && !carregando ? (
            <Empty
              icon={<ScrollText size={22} aria-hidden="true" />}
              title={filtrando ? "Nenhum evento com esses filtros" : "A trilha está vazia"}
              action={filtrando ? <Btn small onClick={limpar}>Limpar filtros</Btn> : undefined}
            >
              {filtrando
                ? "Afrouxe o período ou tire um dos filtros."
                : "A auditoria registra o que foi feito, por quem e sob qual autorização: conversas, comandos, permissões negadas, servidores e acesso remoto. Os eventos aparecem aqui conforme acontecem."}
            </Empty>
          ) : (
            <>
              {comDias.map(({ dia, r }) => (
                <div key={r.seq}>
                  {dia && <div className="ad-dia">{dia}</div>}
                  <Linha r={r} on={sel?.seq === r.seq} onClick={() => setSel((s) => (s?.seq === r.seq ? null : r))} />
                </div>
              ))}
              {next != null && (
                <div className="ad-mais">
                  <Btn variant="ghost" small onClick={mais}>
                    Carregar mais {Math.min(PAGE, total - rows.length).toLocaleString("pt-BR")}
                  </Btn>
                </div>
              )}
            </>
          )}
          {carregando && rows.length === 0 && <div className="ui-empty">Carregando…</div>}
        </div>

        <AreaStatus>
          <span>
            {rows.length.toLocaleString("pt-BR")} de {total.toLocaleString("pt-BR")} · só leitura
          </span>
        </AreaStatus>
      </div>
      {sel && <Detalhe r={sel} onClose={() => setSel(null)} />}
    </div>
  );
}

/** Seletor de uma faceta. Opção vazia = sem filtro. */
function Sel({
  label,
  value,
  onChange,
  options,
  rotulo,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  options: string[];
  rotulo: (v: string) => string;
}) {
  return (
    <select className="ad-sel" value={value} onChange={(e) => onChange(e.target.value)} aria-label={label} title={label}>
      <option value="">{label}: todos</option>
      {options.map((o) => (
        <option key={o} value={o}>
          {rotulo(o)}
        </option>
      ))}
    </select>
  );
}

function Linha({ r, on, onClick }: { r: AuditRecord; on: boolean; onClick: () => void }) {
  const t = tom(r);
  const a = alvo(r);
  return (
    <button type="button" className={`ad-linha${on ? " on" : ""}${t === "bad" ? " bad" : ""}`} onClick={onClick} aria-current={on}>
      <time className="ad-h" dateTime={new Date(r.occurred_at * 1000).toISOString()}>
        {hora(r.occurred_at)}
      </time>
      <StatusDot tone={t ?? "info"} title={resultLabel(r.result)} />
      <span className="ad-acao">
        {/* O rótulo precisa ser elemento, não texto solto: é nele que mora o
            corte com reticências, e sem ele "Comandos liberados alterados"
            quebrava em duas linhas e desalinhava a altura da fileira. */}
        <span className="ad-acao-txt">{acaoLabel(r.action)}</span>
        {privilegiada(r.action) && <span className="ad-priv" title="Ação privilegiada">privilegiada</span>}
      </span>
      <span className="ad-alvo" title={a}>
        {a}
      </span>
      <span className="ad-meta">
        {r.decision === "denied" && <Chip tone="bad">negado</Chip>}
        {r.result === "failure" && r.decision !== "denied" && <Chip tone="bad">falhou</Chip>}
        {r.task_id != null && <span className="ad-tid">#{r.task_id}</span>}
        <span className="ad-org">{originLabel(r.origin)}</span>
      </span>
    </button>
  );
}

/** Painel lateral de detalhes do evento (7.4). */
function Detalhe({ r, onClose }: { r: AuditRecord; onClose: () => void }) {
  const abrirSessao = useWorkbench((s) => s.openSession);
  const d = r.details && Object.keys(r.details).length > 0 ? r.details : null;
  return (
    <aside className="ad-det" aria-label="Detalhes do evento">
      <header>
        <h2>{acaoLabel(r.action)}</h2>
        <Btn variant="ghost" small onClick={onClose} aria-label="Fechar detalhes">
          ✕
        </Btn>
      </header>
      <div className="ad-det-corpo">
        <dl>
          <Campo k="Quando">{new Date(r.occurred_at * 1000).toLocaleString("pt-BR")}</Campo>
          <Campo k="Quem">
            {actorLabel(r.actor_type)}
            {r.actor_id ? ` · ${r.actor_id}` : ""}
          </Campo>
          <Campo k="Origem">{originLabel(r.origin)}</Campo>
          <Campo k="Autorização">{decisionLabel(r.decision)}</Campo>
          <Campo k="Resultado">{resultLabel(r.result)}</Campo>
          {r.resource_type && (
            <Campo k="Objeto">
              {r.resource_type}
              {r.resource_id ? ` · ${r.resource_id}` : ""}
            </Campo>
          )}
          {r.project_id && (
            <Campo k="Projeto">
              <span title={r.project_id}>{baseName(r.project_id)}</span>
            </Campo>
          )}
          {r.session_id && <Campo k="Sessão">{r.session_id}</Campo>}
          {r.correlation_id && <Campo k="Correlação">{r.correlation_id}</Campo>}
          <Campo k="Id do evento">{r.event_id}</Campo>
        </dl>

        {r.task_id != null && (
          <div className="ad-det-acoes">
            <Btn small onClick={() => abrirSessao(r.task_id as number)}>
              Abrir conversa #{r.task_id}
            </Btn>
          </div>
        )}

        {d && (
          <>
            <h3>Metadados</h3>
            {/*
              * JSON cru de propósito: é o que foi gravado, depois da redação,
              * e inventar rótulo por chave esconderia campo novo de emissor
              * novo. Chave com cara de credencial já chegou aqui como
              * `[removido]`.
              */}
            <pre className="ad-json">{JSON.stringify(d, null, 2)}</pre>
          </>
        )}

        <h3>Cadeia</h3>
        <dl>
          <Campo k="Posição">{r.seq.toLocaleString("pt-BR")}</Campo>
          <Campo k="Hash">
            <code className="ad-hash">{r.hash}</code>
          </Campo>
          <Campo k="Anterior">
            <code className="ad-hash">{r.prev_hash}</code>
          </Campo>
        </dl>
        <p className="ad-det-nota">
          Cada evento guarda o hash do anterior. "Conferir integridade" refaz a cadeia e acusa linha alterada ou arrancada por fora
          do Argus.
        </p>
      </div>
    </aside>
  );
}

function Campo({ k, children }: { k: string; children: React.ReactNode }) {
  return (
    <>
      <dt>{k}</dt>
      <dd>{children}</dd>
    </>
  );
}
