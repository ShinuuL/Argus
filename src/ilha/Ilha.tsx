/**
 * Ilha flutuante: janela própria, sempre no topo, encaixada numa borda.
 * Compacta por padrão; expande ao passar o mouse, num aviso de fim de turno e
 * enquanto houver pergunta ou permissão pendente.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import * as api from "@/api/commands";
import { onIlhaPonteiro, onIlhaReposicionar } from "@/api/events";
import { errorMessage, formatIntPt, formatTokensPt, formatUsdPt, taskStateLabel } from "@/api/util";
import type { IlhaMonitor, SystemUsage, Task } from "@/api/types";
import { ICON, Icon } from "@/views/player/icons";
import { answerText } from "@/views/session/ask";
import { gravarConfig, ILHA_PADRAO, useIlhaConfig, type Borda } from "./config";
import { useIlhaDados, tituloDa, type Aviso, type Pedido } from "./dados";
import { dentroDaMoldura, encaixar, moldura, monitorDoPonto, posicionar, vertical, type Estado, type Geometria } from "./geometria";
import { tocarAviso } from "./som";

const PROVEDOR: Record<string, string> = { claude: "Claude", opencode: "OpenCode", codex: "Codex", gemini: "Gemini" };
const provedor = (id: string) => PROVEDOR[id] ?? id;

/** Tempo que um aviso mantém a ilha aberta sozinha. */
const AVISO_MS = 8000;
/** Tempo que um pedido (pergunta, permissão) mantém a ilha aberta sem o mouse. */
const PEDIDO_MS = 20000;
/** Mouse parado sobre a compacta por este tempo abre a completa. */
const PARADO_MS = 450;
/** Atraso para esconder depois que o mouse sai. */
const SAIDA_MS = 350;
/** Duração da troca de forma (ilha.css, `--ilha-dur` da aberta) com folga. */
const FORMA_MS = 420;

function faltam(resetsAt: number | null): string {
  if (!resetsAt) return "";
  const min = Math.max(0, Math.round((resetsAt * 1000 - Date.now()) / 60_000));
  if (min < 60) return `reinicia em ${min} min`;
  return `reinicia em ${Math.floor(min / 60)} h ${String(min % 60).padStart(2, "0")} min`;
}

/**
 * Força o WebKit a pintar a janela inteira de novo: muda a opacidade da raiz
 * por dois quadros (invalida a camada toda) e repete depois que o
 * gerenciador de janelas assenta o tamanho (a posição é reaplicada em 120 ms).
 */
function repintar(): void {
  const raiz = document.documentElement;
  raiz.classList.add("ilha-repinta");
  requestAnimationFrame(() => requestAnimationFrame(() => raiz.classList.remove("ilha-repinta")));
}

function repintarDepois(): void {
  repintar();
  window.setTimeout(repintar, 180);
}

function tempo(ms: number | null | undefined): string {
  if (ms == null || ms < 0) return "";
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

type Dados = ReturnType<typeof useIlhaDados>;

/**
 * Pedidos (pergunta, permissão) e quais o usuário já recolheu. Recolher vale
 * por pedido: um pedido novo, mesmo atrás de um recolhido, abre a ilha de novo.
 */
function usePedidos(pedidos: Pedido[]) {
  const [recolhidos, setRecolhidos] = useState<ReadonlySet<string>>(() => new Set());
  const novo = pedidos.find((p) => !recolhidos.has(p.chave)) ?? null;
  // Pedido respondido sai da lista; a marca dele também, para o conjunto não crescer.
  useEffect(() => {
    setRecolhidos((s) => {
      const vivos = new Set(pedidos.map((p) => p.chave));
      return [...s].every((c) => vivos.has(c)) ? s : new Set([...s].filter((c) => vivos.has(c)));
    });
  }, [pedidos]);
  const recolherUm = useCallback((chave: string) => {
    setRecolhidos((s) => (s.has(chave) ? s : new Set(s).add(chave)));
  }, []);
  const recolherTodos = useCallback((chaves: string[]) => {
    if (chaves.length) setRecolhidos((s) => new Set([...s, ...chaves]));
  }, []);
  return { pedido: novo ?? pedidos[0] ?? null, pedidoAberto: novo != null, recolherUm, recolherTodos };
}

/** Monitor: o salvo, se ainda existir; senão o da janela principal. */
function useMonitor(salvo: string | null, setErro: (e: string) => void) {
  const [monitor, setMonitor] = useState<IlhaMonitor | null>(null);
  useEffect(() => {
    let vivo = true;
    void (async () => {
      try {
        const lista = salvo ? await api.ilhaMonitores() : [];
        const achado = lista.find((m) => m.name === salvo);
        const m = achado ?? (await api.ilhaMonitor());
        if (vivo) setMonitor(m);
      } catch (e) {
        if (vivo) setErro(errorMessage(e));
      }
    })();
    return () => {
      vivo = false;
    };
    // `setErro` é setter de estado: estável.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [salvo]);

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
  return [monitor, setMonitor] as const;
}

/** Altura do conteúdo expandido: a janela acompanha, até o teto da borda. */
function useAlturaConteudo() {
  const [altura, setAltura] = useState(0);
  const observador = useRef<ResizeObserver | null>(null);
  const medir = useCallback((el: HTMLDivElement | null) => {
    observador.current?.disconnect();
    if (!el) return;
    observador.current = new ResizeObserver(() => setAltura(el.scrollHeight + 2));
    observador.current.observe(el);
    for (const filho of Array.from(el.children)) observador.current.observe(filho);
  }, []);
  return [altura, medir] as const;
}

/**
 * Mouse e arrasto sobre a ilha. Arrasto feito pela própria ilha, não pelo
 * `startDragging` do SO: no KWin, levar a janela até a borda pelo arrasto do
 * sistema liga o encaixe lateral (retângulo cinza de meia tela) e o fim do
 * arrasto só era adivinhado por tempo. Aqui o botão segurado mantém o ponteiro
 * capturado e o soltar decide. Clique e arrasto no mesmo lugar: o arrasto só
 * começa depois de 4 px.
 */
function usePonteiro(o: {
  hover: boolean;
  setHover: (v: boolean) => void;
  abriu: boolean;
  setAbriu: (v: boolean) => void;
  onEncaixe: (m: IlhaMonitor) => void;
  onErro: (e: string) => void;
}) {
  const { hover, setHover, abriu, setAbriu } = o;
  const arrastando = useRef(false);
  const acabouDeArrastar = useRef(false);
  const apertou = useRef<{ x: number; y: number; janela: Promise<{ x: number; y: number } | null> } | null>(null);
  const alvo = useRef<{ x: number; y: number } | null>(null);
  const movendo = useRef(false);
  const parado = useRef<number | undefined>(undefined);
  const saida = useRef<number | undefined>(undefined);
  /**
   * Ponteiro sobre a ilha segundo o vigia do GTK (`vigiar_ponteiro` no Rust),
   * só no Linux; `null` até o primeiro aviso, para não travar quem não avisa.
   */
  const ponteiro = useRef<boolean | null>(null);

  const enviarPosicao = () => {
    const p = alvo.current;
    if (!p || movendo.current) return;
    alvo.current = null;
    movendo.current = true;
    void api
      .ilhaMover(p.x, p.y)
      .catch(() => undefined)
      .finally(() => {
        movendo.current = false;
        // Chegou outra posição enquanto esta ia: manda só a mais nova.
        if (alvo.current) enviarPosicao();
      });
  };
  const onPointerDown = (e: React.PointerEvent) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest("button, a, input")) return;
    apertou.current = {
      x: e.screenX,
      y: e.screenY,
      janela: api.ilhaGeometria().then(
        (g) => ({ x: g.x, y: g.y }),
        () => null,
      ),
    };
  };
  // Recolher com um pequeno atraso, para o mouse poder cruzar a borda.
  const onMouseEnter = () => {
    window.clearTimeout(saida.current);
    setHover(true);
  };
  const onPointerMove = (e: React.PointerEvent) => {
    const p = apertou.current;
    if (p && e.buttons & 1) {
      if (!arrastando.current) {
        if (Math.hypot(e.screenX - p.x, e.screenY - p.y) <= 4) return;
        arrastando.current = true;
        window.clearTimeout(parado.current);
        e.currentTarget.setPointerCapture(e.pointerId);
      }
      const escala = window.devicePixelRatio || 1;
      const dx = (e.screenX - p.x) * escala;
      const dy = (e.screenY - p.y) * escala;
      void p.janela.then((j) => {
        if (!j || apertou.current !== p) return;
        alvo.current = { x: Math.round(j.x + dx), y: Math.round(j.y + dy) };
        enviarPosicao();
      });
      return;
    }
    if (!hover) onMouseEnter();
    // Mouse parado na compacta abre a completa.
    if (!abriu) {
      window.clearTimeout(parado.current);
      parado.current = window.setTimeout(() => setAbriu(true), PARADO_MS);
    }
  };
  const onPointerUp = (e: React.PointerEvent) => {
    apertou.current = null;
    if (!arrastando.current) return;
    arrastando.current = false;
    acabouDeArrastar.current = true;
    window.setTimeout(() => (acabouDeArrastar.current = false), 0);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    // A janela vai para a borda; o mouse pode ficar fora dela sem `mouseleave`.
    setHover(false);
    setAbriu(false);
    void (async () => {
      try {
        // Espera o último movimento pedido assentar antes de medir.
        while (movendo.current || alvo.current) await new Promise((r) => window.setTimeout(r, 16));
        const [janela, lista] = await Promise.all([api.ilhaGeometria(), api.ilhaMonitores()]);
        // Com a moldura fixa, a borda mais próxima é a da ilha, não a da janela.
        const off = ilhaNaJanela.current;
        const g = off ? { x: janela.x + off.x, y: janela.y + off.y, largura: off.largura, altura: off.altura } : janela;
        const m = monitorDoPonto(lista, g.x + g.largura / 2, g.y + g.altura / 2);
        if (!m) return;
        const { borda, frac } = encaixar(m, g);
        gravarConfig({ borda, frac, monitor: m.name });
        o.onEncaixe(m);
      } catch (err) {
        o.onErro(errorMessage(err));
      }
    })();
  };
  const onClick = (e: React.MouseEvent) => {
    const fora = (e.target as HTMLElement).closest("button, a, input");
    apertou.current = null;
    if (!fora && !arrastando.current && !acabouDeArrastar.current) setAbriu(true);
  };
  const onMouseLeave = () => {
    window.clearTimeout(saida.current);
    window.clearTimeout(parado.current);
    // Arrastando, o ponteiro está capturado e sair da janela é esperado.
    if (!arrastando.current) apertou.current = null;
    saida.current = window.setTimeout(() => {
      // Durante o arrasto o mouse sai e volta; quem decide é o fim do arrasto.
      if (arrastando.current) return;
      setHover(false);
      setAbriu(false);
    }, SAIDA_MS);
  };
  useEffect(
    () => () => {
      window.clearTimeout(saida.current);
      window.clearTimeout(parado.current);
    },
    [],
  );

  // O `mouseleave` se perde quando a janela muda de tamanho debaixo do
  // ponteiro: enquanto aberta pelo mouse, confere a posição real duas vezes
  // seguidas antes de recolher.
  useEffect(() => {
    if (!hover) return;
    let foraSeguidas = 0;
    const id = window.setInterval(() => {
      // Com o vigia do GTK avisando, a saída já chega por `ilha-ponteiro`.
      if (arrastando.current || ponteiro.current !== null) return;
      void api.ilhaCursorDentro().then(
        (dentroDela) => {
          foraSeguidas = dentroDela ? 0 : foraSeguidas + 1;
          if (foraSeguidas >= 2) {
            setHover(false);
            setAbriu(false);
          }
        },
        () => undefined,
      );
    }, 400);
    return () => window.clearInterval(id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hover]);

  /** Solta tudo: timers, arrasto pela metade e o mouse. */
  const soltarTudo = useCallback(() => {
    window.clearTimeout(saida.current);
    window.clearTimeout(parado.current);
    apertou.current = null;
    arrastando.current = false;
    alvo.current = null;
    setHover(false);
    setAbriu(false);
    // Os setters vêm de `useState` de quem chama: estáveis.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // No Linux a entrada e a saída vêm do vigia do GTK: na camada o
  // `mouseleave` da página não dispara. A entrada cancela sempre a saída
  // pendente: antes, com `hover` ainda ligado, a reentrada era ignorada e a
  // ilha recolhia debaixo do mouse.
  const cruzou = useRef({ onMouseEnter, onMouseLeave });
  cruzou.current = { onMouseEnter, onMouseLeave };
  useEffect(() => {
    const fim = onIlhaPonteiro((dentro) => {
      ponteiro.current = dentro;
      if (dentro) cruzou.current.onMouseEnter();
      else cruzou.current.onMouseLeave();
    });
    return () => void fim.then((f) => f());
  }, []);

  const handlers = {
    // O WebKitGTK pode entregar um `mouseenter` atrasado depois de o ponteiro
    // sair da superfície; com o vigia dizendo "fora", ele não reabre a ilha.
    onMouseEnter: () => ponteiro.current !== false && onMouseEnter(),
    onMouseLeave,
    onPointerDown,
    onPointerMove,
    onPointerUp,
    onPointerCancel: onPointerUp,
    onLostPointerCapture: (e: React.PointerEvent) => arrastando.current && onPointerUp(e),
    onClick,
  };
  return { handlers, soltarTudo };
}

export default function Ilha() {
  const cfg = useIlhaConfig();
  /** Mouse sobre a ilha. */
  const [hover, setHover] = useState(false);
  /** Clicou ou parou o mouse na compacta: mostra a completa enquanto o mouse estiver em cima. */
  const [abriu, setAbriu] = useState(false);
  const [erro, setErro] = useState<string | null>(null);
  const { avisos, avisoAberto, setAvisoAberto, chegouAviso, dispensar } = useAvisos(cfg.som, hover);
  const d = useIlhaDados(chegouAviso);

  // Um pedido abre a ilha como um aviso; clicar fora ou Esc recolhe e deixa o
  // selo na compacta. Antes ele segurava a ilha aberta até ser respondido.
  const { pedido, pedidoAberto, recolherUm, recolherTodos } = usePedidos(d.pedidos);
  const expandida = (hover && abriu) || avisoAberto || pedidoAberto;
  // Sem o mouse em cima, o pedido recolhe sozinho (a ilha sem foco não sabe
  // de clique fora); o selo da compacta continua lembrando que há pedido.
  useEffect(() => {
    if (!pedidoAberto || hover || !pedido) return;
    const chave = pedido.chave;
    const id = window.setTimeout(() => recolherUm(chave), PEDIDO_MS);
    return () => window.clearTimeout(id);
  }, [pedidoAberto, hover, pedido, recolherUm]);
  const estado: Estado = expandida ? "expandida" : hover || !cfg.ocultar ? "compacta" : "oculta";
  const vert = vertical(cfg.borda);
  const mudandoForma = useMudandoForma(estado);

  const [monitor, setMonitor] = useMonitor(cfg.monitor, setErro);
  const [alturaConteudo, medir] = useAlturaConteudo();

  const [encaixe, setEncaixe] = useState(0);
  const disposicao = useGeometria(monitor, cfg.borda, cfg.frac, estado, alturaConteudo, encaixe);

  const { handlers, soltarTudo } = usePonteiro({
    hover,
    setHover,
    abriu,
    setAbriu,
    onEncaixe: (m) => {
      setMonitor(m);
      setEncaixe((n) => n + 1);
    },
    onErro: setErro,
  });

  // Recolhe tudo: clique fora (a ilha perde o foco), Esc ou ponteiro longe.
  // Também solta um arrasto que ficou pela metade, para nada segurar o ponteiro.
  const pedidosRef = useRef(d.pedidos);
  pedidosRef.current = d.pedidos;
  const recolher = useCallback(() => {
    soltarTudo();
    setAvisoAberto(false);
    // Recolhe os pedidos que estão aí agora; os que chegarem depois abrem de novo.
    recolherTodos(pedidosRef.current.map((p) => p.chave));
  }, [soltarTudo, recolherTodos]);
  useEffect(() => {
    const tecla = (e: KeyboardEvent) => {
      if (e.key === "Escape") recolher();
    };
    window.addEventListener("blur", recolher);
    window.addEventListener("keydown", tecla);
    return () => {
      window.removeEventListener("blur", recolher);
      window.removeEventListener("keydown", tecla);
    };
  }, [recolher]);

  const abrir = (task: Task["id"] | null, area: string | null = null) => {
    void api.ilhaNav(task, area).catch((e) => setErro(errorMessage(e)));
  };

  const aviso = avisos[0] ?? null;
  const pct = d.limite5h?.utilization != null ? Math.round(d.limite5h.utilization * 100) : null;

  const classe = [
    classeDa(cfg.aparencia, cfg.borda, vert, estado, !!pedido, aviso && avisoAberto ? aviso.resultado : null),
    cfg.aparencia === "nebulosa" && !cfg.estrelas ? "ilha--sem-estrelas" : "",
    cfg.aparencia === "nebulosa" && !cfg.movimento ? "ilha--parada" : "",
  ]
    .filter(Boolean)
    .join(" ");
  // A repintura inteira (`--viva`) segue até a forma terminar de recolher:
  // sem ela, o WebKitGTK deixava pedaços da ilha aberta na tela.
  const area = [
    "ilha-area",
    MOLDURA_FIXA && (hover || expandida || mudandoForma) ? "ilha-area--viva" : "",
    expandida ? "ilha-area--aberta" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={area} style={disposicao?.area} {...handlers}>
      <div className={classe} style={disposicao?.ilha} data-area="ilha">
        {estado === "oculta" ? (
          <span className="ilha-faixa-oculta" aria-label="Ilha do Argus: passe o mouse para mostrar" />
        ) : !expandida ? (
          <Compacta d={d} vert={vert} pct={pct} temPedido={!!pedido} avisos={avisos} />
        ) : (
          <Expandida
            d={d}
            medir={medir}
            erro={erro}
            setErro={setErro}
            pedido={pedido}
            avisos={avisos}
            pct={pct}
            onAbrir={abrir}
            onDispensar={dispensar}
          />
        )}
      </div>
    </div>
  );
}

/** Verdadeiro por `FORMA_MS` depois de cada troca de estado (a forma ainda anima). */
function useMudandoForma(estado: Estado): boolean {
  const [mudando, setMudando] = useState(false);
  const anterior = useRef(estado);
  useEffect(() => {
    if (anterior.current === estado) return;
    anterior.current = estado;
    setMudando(true);
    const id = window.setTimeout(() => setMudando(false), FORMA_MS);
    return () => window.clearTimeout(id);
  }, [estado]);
  return mudando;
}

/** Avisos de fim de turno: lista, se a ilha está aberta por um deles, e o som. */
function useAvisos(som: boolean, hover: boolean) {
  const [avisos, setAvisos] = useState<Aviso[]>([]);
  const [avisoAberto, setAvisoAberto] = useState(false);
  const somRef = useRef(som);
  somRef.current = som;

  const chegouAviso = useCallback((a: Aviso) => {
    setAvisos((lista) => [a, ...lista.filter((x) => x.task !== a.task)].slice(0, 9));
    setAvisoAberto(true);
    if (somRef.current) {
      void api.ilhaFocus().then(
        (f) => !f.main && !f.ilha && !f.opcoes && tocarAviso(a.resultado !== "ok"),
        () => undefined,
      );
    }
  }, []);

  // O aviso abre a ilha por alguns segundos; o mouse em cima segura aberta.
  useEffect(() => {
    if (!avisoAberto || hover) return;
    const id = window.setTimeout(() => setAvisoAberto(false), AVISO_MS);
    return () => window.clearTimeout(id);
  }, [avisoAberto, hover, avisos]);

  const dispensar = (task: Task["id"]) => {
    setAvisos((l) => l.filter((a) => a.task !== task));
    setAvisoAberto(false);
  };
  return { avisos, avisoAberto, setAvisoAberto, chegouAviso, dispensar };
}

/**
 * Moldura fixa no Linux (ver `moldura` em geometria.ts e `ilha_area_clicavel`
 * no Rust). No Windows a janela continua do tamanho da ilha.
 */
const MOLDURA_FIXA = /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent);

/** Retângulo da ilha dentro da janela, em px físicos: o encaixe depois do arrasto mede por ele. */
const ilhaNaJanela: { current: Geometria | null } = { current: null };

interface Disposicao {
  /** Área que recebe o mouse (px CSS na janela): da borda até a ilha, sem o vão da margem. */
  area: React.CSSProperties;
  /** A ilha dentro da área. */
  ilha: React.CSSProperties;
}

/**
 * Aplica posição e tamanho. `encaixe` força reaplicar quando o arrasto
 * termina na mesma borda e fração (a config não muda, mas a janela saiu do lugar).
 * Com a moldura fixa, a janela só muda com a borda, a fração ou o monitor; o
 * estado muda só o CSS e o recorte do mouse.
 */
function useGeometria(
  monitor: IlhaMonitor | null,
  borda: Borda,
  frac: number,
  estado: Estado,
  altura: number,
  encaixe: number,
): Disposicao | null {
  const mold = monitor && MOLDURA_FIXA ? moldura(monitor, borda, frac) : null;
  const chaveJanela = MOLDURA_FIXA ? "" : `${estado}|${altura}`;
  useEffect(() => {
    if (!monitor) return;
    const g = MOLDURA_FIXA ? moldura(monitor, borda, frac) : posicionar(monitor, borda, frac, estado, altura || undefined);
    void api
      .ilhaAplicarGeometria(g)
      .then(repintarDepois)
      .catch(() => undefined);
    // `estado` e `altura` só contam sem a moldura fixa (`chaveJanela`).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [monitor, borda, frac, encaixe, chaveJanela]);

  // A janela mudou de tamanho: repinta tudo. No WebKitGTK com janela
  // transparente (e `WEBKIT_DISABLE_DMABUF_RENDERER`), a área nova ficava sem
  // pintar até algo mudar nela: a ilha abria só com as linhas da lista que
  // tinham acabado de atualizar, sem fundo nem borda (print de 10/12/2026).
  useEffect(() => {
    window.addEventListener("resize", repintarDepois);
    return () => window.removeEventListener("resize", repintarDepois);
  }, []);

  const rel = mold && monitor ? dentroDaMoldura(monitor, posicionar(monitor, borda, frac, estado, altura || undefined), mold) : null;
  let area: Geometria | null = null;
  if (rel && mold && monitor) {
    const escala = monitor.scale > 0 ? monitor.scale : 1;
    const mw = mold.largura / escala;
    const mh = mold.altura / escala;
    area =
      borda === "top"
        ? { x: rel.x, y: 0, largura: rel.largura, altura: rel.y + rel.altura }
        : borda === "bottom"
          ? { x: rel.x, y: rel.y, largura: rel.largura, altura: mh - rel.y }
          : borda === "left"
            ? { x: 0, y: rel.y, largura: rel.x + rel.largura, altura: rel.altura }
            : { x: rel.x, y: rel.y, largura: mw - rel.x, altura: rel.altura };
    ilhaNaJanela.current = {
      x: Math.round(rel.x * escala),
      y: Math.round(rel.y * escala),
      largura: Math.round(rel.largura * escala),
      altura: Math.round(rel.altura * escala),
    };
  }
  const ax = area?.x;
  const ay = area?.y;
  const aw = area?.largura;
  const ah = area?.altura;
  useEffect(() => {
    if (ax == null || ay == null || aw == null || ah == null) return;
    // Com a moldura fixa a janela não muda de tamanho e o `resize` nunca
    // dispara: a ilha abria só com as linhas da lista, sem fundo nem borda
    // (print de 12/12/2026). Repinta a cada mudança da área.
    void api
      .ilhaAreaClicavel(ax, ay, aw, ah)
      .then(repintarDepois)
      .catch(() => undefined);
  }, [ax, ay, aw, ah]);

  if (!rel || !area) return null;
  return {
    area: { left: area.x, top: area.y, width: area.largura, height: area.altura },
    ilha: { position: "absolute", left: rel.x - area.x, top: rel.y - area.y, width: rel.largura, height: rel.altura },
  };
}

function classeDa(aparencia: string, borda: Borda, vert: boolean, estado: Estado, temPedido: boolean, avisoAberto: string | null): string {
  return [
    "ilha",
    `ilha--${aparencia}`,
    vert ? "ilha--vertical" : "ilha--horizontal",
    `ilha--${borda}`,
    estado === "expandida" ? "ilha--aberta" : estado === "oculta" ? "ilha--oculta" : "ilha--compacta",
    temPedido ? "ilha--pedido" : avisoAberto ? `ilha--aviso ilha--aviso-${avisoAberto}` : "",
  ]
    .filter(Boolean)
    .join(" ");
}

/** Ilha aberta: topo, erro, pedido, aviso, mídia, uso e conversas. */
function Expandida({
  d,
  medir,
  erro,
  setErro,
  pedido,
  avisos,
  pct,
  onAbrir,
  onDispensar,
}: {
  d: Dados;
  medir: (el: HTMLDivElement | null) => void;
  erro: string | null;
  setErro: (e: string | null) => void;
  pedido: Pedido | null;
  avisos: Aviso[];
  pct: number | null;
  onAbrir: (task: Task["id"] | null, area?: string | null) => void;
  onDispensar: (task: Task["id"]) => void;
}) {
  const aviso = avisos[0] ?? null;
  return (
    <div className="ilha-corpo" ref={medir}>
      <header className="ilha-topo">
        <span className="ilha-alca" aria-hidden="true" />
        <span className="ilha-topo-txt">{d.ativas > 0 ? `${d.ativas} trabalhando` : "Nenhum agente trabalhando"}</span>
        <button className="ilha-link" onClick={() => onAbrir(null, "chat")}>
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
          onAbrir={() => onAbrir(pedido.task)}
          onErro={setErro}
        />
      )}

      {aviso && <ModAviso aviso={aviso} mais={avisos.length - 1} onAbrir={() => onAbrir(aviso.task)} onDispensar={() => onDispensar(aviso.task)} />}
      <ModMidia d={d} />
      <ModUso d={d} pct={pct} />
      <ModConversas d={d} onAbrir={onAbrir} />
    </div>
  );
}

function Capa({ d, tam }: { d: Dados; tam: "p" | "g" }) {
  return (
    <span className={`ilha-capa ilha-capa--${tam}`} aria-hidden="true">
      {d.capa ? <img src={d.capa} alt="" draggable={false} onError={d.capaFalhou} /> : <Icon d={ICON.note} size={tam === "p" ? 14 : 22} />}
    </span>
  );
}

function BotaoPlay({ d, tam = 14 }: { d: Dados; tam?: number }) {
  const tocando = d.media?.playing ?? false;
  return (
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
}

/** Ilha recolhida: mídia, uso, conversas trabalhando e os selos. */
function Compacta({ d, vert, pct, temPedido, avisos }: { d: Dados; vert: boolean; pct: number | null; temPedido: boolean; avisos: Aviso[] }) {
  const aviso = avisos[0] ?? null;
  return (
    <div className="ilha-compacta">
      <Capa d={d} tam="p" />
      {!vert && (
        <span className="ilha-faixa" title={d.media ? `${d.media.title} — ${d.media.artist}` : "Nada tocando"}>
          <b>{d.media?.title || "Nada tocando"}</b>
          {d.media?.artist && <small>{d.media.artist}</small>}
        </span>
      )}
      <BotaoPlay d={d} />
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
      {temPedido && (
        <span className="ilha-selo ilha-selo--pedido" title={`${d.pedidos.length} pedido(s) esperando resposta`}>
          ?
        </span>
      )}
      {avisos.length > 0 && (
        <span className={`ilha-selo ilha-selo--${aviso?.resultado ?? "ok"}`} title={`${avisos.length} aviso(s)`}>
          {avisos.length}
        </span>
      )}
    </div>
  );
}

function ModAviso({ aviso, mais, onAbrir, onDispensar }: { aviso: Aviso; mais: number; onAbrir: () => void; onDispensar: () => void }) {
  return (
    <section className={`ilha-mod ilha-aviso ilha-aviso--${aviso.resultado}`} aria-live="polite">
      <span className="ilha-aviso-ico" aria-hidden="true">
        <Icon d={aviso.resultado === "ok" ? "M9 16.2 4.8 12l-1.4 1.4L9 19 21 7l-1.4-1.4z" : ICON.alert} size={16} />
      </span>
      <button className="ilha-aviso-txt" onClick={onAbrir} title="Abrir a conversa no Argus">
        <b>{aviso.resultado === "ok" ? "Turno concluído" : aviso.resultado === "falhou" ? "Turno falhou" : "Turno parado"}</b>
        <small>{aviso.titulo}</small>
        {aviso.detalhe && <small className="ilha-aviso-det">{aviso.detalhe}</small>}
      </button>
      {mais > 0 && <span className="ilha-selo">+{mais}</span>}
      <button className="ilha-link" onClick={onDispensar}>
        Dispensar
      </button>
    </section>
  );
}

function ModMidia({ d }: { d: Dados }) {
  const local = d.media?.app === "Argus";
  return (
    <section className="ilha-mod ilha-midia" aria-label="Mídia">
      <Capa d={d} tam="g" />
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
        <BotaoPlay d={d} tam={16} />
        {!local && (
          <button className="ilha-btn" aria-label="Próxima" title="Próxima" disabled={!d.media} onClick={() => void d.comandoMedia("Next")}>
            <Icon d={ICON.next} size={14} />
          </button>
        )}
      </div>
    </section>
  );
}

/** CPU e memória do sistema, relidas a cada 2 s enquanto a ilha aberta está na tela. */
function useUsoSistema(): SystemUsage | null {
  const [uso, setUso] = useState<SystemUsage | null>(null);
  useEffect(() => {
    let vivo = true;
    const ler = () =>
      api.systemUsage().then(
        (u) => {
          if (vivo) setUso(u);
        },
        () => undefined,
      );
    void ler();
    const id = window.setInterval(() => void ler(), 2000);
    return () => {
      vivo = false;
      window.clearInterval(id);
    };
  }, []);
  return uso;
}

function ModUso({ d, pct }: { d: Dados; pct: number | null }) {
  const uso = useUsoSistema();
  const cpu = uso ? Math.round(uso.cpu) : null;
  return (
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
      <div className="ilha-uso-cpu">
        <small>CPU</small>
        <b className="ilha-tab" title="Uso global da CPU do sistema">
          {cpu != null ? `${cpu}%` : "—"}
        </b>
        <span
          className="ilha-prog-barra"
          role="meter"
          aria-label="Uso da CPU"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={cpu ?? 0}
        >
          <span className={cpu != null && cpu >= 90 ? "alto" : cpu != null && cpu >= 70 ? "medio" : ""} style={{ width: `${cpu ?? 0}%` }} />
        </span>
      </div>
      <div className="ilha-uso-mem">
        <small>Memória</small>
        <b className="ilha-tab" title="Memória usada do sistema">
          {uso ? `${formatIntPt(uso.mem_used_mb)} MB` : "—"}
        </b>
        <small className="ilha-tab">{uso ? `de ${formatIntPt(uso.mem_total_mb)} MB` : "Lendo…"}</small>
      </div>
    </section>
  );
}

function ModConversas({ d, onAbrir }: { d: Dados; onAbrir: (task: Task["id"] | null, area?: string | null) => void }) {
  return (
    <section className="ilha-mod ilha-convs" aria-label="Conversas">
      <ul>
        {d.recentes.length === 0 && <li className="ilha-vazio">Nenhuma conversa aberta</li>}
        {d.recentes.map((t) => {
          const st = taskStateLabel(t.state);
          return (
            <li key={t.id}>
              <button onClick={() => onAbrir(t.id)} title="Abrir no Argus">
                <span className={`ilha-est ilha-est--${st.tone}`} aria-hidden="true" />
                <span className="ilha-conv-tit">{tituloDa(t, t.id)}</span>
                <small>{provedor(t.provider)}</small>
                <small className={`ilha-tom--${st.tone}`}>{st.label.split(":")[0]}</small>
              </button>
            </li>
          );
        })}
      </ul>
      <button className="ilha-link" onClick={() => onAbrir(null, "chat")}>
        Ver todas no Argus
      </button>
    </section>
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
