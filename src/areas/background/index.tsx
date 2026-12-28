/**
 * Área "Segundo plano": todo o trabalho que roda fora do turno, de todas as
 * conversas e do próprio Argus, sem depender de conversa em foco.
 *
 * A vista "Segundo plano" da área Agentes continua lá, presa à conversa
 * aberta. Esta é o lugar na barra que o 7.9 pedia: servidor, rotina e build
 * não pertencem a conversa nenhuma, e só eram vistos de dentro de uma.
 *
 * Os rótulos e a regra de "Sem resposta não é falhou" vêm de
 * `areas/agents/SegundoPlano.tsx`, para as duas telas dizerem a mesma coisa.
 */
import { useEffect, useMemo, useState } from "react";
import { ExternalLink, Layers, Square } from "lucide-react";
import { api, type BackgroundOrigin, type BackgroundTask, type TaskId } from "@/api";
import { useApp, useWorkbench } from "@/store";
import { ehExterna, useCliSessions } from "@/store/cliSessions";
import SessoesCLI from "@/areas/agents/SessoesCLI";
import { AreaHeader, AreaStatus, Btn, Card, Chip, Empty, Seg, StatusDot } from "@/ui";
import { taskTitle } from "@/views/session/events";
import { ATIVOS, ESTADO, ORIGEM, TIPO, duracao, emArvore, nomeProjeto } from "@/areas/agents/SegundoPlano";
import "@/areas/agents/agents.css";
import "./background.css";

const RECARGA_MS = 2000;

type Filtro = "ativos" | "todos" | "encerrados";
const FILTROS: { value: Filtro; label: string }[] = [
  { value: "ativos", label: "Em andamento" },
  { value: "encerrados", label: "Encerrados" },
  { value: "todos", label: "Todos" },
];

/** Grupo da lista: uma conversa (árvore) ou um projeto (trabalho do Argus). */
interface Grupo {
  chave: string;
  nome: string;
  conversa: TaskId | null;
  linhas: { t: BackgroundTask; nivel: number }[];
  ativos: number;
}

/** Janela por última atividade; `0` = sem limite. Em segundos. */
const PERIODOS: { value: number; label: string }[] = [
  { value: 0, label: "Qualquer período" },
  { value: 3600, label: "Última hora" },
  { value: 86_400, label: "Últimas 24 h" },
  { value: 7 * 86_400, label: "Últimos 7 dias" },
];

function passa(t: BackgroundTask, filtro: Filtro, origem: BackgroundOrigin | "todas", desde: number): boolean {
  if (origem !== "todas" && t.origin !== origem) return false;
  // O que ainda roda entra sempre: "começou há muito" não é motivo de sumir.
  if (desde > 0 && !ATIVOS.has(t.status) && t.updated_at < desde) return false;
  if (filtro === "ativos") return ATIVOS.has(t.status);
  if (filtro === "encerrados") return !ATIVOS.has(t.status);
  return true;
}

/** Lê a lista de todo o trabalho em segundo plano a cada `RECARGA_MS`. */
function useSegundoPlano() {
  const [tarefas, setTarefas] = useState<BackgroundTask[] | null>(null);
  const [erro, setErro] = useState<string | null>(null);
  const [agora, setAgora] = useState(() => Math.floor(Date.now() / 1000));

  useEffect(() => {
    let vivo = true;
    const ler = () => {
      setAgora(Math.floor(Date.now() / 1000));
      void api.backgroundAll().then(
        (v) => {
          if (!vivo) return;
          setTarefas(v);
          setErro(null);
        },
        (e) => vivo && setErro(String(e)),
      );
    };
    ler();
    const t = setInterval(ler, RECARGA_MS);
    return () => {
      vivo = false;
      clearInterval(t);
    };
  }, []);

  return { tarefas, erro, setErro, agora };
}

function anexar<K>(m: Map<K, BackgroundTask[]>, k: K, t: BackgroundTask) {
  const v = m.get(k) ?? [];
  v.push(t);
  m.set(k, v);
}

/**
 * Agrupa por conversa (em árvore) ou por projeto (trabalho do Argus) e aplica
 * os filtros. `desde` = 0 é sem limite de período.
 */
function agrupar(
  tarefas: BackgroundTask[],
  titulo: (id: TaskId) => string,
  filtro: Filtro,
  origem: BackgroundOrigin | "todas",
  desde: number,
): Grupo[] {
  const porConversa = new Map<number, BackgroundTask[]>();
  const porProjeto = new Map<string, BackgroundTask[]>();
  for (const t of tarefas) {
    if (t.conversa != null) anexar(porConversa, t.conversa, t);
    else anexar(porProjeto, nomeProjeto(t.project), t);
  }
  const out: Grupo[] = [];
  for (const [conv, lista] of porConversa) {
    // A árvore é montada com a conversa inteira e só depois filtrada: um
    // subagente ativo sob um turno encerrado continua com o recuo certo.
    const arvore = emArvore(lista).filter(({ t }) => passa(t, filtro, origem, desde));
    if (!arvore.length) continue;
    out.push({
      chave: `c${conv}`,
      nome: titulo(conv),
      conversa: conv,
      linhas: arvore,
      ativos: lista.filter((t) => ATIVOS.has(t.status)).length,
    });
  }
  for (const [projeto, lista] of porProjeto) {
    const vis = lista
      .filter((t) => passa(t, filtro, origem, desde))
      .sort((a, b) => b.updated_at - a.updated_at)
      .map((t) => ({ t, nivel: 0 }));
    if (!vis.length) continue;
    out.push({
      chave: `p${projeto}`,
      nome: projeto,
      conversa: null,
      linhas: vis,
      ativos: lista.filter((t) => ATIVOS.has(t.status)).length,
    });
  }
  // Quem tem trabalho andando vem primeiro; depois, o mais recente.
  const recente = (g: Grupo) => Math.max(...g.linhas.map((l) => l.t.updated_at));
  return out.sort((a, b) => b.ativos - a.ativos || recente(b) - recente(a));
}

export default function BackgroundArea() {
  const { tarefas, erro, setErro, agora } = useSegundoPlano();
  const [filtro, setFiltro] = useState<Filtro>("ativos");
  const [origem, setOrigem] = useState<BackgroundOrigin | "todas">("todas");
  const [periodo, setPeriodo] = useState(0);
  const conversas = useApp((s) => s.tasks);
  const openSession = useWorkbench((s) => s.openSession);

  const origens = useMemo(() => {
    const s = new Set((tarefas ?? []).map((t) => t.origin));
    return [...s].sort();
  }, [tarefas]);

  const grupos = useMemo<Grupo[]>(() => {
    const titulo = (id: TaskId) => {
      const task = conversas.find((c) => c.id === id);
      return task ? taskTitle(task, 60) : `Conversa #${id}`;
    };
    return agrupar(tarefas ?? [], titulo, filtro, origem, periodo > 0 ? agora - periodo : 0);
  }, [tarefas, conversas, filtro, origem, periodo, agora]);

  // Sessões abertas fora do Argus não são tarefa dele, mas também rodam.
  const sessoesCli = useCliSessions((s) => s.sessions);
  const temExternas = filtro !== "encerrados" && sessoesCli.some((s) => ehExterna(s, conversas));

  const totalAtivos = (tarefas ?? []).filter((t) => ATIVOS.has(t.status)).length;

  const parar = async (t: BackgroundTask) => {
    if (t.kind === "agent_turn" && t.conversa != null) {
      const ok = await api.systemConfirm("Parar o turno", "Parar o turno desta conversa? Os subagentes soltos continuam.", true);
      if (ok) await api.taskCancel(t.conversa).catch((e) => setErro(String(e)));
      return;
    }
    if (t.process_id != null) {
      const ok = await api.systemConfirm("Parar o processo", `Encerrar o processo ${t.process_id} (${t.summary || TIPO[t.kind]})?`, true);
      if (ok) await api.serverKill(t.process_id).catch((e) => setErro(String(e)));
    }
  };

  return (
    <div className="ui-area" data-area="background">
      <div className="ui-area-main">
        <AreaHeader
          title="Segundo plano"
          sub="O que roda fora do turno: subagentes, servidores, rotinas, builds e sincronização"
          actions={
            <div className="bg-filtros">
              <Seg value={filtro} options={FILTROS} onChange={setFiltro} label="Estado" />
              <select className="bg-origem" value={origem} onChange={(e) => setOrigem(e.target.value as BackgroundOrigin | "todas")} aria-label="Origem">
                <option value="todas">Todas as origens</option>
                {origens.map((o) => (
                  <option key={o} value={o}>
                    {ORIGEM[o]}
                  </option>
                ))}
              </select>
              <select className="bg-origem" value={periodo} onChange={(e) => setPeriodo(Number(e.target.value))} aria-label="Período">
                {PERIODOS.map((p) => (
                  <option key={p.value} value={p.value}>
                    {p.label}
                  </option>
                ))}
              </select>
            </div>
          }
        />
        {erro ? <p className="bg-erro">{erro}</p> : null}
        {tarefas == null ? (
          <p className="ui-empty">Carregando…</p>
        ) : grupos.length === 0 && !temExternas ? (
          <Empty icon={<Layers size={28} />} title={filtro === "ativos" ? "Nada rodando em segundo plano" : "Nada neste filtro"}>
            {filtro === "ativos" ? "Subagentes soltos, servidores e rotinas aparecem aqui enquanto rodam." : "Troque o filtro para ver o resto."}
          </Empty>
        ) : grupos.length > 0 ? (
          <div className="bg-lista">
            {grupos.map((g) => (
              <CartaoGrupo key={g.chave} g={g} agora={agora} onAbrir={openSession} onParar={(t) => void parar(t)} />
            ))}
          </div>
        ) : null}
        {temExternas ? <SessoesCLI compacto /> : null}
      </div>
      <AreaStatus>{totalAtivos === 1 ? "1 em andamento" : `${totalAtivos} em andamento`}</AreaStatus>
    </div>
  );
}

/** Uma conversa (ou o trabalho do Argus num projeto) e suas linhas. */
function CartaoGrupo({
  g,
  agora,
  onAbrir,
  onParar,
}: {
  g: Grupo;
  agora: number;
  onAbrir: (id: TaskId) => void;
  onParar: (t: BackgroundTask) => void;
}) {
  return (
    <Card
      title={
        <span className="bg-ct">
          {g.nome}
          <em className="bg-sub">{g.conversa != null ? `conversa #${g.conversa}` : "do Argus"}</em>
        </span>
      }
      actions={
        g.conversa != null ? (
          <Btn variant="ghost" small onClick={() => onAbrir(g.conversa!)} title="Abrir a conversa">
            <ExternalLink size={13} /> Abrir
          </Btn>
        ) : undefined
      }
    >
      {g.linhas.map(({ t, nivel }) => (
        <LinhaTarefa key={t.id} t={t} nivel={nivel} agora={agora} onParar={() => onParar(t)} />
      ))}
    </Card>
  );
}

function LinhaTarefa({ t, nivel, agora, onParar }: { t: BackgroundTask; nivel: number; agora: number; onParar: () => void }) {
  const e = ESTADO[t.status];
  const ativo = ATIVOS.has(t.status);
  const paravel = ativo && (t.kind === "agent_turn" ? t.conversa != null : t.process_id != null);
  return (
    <div className="bg-linha" style={{ paddingLeft: `calc(${nivel} * var(--space-3))` }}>
      <StatusDot tone={e.tone} title={e.txt} />
      <span className="bg-tipo">{TIPO[t.kind]}</span>
      <span className="bg-resumo ellipsis" title={t.motivo ? `${t.summary || t.id}\n${t.motivo}` : t.summary || t.id}>
        {t.summary || t.id}
        {t.motivo ? <span className="bg-motivo"> · {t.motivo}</span> : null}
      </span>
      <span className="bg-selos">
        {t.origin !== "agent" && t.origin !== "argus" ? <Chip>{ORIGEM[t.origin]}</Chip> : null}
        {t.solto ? <Chip title="Solto em segundo plano: o fim pode chegar num turno seguinte">solto</Chip> : null}
      </span>
      <span className="bg-estado">{e.txt}</span>
      <span className="bg-dur">{duracao(t, agora)}</span>
      <span className="bg-acao">
        {paravel ? (
          <button type="button" className="bg-parar" onClick={onParar} title={t.kind === "agent_turn" ? "Parar o turno" : "Encerrar o processo"}>
            <Square size={12} />
          </button>
        ) : null}
      </span>
    </div>
  );
}
