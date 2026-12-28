/**
 * Área "Início" (mockup `argus-inicio.html`): o que precisa de você, o que está
 * rodando, o que está pronto para revisar; ao lado, limite do plano, próximas
 * rotinas e projetos recentes.
 *
 * Os estados vazio, carregando e erro têm texto próprio; erro nunca aparece
 * como vazio. Toda cor vem de `tokens.css`.
 */
import { useEffect, useMemo, useState } from "react";
import {
  api,
  baseName,
  formatIntPt,
  isTaskActive,
  taskStateLabel,
  type RateLimitInfo,
  type RateLimitPrevisao,
  type Schedule,
  type Task,
} from "@/api";
import { useApp, useLayout, useWorkbench } from "@/store";
import { ehExterna, estadoSessaoCli, projetoDaSessao, useCliSessions } from "@/store/cliSessions";
import { Btn, Card, Chip } from "@/ui";
import { taskTitle } from "@/views/session/events";
import "./home.css";

const hhmm = (epoch: number) => new Date(epoch * 1000).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
const titulo = (t: Task) => taskTitle(t, 90);
const nomeProjeto = (p: string) => baseName(p);

function abrirTarefa(id: number, diff = false) {
  const wb = useWorkbench.getState();
  if (diff) wb.openDiff(id);
  else wb.openSession(id);
  useLayout.getState().setArea("chat");
}

function Linha({
  selo,
  tone,
  titulo: texto,
  detalhe,
  acao,
}: {
  selo: string;
  tone?: "ok" | "warn" | "bad" | "info";
  titulo: string;
  detalhe: string;
  acao?: React.ReactNode;
}) {
  return (
    <div className="in-linha">
      <Chip tone={tone}>{selo}</Chip>
      <span className="in-dados" title={`${texto}\n${detalhe}`}>
        <b className="ellipsis">{texto}</b>
        <small className="ellipsis">{detalhe}</small>
      </span>
      {acao}
    </div>
  );
}

export default function Home() {
  const app = useApp();
  const sessions = useCliSessions((s) => s.sessions);
  const [limites, setLimites] = useState<RateLimitInfo[] | null>(null);
  const [previsao, setPrevisao] = useState<RateLimitPrevisao | null>(null);
  const [rotinas, setRotinas] = useState<Schedule[] | null>(null);
  const [erroDados, setErroDados] = useState<string | null>(null);

  useEffect(() => {
    let vivo = true;
    const ler = () => {
      void Promise.allSettled([
        api.rateLimits(),
        api.rateLimitPrevisao(),
        api.schedulesList(),
      ]).then(([lt, pv, rt]) => {
        if (!vivo) return;
        setLimites(lt.status === "fulfilled" ? lt.value : []);
        setPrevisao(pv.status === "fulfilled" ? pv.value : null);
        if (rt.status === "fulfilled") {
          setRotinas(rt.value);
          setErroDados(null);
        } else {
          setRotinas(null);
          setErroDados(rt.reason instanceof Error ? rt.reason.message : String(rt.reason));
        }
      });
    };
    ler();
    const t = window.setInterval(ler, 30_000);
    return () => { vivo = false; window.clearInterval(t); };
  }, []);

  const visiveis = useMemo(() => app.tasks.filter((t) => !t.archived), [app.tasks]);
  const esperando = visiveis.filter((t) => app.attention[t.id] != null || (typeof t.state === "object" && "Failed" in t.state));
  const rodando = visiveis.filter((t) => isTaskActive(t.state));
  const revisar = visiveis.filter((t) => t.state === "Completed");
  const externas = sessions.filter((s) => ehExterna(s, visiveis));
  const cincoHoras = limites?.find((l) => l.window === "five_hour") ?? null;
  const pct = cincoHoras?.utilization != null ? Math.round(cincoHoras.utilization * 100) : null;
  const proximas = (rotinas ?? [])
    .filter((r) => r.enabled && r.next_run != null)
    .sort((a, b) => (a.next_run ?? 0) - (b.next_run ?? 0))
    .slice(0, 4);

  const pendencias = esperando.length;
  const cabecalho = pendencias > 0
    ? `${pendencias} ${pendencias === 1 ? "conversa espera você" : "conversas esperam você"}`
    : rodando.length + externas.length > 0
      ? "Nada esperando você agora"
      : "Pronto para começar";
  const sub = `${rodando.length} ${rodando.length === 1 ? "agente rodando" : "agentes rodando"}${
    externas.length ? ` · ${externas.length} ${externas.length === 1 ? "sessão no terminal" : "sessões no terminal"}` : ""
  } · ${app.servers.length} ${app.servers.length === 1 ? "servidor no ar" : "servidores no ar"}`;

  return (
    <div className="ui-area in-area" data-area="home">
      <div className="in-main">
        <div className="in-topo">
          <div className="in-titulos">
            <h1>{cabecalho}</h1>
            <p className="muted">{sub}</p>
          </div>
          <div className="in-acoes">
            <Btn onClick={() => useLayout.getState().setFoco(true)}>Modo Foco</Btn>
            <Btn variant="primary" onClick={() => useWorkbench.getState().openNewChat(app.selected)}>Nova conversa</Btn>
          </div>
        </div>

        {erroDados && (
          <Card title="Alguns dados não puderam ser lidos">
            <div className="in-linha">
              <Chip tone="bad">Erro</Chip>
              <span className="in-dados"><b>{erroDados}</b><small>O resto do Início continua disponível.</small></span>
              <Btn small onClick={() => {
                void Promise.allSettled([api.rateLimits(), api.rateLimitPrevisao(), api.schedulesList()]).then(([lt, pv, rt]) => {
                  if (lt.status === "fulfilled") setLimites(lt.value);
                  if (pv.status === "fulfilled") setPrevisao(pv.value);
                  if (rt.status === "fulfilled") { setRotinas(rt.value); setErroDados(null); }
                });
              }}>Tentar de novo</Btn>
            </div>
          </Card>
        )}

        <div className="in-grade">
          <div className="in-col">
            <Card title={<h2>Esperando você</h2>}>
              {esperando.length === 0
                ? <p className="ui-empty">Nenhuma conversa esperando resposta.</p>
                : esperando.map((t) => {
                  const falhou = typeof t.state === "object" && "Failed" in t.state;
                  return (
                    <Linha
                      key={t.id}
                      selo={falhou ? "Falhou" : app.attention[t.id] ?? "Pergunta"}
                      tone={falhou ? "bad" : "warn"}
                      titulo={titulo(t)}
                      detalhe={`${nomeProjeto(t.project)} · ${taskStateLabel(t.state).label}`}
                      acao={<Btn small variant={falhou ? undefined : "primary"} onClick={() => abrirTarefa(t.id)}>
                        {falhou ? "Abrir" : "Responder"}
                      </Btn>}
                    />
                  );
                })}
            </Card>

            <Card title={<h2>Rodando agora</h2>}>
              {rodando.length === 0 && externas.length === 0
                ? <p className="ui-empty">Nenhum agente rodando.</p>
                : <>
                  {rodando.map((t) => (
                    <Linha
                      key={t.id}
                      selo="Rodando"
                      tone="info"
                      titulo={titulo(t)}
                      detalhe={nomeProjeto(t.project)}
                      acao={<Btn small onClick={() => abrirTarefa(t.id)}>Abrir</Btn>}
                    />
                  ))}
                  {externas.map((s) => {
                    const est = estadoSessaoCli(s);
                    const p = projetoDaSessao(s.cwd, app.projects);
                    return (
                      <Linha
                        key={s.session_id}
                        selo={est.label}
                        tone={est.tone}
                        titulo={s.name || s.session_id.slice(0, 8)}
                        detalhe={`${p ? p.name || nomeProjeto(p.path) : s.cwd || "sem pasta"} · sessão do Claude aberta fora do Argus`}
                        acao={<Btn small onClick={() => useLayout.getState().setArea("agents")}>Ver sessão</Btn>}
                      />
                    );
                  })}
                </>}
            </Card>

            <Card title={<h2>Pronto para revisar</h2>}>
              {revisar.length === 0
                ? <p className="ui-empty">Nenhuma conversa aguardando revisão.</p>
                : revisar.map((t) => (
                  <Linha
                    key={t.id}
                    selo="Concluída"
                    tone="ok"
                    titulo={titulo(t)}
                    detalhe={nomeProjeto(t.project)}
                    acao={<Btn small onClick={() => abrirTarefa(t.id, true)}>Ver alterações</Btn>}
                  />
                ))}
            </Card>
          </div>

          <div className="in-col">
            <Card title={<h2>Limite do plano, janela de 5 horas</h2>}>
              {cincoHoras && pct !== null ? (
                <>
                  <div className="in-num">{pct}% <span className="muted">usado</span></div>
                  <div className="in-bar" role="img" aria-label={`${pct}% usado da janela de 5 horas`}>
                    <i style={{ width: `${pct}%` }} />
                    {previsao && <u style={{ left: `${pct}%`, right: 0 }} />}
                  </div>
                  {previsao ? (
                    <p className="in-prev">No ritmo atual, acaba às {hhmm(previsao.acaba_em)}</p>
                  ) : (
                    <p className="muted">Sem dados para prever</p>
                  )}
                  <p className="muted">{cincoHoras.resets_at ? `Reinicia às ${hhmm(cincoHoras.resets_at)}.` : ""}</p>
                </>
              ) : (
                <p className="ui-empty">O plano ainda não informou a janela de 5 horas.</p>
              )}
            </Card>

            <Card title={<h2>Próximas rotinas</h2>}>
              {proximas.length === 0
                ? <p className="ui-empty">Nenhuma rotina ativa.</p>
                : proximas.map((r) => (
                  <div key={r.id} className="in-linha">
                    <span className="in-dados">
                      <b className="ellipsis">{r.name}</b>
                      <small className="ellipsis">{r.provider}{r.model ? ` · ${r.model}` : ""}</small>
                    </span>
                    <span className="muted">{r.next_run ? hhmm(r.next_run) : ""}</span>
                  </div>
                ))}
            </Card>

            <Card title={<h2>Projetos recentes</h2>}>
              {app.projects.length === 0
                ? <p className="ui-empty">Escolha uma pasta raiz com seus projetos.</p>
                : <div className="in-pj">
                  {app.projects.slice(0, 8).map((p) => {
                    const st = app.statuses[p.path];
                    const alterados = st?.changed_files.length ?? 0;
                    return (
                      <button key={p.path} className={`in-pj-linha ${app.selected === p.path ? "on" : ""}`}
                        onClick={() => useApp.getState().select(p.path)} title={p.path}>
                        <span className="ellipsis">{p.name || nomeProjeto(p.path)}</span>
                        <span className="muted">{st?.branch ?? "sem git"}</span>
                        <span className={alterados > 0 ? "in-warn" : "muted"}>
                          {alterados > 0 ? `${formatIntPt(alterados)} alterados` : "limpo"}
                        </span>
                      </button>
                    );
                  })}
                </div>}
            </Card>
          </div>
        </div>
      </div>
    </div>
  );
}
