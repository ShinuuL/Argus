/**
 * Ilha flutuante: janela própria, sempre no topo, encaixada numa borda.
 * Compacta por padrão; expande ao passar o mouse, num aviso de fim de turno e
 * enquanto houver pergunta ou permissão pendente.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import * as api from "@/api/commands";
import { onIlhaReposicionar } from "@/api/events";
import { errorMessage, formatTokensPt, formatUsdPt, taskStateLabel } from "@/api/util";
import type { IlhaMonitor, Task } from "@/api/types";
import { ICON, Icon } from "@/views/player/icons";
import { answerText } from "@/views/session/ask";
import { gravarConfig, ILHA_PADRAO, useIlhaConfig } from "./config";
import { useIlhaDados, tituloDa, type Aviso, type Pedido } from "./dados";
import { encaixar, monitorDoPonto, posicionar, vertical, type Estado } from "./geometria";
import { tocarAviso } from "./som";

const PROVEDOR: Record<string, string> = { claude: "Claude", opencode: "OpenCode", codex: "Codex", gemini: "Gemini" };
const provedor = (id: string) => PROVEDOR[id] ?? id;

/** Tempo que um aviso mantém a ilha aberta sozinha. */
const AVISO_MS = 8000;
/** Mouse parado sobre a compacta por este tempo abre a completa. */
const PARADO_MS = 700;
/** Atraso para esconder depois que o mouse sai. */
const SAIDA_MS = 350;

function faltam(resetsAt: number | null): string {
  if (!resetsAt) return "";
  const min = Math.max(0, Math.round((resetsAt * 1000 - Date.now()) / 60_000));
  if (min < 60) return `reinicia em ${min} min`;
  return `reinicia em ${Math.floor(min / 60)} h ${String(min % 60).padStart(2, "0")} min`;
}

function tempo(ms: number | null | undefined): string {
  if (ms == null || ms < 0) return "";
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export default function Ilha() {
  const cfg = useIlhaConfig();
  /** Mouse sobre a ilha. */
  const [hover, setHover] = useState(false);
  /** Clicou ou parou o mouse na compacta: mostra a completa enquanto o mouse estiver em cima. */
  const [abriu, setAbriu] = useState(false);
  const [avisos, setAvisos] = useState<Aviso[]>([]);
  const [avisoAberto, setAvisoAberto] = useState(false);
  const [monitor, setMonitor] = useState<IlhaMonitor | null>(null);
  const [erro, setErro] = useState<string | null>(null);
  const somRef = useRef(cfg.som);
  somRef.current = cfg.som;

  const chegouAviso = useCallback((a: Aviso) => {
    setAvisos((lista) => [a, ...lista.filter((x) => x.task !== a.task)].slice(0, 9));
    setAvisoAberto(true);
    if (somRef.current) {
      void api.ilhaFocus().then(
        (f) => !f.main && !f.ilha && tocarAviso(a.resultado !== "ok"),
        () => undefined,
      );
    }
  }, []);
  const d = useIlhaDados(chegouAviso);

  // O aviso abre a ilha por alguns segundos; o mouse em cima segura aberta.
  useEffect(() => {
    if (!avisoAberto || hover) return;
    const id = window.setTimeout(() => setAvisoAberto(false), AVISO_MS);
    return () => window.clearTimeout(id);
  }, [avisoAberto, hover, avisos]);

  const pedido = d.pedidos[0] ?? null;
  const expandida = (hover && abriu) || avisoAberto || pedido != null;
  const estado: Estado = expandida ? "expandida" : hover || !cfg.ocultar ? "compacta" : "oculta";
  const vert = vertical(cfg.borda);

  // Monitor: o salvo, se ainda existir; senão o da janela principal.
  useEffect(() => {
    let vivo = true;
    void (async () => {
      try {
        const lista = cfg.monitor ? await api.ilhaMonitores() : [];
        const salvo = lista.find((m) => m.name === cfg.monitor);
        const m = salvo ?? (await api.ilhaMonitor());
        if (vivo) setMonitor(m);
      } catch (e) {
        if (vivo) setErro(errorMessage(e));
      }
    })();
    return () => {
      vivo = false;
    };
  }, [cfg.monitor]);

  // Altura do conteúdo expandido: a janela acompanha, até o teto da borda.
  const [alturaConteudo, setAlturaConteudo] = useState(0);
  const observador = useRef<ResizeObserver | null>(null);
  const medir = useCallback((el: HTMLDivElement | null) => {
    observador.current?.disconnect();
    if (!el) return;
    observador.current = new ResizeObserver(() => setAlturaConteudo(el.scrollHeight + 2));
    observador.current.observe(el);
    for (const filho of Array.from(el.children)) observador.current.observe(filho);
  }, []);

  // Aplica posição e tamanho. Os movimentos que nós mesmos causamos não contam como arrasto.
  const aplicandoAte = useRef(0);
  useEffect(() => {
    if (!monitor) return;
    aplicandoAte.current = Date.now() + 600;
    const g = posicionar(monitor, cfg.borda, cfg.frac, estado, alturaConteudo || undefined);
    void api.ilhaAplicarGeometria(g).catch(() => undefined);
  }, [monitor, cfg.borda, cfg.frac, estado, alturaConteudo]);

  // Arrasto: o SO move a janela; quando ela para, encaixa na borda mais próxima.
  const arrastando = useRef(false);
  useEffect(() => {
    let pend: number | undefined;
    const off = getCurrentWindow().onMoved(() => {
      if (!arrastando.current || Date.now() < aplicandoAte.current) return;
      window.clearTimeout(pend);
      pend = window.setTimeout(() => {
        arrastando.current = false;
        // Fim do arrasto: o mouse pode já ter saído sem o `mouseleave` contar.
        setHover(false);
        setAbriu(false);
        void (async () => {
          try {
            const [g, lista] = await Promise.all([api.ilhaGeometria(), api.ilhaMonitores()]);
            const m = monitorDoPonto(lista, g.x + g.largura / 2, g.y + g.altura / 2);
            if (!m) return;
            const { borda, frac } = encaixar(m, g);
            setMonitor(m);
            gravarConfig({ borda, frac, monitor: m.name });
          } catch (e) {
            setErro(errorMessage(e));
          }
        })();
      }, 350);
    });
    return () => {
      window.clearTimeout(pend);
      void off.then((f) => f());
    };
  }, []);

  // Clique e arrasto no mesmo lugar: o arrasto só começa depois de 4 px com o
  // botão segurado; sem isso o SO engole o clique que abre a completa.
  const apertou = useRef<{ x: number; y: number } | null>(null);
  const pressionar = (e: React.MouseEvent) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest("button, a, input")) return;
    apertou.current = { x: e.screenX, y: e.screenY };
  };
  const parado = useRef<number | undefined>(undefined);
  const mover = (e: React.MouseEvent) => {
    if (!hover && !arrastando.current) entrar();
    const p = apertou.current;
    if (p && e.buttons & 1 && Math.hypot(e.screenX - p.x, e.screenY - p.y) > 4) {
      apertou.current = null;
      window.clearTimeout(parado.current);
      arrastando.current = true;
      void getCurrentWindow().startDragging().catch(() => (arrastando.current = false));
      return;
    }
    // Mouse parado na compacta abre a completa.
    if (!abriu) {
      window.clearTimeout(parado.current);
      parado.current = window.setTimeout(() => setAbriu(true), PARADO_MS);
    }
  };
  const clicar = (e: React.MouseEvent) => {
    const fora = (e.target as HTMLElement).closest("button, a, input");
    apertou.current = null;
    if (!fora && !arrastando.current) setAbriu(true);
  };

  // Reposicionar (Configurações) e manter no topo (o SO pode perder o estado).
  useEffect(() => {
    const off = onIlhaReposicionar(() => {
      gravarConfig({ borda: ILHA_PADRAO.borda, frac: ILHA_PADRAO.frac, monitor: null });
      void api.ilhaMonitor().then(setMonitor, () => undefined);
    });
    const id = window.setInterval(() => void api.ilhaManterNoTopo().catch(() => undefined), 60_000);
    return () => {
      window.clearInterval(id);
      void off.then((f) => f());
    };
  }, []);

  // Recolher com um pequeno atraso, para o mouse poder cruzar a borda.
  const saida = useRef<number | undefined>(undefined);
  const entrar = () => {
    window.clearTimeout(saida.current);
    setHover(true);
  };
  const sair = () => {
    window.clearTimeout(saida.current);
    window.clearTimeout(parado.current);
    apertou.current = null;
    saida.current = window.setTimeout(() => {
      // Durante o arrasto o mouse sai e volta; quem decide é o fim do arrasto.
      if (arrastando.current) return;
      setHover(false);
      setAbriu(false);
    }, SAIDA_MS);
  };
  useEffect(() => () => {
    window.clearTimeout(saida.current);
    window.clearTimeout(parado.current);
  }, []);

  const abrir = (task: Task["id"] | null, area: string | null = null) => {
    void api.ilhaNav(task, area).catch((e) => setErro(errorMessage(e)));
  };
  const dispensar = (task: Task["id"]) => {
    setAvisos((l) => l.filter((a) => a.task !== task));
    setAvisoAberto(false);
  };

  const aviso = avisos[0] ?? null;
  const pct = d.limite5h?.utilization != null ? Math.round(d.limite5h.utilization * 100) : null;
  const tocando = d.media?.playing ?? false;
  const local = d.media?.app === "Argus";

  const classe = [
    "ilha",
    `ilha--${cfg.aparencia}`,
    vert ? "ilha--vertical" : "ilha--horizontal",
    `ilha--${cfg.borda}`,
    estado === "expandida" ? "ilha--aberta" : estado === "oculta" ? "ilha--oculta" : "ilha--compacta",
    pedido ? "ilha--pedido" : aviso && avisoAberto ? `ilha--aviso ilha--aviso-${aviso.resultado}` : "",
  ]
    .filter(Boolean)
    .join(" ");

  const capa = (tam: "p" | "g") => (
    <span className={`ilha-capa ilha-capa--${tam}`} aria-hidden="true">
      {d.capa ? <img src={d.capa} alt="" draggable={false} /> : <Icon d={ICON.note} size={tam === "p" ? 14 : 22} />}
    </span>
  );

  const playBtn = (tam = 14) => (
    <button
      className="ilha-btn ilha-btn--play"
      aria-label={tocando ? "Pausar" : "Tocar"}
      title={tocando ? "Pausar" : "Tocar"}
      disabled={!d.media}
      onClick={() => void d.comandoMedia("PlayPause")}
    >
      <Icon d={tocando ? ICON.pause : ICON.play} size={tam} />
    </button>
  );

  return (
    <div
      className={classe}
      onMouseEnter={entrar}
      onMouseLeave={sair}
      onMouseDown={pressionar}
      onMouseMove={mover}
      onClick={clicar}
      data-area="ilha"
    >
      {estado === "oculta" ? (
        <span className="ilha-faixa-oculta" aria-label="Ilha do Argus: passe o mouse para mostrar" />
      ) : !expandida ? (
        <div className="ilha-compacta">
          {capa("p")}
          {!vert && (
            <span className="ilha-faixa" title={d.media ? `${d.media.title} — ${d.media.artist}` : "Nada tocando"}>
              <b>{d.media?.title || "Nada tocando"}</b>
              {d.media?.artist && <small>{d.media.artist}</small>}
            </span>
          )}
          {playBtn()}
          <span className="ilha-sep" aria-hidden="true" />
          <span className="ilha-num" title={pct != null ? `Janela de 5h: ${pct}% usados` : `Hoje: ${formatTokensPt(d.today.tokens)} tokens`}>
            {pct != null ? `${pct}%` : formatTokensPt(d.today.tokens)}
          </span>
          {!vert && <span className="ilha-num ilha-num--fraco">{formatUsdPt(d.today.cost)}</span>}
          <span className="ilha-sep" aria-hidden="true" />
          <span className={d.ativas ? "ilha-conv ilha-conv--ativa" : "ilha-conv"} title={`${d.ativas} conversa(s) trabalhando`}>
            <span className="ilha-ponto" aria-hidden="true" />
            {d.ativas}
          </span>
          {avisos.length > 0 && (
            <span className={`ilha-selo ilha-selo--${aviso?.resultado ?? "ok"}`} title={`${avisos.length} aviso(s)`}>
              {avisos.length}
            </span>
          )}
        </div>
      ) : (
        <div className="ilha-corpo" ref={medir}>
          <header className="ilha-topo">
            <span className="ilha-alca" aria-hidden="true" />
            <span className="ilha-topo-txt">
              {d.ativas > 0 ? `${d.ativas} trabalhando` : "Nenhum agente trabalhando"}
            </span>
            <button className="ilha-link" onClick={() => abrir(null, "chat")}>
              Abrir o Argus
            </button>
          </header>

          {erro && (
            <p className="ilha-erro" role="alert">
              {erro}
              <button className="ilha-link" onClick={() => setErro(null)}>
                Fechar
              </button>
            </p>
          )}

          {pedido && (
            <CartaoPedido
              key={pedido.chave}
              pedido={pedido}
              conversa={tituloDa(d.tasks.find((t) => t.id === pedido.task), pedido.task)}
              onFeito={() => d.tirarPedido(pedido.chave)}
              onAbrir={() => abrir(pedido.task)}
              onErro={setErro}
            />
          )}

          {aviso && (
            <section className={`ilha-mod ilha-aviso ilha-aviso--${aviso.resultado}`} aria-live="polite">
              <span className="ilha-aviso-ico" aria-hidden="true">
                <Icon d={aviso.resultado === "ok" ? "M9 16.2 4.8 12l-1.4 1.4L9 19 21 7l-1.4-1.4z" : ICON.alert} size={16} />
              </span>
              <button className="ilha-aviso-txt" onClick={() => abrir(aviso.task)} title="Abrir a conversa no Argus">
                <b>{aviso.resultado === "ok" ? "Turno concluído" : aviso.resultado === "falhou" ? "Turno falhou" : "Turno parado"}</b>
                <small>{aviso.titulo}</small>
                {aviso.detalhe && <small className="ilha-aviso-det">{aviso.detalhe}</small>}
              </button>
              {avisos.length > 1 && <span className="ilha-selo">+{avisos.length - 1}</span>}
              <button className="ilha-link" onClick={() => dispensar(aviso.task)}>
                Dispensar
              </button>
            </section>
          )}

          <section className="ilha-mod ilha-midia" aria-label="Mídia">
            {capa("g")}
            <div className="ilha-midia-info">
              <b title={d.media?.title}>{d.media?.title || "Nada tocando"}</b>
              <small>{d.media ? d.media.artist || d.media.app : "Abra um player ou toque uma pasta no Argus"}</small>
              {d.media?.duration_ms ? (
                <div className="ilha-prog" aria-label="Progresso da faixa">
                  <span className="ilha-prog-barra">
                    <span style={{ width: `${Math.min(100, ((d.media.position_ms ?? 0) / d.media.duration_ms) * 100)}%` }} />
                  </span>
                  <small className="ilha-tab">
                    {tempo(d.media.position_ms)} / {tempo(d.media.duration_ms)}
                  </small>
                </div>
              ) : null}
            </div>
            <div className="ilha-midia-ctl">
              {!local && (
                <button className="ilha-btn" aria-label="Anterior" title="Anterior" disabled={!d.media} onClick={() => void d.comandoMedia("Previous")}>
                  <Icon d={ICON.prev} size={14} />
                </button>
              )}
              {playBtn(16)}
              {!local && (
                <button className="ilha-btn" aria-label="Próxima" title="Próxima" disabled={!d.media} onClick={() => void d.comandoMedia("Next")}>
                  <Icon d={ICON.next} size={14} />
                </button>
              )}
            </div>
          </section>

          <section className="ilha-mod ilha-uso" aria-label="Uso">
            <div>
              <small>Hoje</small>
              <b className="ilha-tab">{formatTokensPt(d.today.tokens)} tokens</b>
              <small className="ilha-tab">{formatUsdPt(d.today.cost)}</small>
            </div>
            <div className="ilha-uso-5h">
              <small>Janela de 5h</small>
              {pct != null ? (
                <>
                  <span className="ilha-prog-barra" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct}>
                    <span className={pct >= 90 ? "alto" : pct >= 70 ? "medio" : ""} style={{ width: `${Math.min(100, pct)}%` }} />
                  </span>
                  <small className="ilha-tab">
                    {pct}% · {faltam(d.limite5h?.resets_at ?? null)}
                  </small>
                </>
              ) : (
                <small>Sem leitura ainda</small>
              )}
            </div>
          </section>

          <section className="ilha-mod ilha-convs" aria-label="Conversas">
            <ul>
              {d.recentes.length === 0 && <li className="ilha-vazio">Nenhuma conversa aberta</li>}
              {d.recentes.map((t) => {
                const st = taskStateLabel(t.state);
                return (
                  <li key={t.id}>
                    <button onClick={() => abrir(t.id)} title="Abrir no Argus">
                      <span className={`ilha-est ilha-est--${st.tone}`} aria-hidden="true" />
                      <span className="ilha-conv-tit">{tituloDa(t, t.id)}</span>
                      <small>{provedor(t.provider)}</small>
                      <small className={`ilha-tom--${st.tone}`}>{st.label.split(":")[0]}</small>
                    </button>
                  </li>
                );
              })}
            </ul>
            <button className="ilha-link" onClick={() => abrir(null, "chat")}>
              Ver todas no Argus
            </button>
          </section>
        </div>
      )}
    </div>
  );
}

/** Pergunta do agente ou pedido de permissão. "Sempre" nunca aparece aqui. */
function CartaoPedido(props: {
  pedido: Pedido;
  conversa: string;
  onFeito: () => void;
  onAbrir: () => void;
  onErro: (m: string) => void;
}) {
  const { pedido } = props;
  const [picked, setPicked] = useState<string[][]>(() => pedido.questions.map(() => []));
  const [enviando, setEnviando] = useState(false);

  const enviar = async (escolhas: string[][]) => {
    setEnviando(true);
    try {
      if (pedido.acp) {
        await api.taskAcpAnswer(pedido.task, pedido.acp, escolhas, escolhas.map(() => ""));
      } else {
        await api.taskAnswerAsk(pedido.task, answerText(pedido.questions, escolhas, ""), escolhas, pedido.questions.map(() => ""));
      }
      props.onFeito();
    } catch (e) {
      // Pedido vencido (turno acabou ou já respondido no Argus): sai da ilha.
      props.onErro(`Não deu para responder: ${errorMessage(e)}`);
      props.onFeito();
    } finally {
      setEnviando(false);
    }
  };

  if (pedido.permissao) {
    const opcoes = pedido.questions[0]?.options ?? [];
    const permitir = opcoes.find((o) => /permit|allow|aprov|aceit/i.test(o.label) && !/sempre|always/i.test(o.label));
    const negar = opcoes.find((o) => /neg|reject|deny|recus|rejeit/i.test(o.label));
    return (
      <section className="ilha-mod ilha-pedido" aria-live="assertive">
        <small className="ilha-pedido-de">Permissão · {props.conversa}</small>
        <code className="ilha-cmd">{pedido.questions[0]?.question}</code>
        <div className="ilha-acoes">
          {negar && (
            <button className="ilha-acao" disabled={enviando} onClick={() => void enviar([[negar.label]])}>
              Negar
            </button>
          )}
          {permitir && (
            <button className="ilha-acao ilha-acao--pri" disabled={enviando} onClick={() => void enviar([[permitir.label]])}>
              Permitir
            </button>
          )}
          <button className="ilha-link" onClick={props.onAbrir}>
            Ver no Argus
          </button>
        </div>
      </section>
    );
  }

  const cabe = pedido.questions.every((q) => q.options.length <= 4);
  const pronto = picked.every((p) => p.length > 0);
  const alternar = (i: number, label: string, multi: boolean) =>
    setPicked((atual) =>
      atual.map((p, j) => (j !== i ? p : multi ? (p.includes(label) ? p.filter((x) => x !== label) : [...p, label]) : [label])),
    );

  return (
    <section className="ilha-mod ilha-pedido" aria-live="assertive">
      <small className="ilha-pedido-de">Pergunta · {props.conversa}</small>
      {cabe ? (
        pedido.questions.map((q, i) => (
          <div key={i} className="ilha-perg">
            <b>{q.header ?? q.question}</b>
            {q.header && <small>{q.question}</small>}
            <div className="ilha-opcoes" role={q.multi ? "group" : "radiogroup"}>
              {q.options.map((o) => {
                const on = picked[i]?.includes(o.label) ?? false;
                return (
                  <button
                    key={o.label}
                    role={q.multi ? "checkbox" : "radio"}
                    aria-checked={on}
                    className={on ? "ilha-opcao on" : "ilha-opcao"}
                    title={o.description ?? o.label}
                    onClick={() => alternar(i, o.label, q.multi)}
                  >
                    {o.label}
                    {o.recommended && <small> · sugerida</small>}
                  </button>
                );
              })}
            </div>
          </div>
        ))
      ) : (
        <p className="ilha-vazio">A pergunta tem opções demais para a ilha.</p>
      )}
      <div className="ilha-acoes">
        <button className="ilha-link" onClick={props.onAbrir}>
          Responder no Argus
        </button>
        {cabe && (
          <button className="ilha-acao ilha-acao--pri" disabled={!pronto || enviando} onClick={() => void enviar(picked)}>
            Enviar
          </button>
        )}
      </div>
    </section>
  );
}
