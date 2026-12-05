/**
 * Prévia do frontend do projeto ativo: o servidor de dev dentro do inspetor.
 *
 * "Ver o agente moldando o frontend ao vivo" aqui não tem protocolo novo — é o
 * HMR do próprio projeto do usuário dentro de um `iframe`. O Argus só descobre
 * o comando (`runs.rs`) e embute a porta que já responde (`procs.rs`), como a
 * aba Dispositivos faz com o Screen-Mirror. A legenda diz isso com todas as
 * letras: o app é dele, servido pelo servidor de dev dele.
 *
 * `iframe` de outra origem não deixa ler o DOM. O modo "apontar" daqui depende
 * do plugin Vite `argus-apontar` (`crates/core/assets/preview/`), que roda
 * dentro do app do usuário e conversa com esta aba por `postMessage`:
 * "ola" → "pronto" no carregamento, "ligar"/"desligar" e, de volta, cada
 * "apontado" e o "fim". Só se aceita mensagem do próprio `iframe`, na origem do
 * servidor de dev. Cada elemento apontado vai para a caixa da conversa ativa.
 */
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { api, baseName, errorMessage, samePath, type Mockup, type Path, type PreviewPlugin, type TaskId } from "@/api";
import { useApp, useWorkbench } from "@/store";
import { useActiveContext } from "@/shell/useActiveContext";
import { recortar, type Apontado } from "@/views/chat/apontar";
import { entregarApontado } from "@/views/chat/apontarBus";
import { Icon } from "@/shell/icons";
import { ensureRunsSync, preferredServer, serverOf, startCommand, useRuns } from "@/views/builds/runs";
import "./preview.css";

/** Ação curta com erro mostrado no próprio painel (não no aviso global). */
async function act(fn: () => Promise<void>, setError: (m: string | null) => void): Promise<void> {
  try {
    await fn();
    setError(null);
  } catch (e) {
    setError(errorMessage(e));
  }
}

/**
 * A aba tem duas fontes: o app do projeto (servidor de dev) e os mockups que
 * um agente grava em `.argus/mockups/` (skill `estilos-ui`). Sem mockup, é só
 * o app, como sempre foi. Mockup novo ou alterado enquanto a aba está aberta
 * traz a aba para ele: o agente gravou para o usuário ver.
 */
export default function PreviewPanel({ project, taskId }: { project: Path | null; taskId: TaskId | null }) {
  // No modo Isolado o agente grava na cópia (worktree), não na pasta do projeto.
  const workdir = useApp((s) => (taskId != null ? (s.tasks.find((t) => t.id === taskId)?.workdir ?? null) : null));
  const mockups = useMockups(project, workdir);
  const [fonte, setFonte] = useState<"app" | "mockups">("app");
  const visto = useRef<number | null>(null);
  useEffect(() => {
    const topo = mockups[0]?.alterado ?? 0;
    if (visto.current == null) {
      // Primeira leitura: abre nos mockups só se um deles é recente.
      if (topo && Date.now() - topo < 15 * 60_000) setFonte("mockups");
    } else if (topo > visto.current) {
      setFonte("mockups");
    }
    visto.current = topo;
  }, [mockups]);
  useEffect(() => {
    visto.current = null;
    setFonte("app");
  }, [project]);

  if (!project || mockups.length === 0) return <AppPreview project={project} taskId={taskId} />;
  return (
    <div className="pv">
      <div className="pv-src" role="tablist" aria-label="O que mostrar na prévia">
        <button type="button" role="tab" aria-selected={fonte === "app"} className={fonte === "app" ? "on" : undefined} onClick={() => setFonte("app")}>
          App
        </button>
        <button type="button" role="tab" aria-selected={fonte === "mockups"} className={fonte === "mockups" ? "on" : undefined} onClick={() => setFonte("mockups")}>
          Mockups <span className="pv-src-n">{mockups.length}</span>
        </button>
      </div>
      {fonte === "mockups" ? <MockupView mockups={mockups} /> : <AppPreview project={project} taskId={taskId} />}
    </div>
  );
}

/** Mockup com a pasta de onde veio (projeto ou cópia isolada da conversa). */
type MockupDe = Mockup & { base: Path; isolada: boolean };

/**
 * Lista de `.argus/mockups/` do projeto e, se a conversa roda numa cópia
 * isolada, também da cópia. Relida a cada 2 s enquanto a aba está montada.
 */
function useMockups(project: Path | null, workdir: Path | null): MockupDe[] {
  const [lista, setLista] = useState<MockupDe[]>([]);
  useEffect(() => {
    setLista([]);
    if (!project) return;
    const bases: { base: Path; isolada: boolean }[] = [{ base: project, isolada: false }];
    if (workdir && !samePath(workdir, project)) bases.unshift({ base: workdir, isolada: true });
    let vivo = true;
    const ler = () =>
      void Promise.all(
        bases.map((b) =>
          api.previewMockups(b.base).then(
            (l) => l.map((m) => ({ ...m, ...b })),
            () => [] as MockupDe[],
          ),
        ),
      ).then((partes) => {
        if (!vivo) return;
        // Mesmo nome nas duas pastas: vale o da cópia isolada (é onde o agente grava).
        const vistos = new Set<string>();
        const l = partes
          .flat()
          .filter((m) => (vistos.has(m.nome) ? false : (vistos.add(m.nome), true)))
          .sort((a, b) => b.alterado - a.alterado);
        setLista((atual) => (JSON.stringify(atual) === JSON.stringify(l) ? atual : l));
      });
    ler();
    const t = window.setInterval(ler, 2000);
    return () => {
      vivo = false;
      window.clearInterval(t);
    };
  }, [project, workdir]);
  return lista;
}

/**
 * Um mockup por vez num `iframe` com `srcdoc`. O `sandbox` permite script (o
 * mockup pode ter abas e estados) mas não `allow-same-origin`: a página roda
 * numa origem opaca, sem acesso ao Argus nem ao disco.
 */
function MockupView({ mockups }: { mockups: MockupDe[] }) {
  const [nome, setNome] = useState<string>(mockups[0].nome);
  const [html, setHtml] = useState<string | null>(null);
  const [erro, setErro] = useState<string | null>(null);
  const [aparelho, setAparelho] = useAparelho();
  const atual = mockups.find((m) => m.nome === nome) ?? mockups[0];
  // O mais recente vira o atual quando muda (o agente acabou de gravar).
  const topo = mockups[0];
  const ultimoTopo = useRef(`${topo.nome}#${topo.alterado}`);
  useEffect(() => {
    const k = `${topo.nome}#${topo.alterado}`;
    if (k !== ultimoTopo.current) {
      ultimoTopo.current = k;
      setNome(topo.nome);
    }
  }, [topo.nome, topo.alterado]);
  useEffect(() => {
    let vivo = true;
    api.previewMockupRead(atual.base, atual.nome).then(
      (t) => vivo && (setHtml(t), setErro(null)),
      (e: unknown) => vivo && setErro(errorMessage(e)),
    );
    return () => {
      vivo = false;
    };
  }, [atual.base, atual.nome, atual.alterado]);

  return (
    <>
      <div className="pv-bar">
        {mockups.length > 1 ? (
          <select className="pv-mk-sel" aria-label="Mockup" value={atual.nome} onChange={(e) => setNome(e.target.value)}>
            {mockups.map((m) => (
              <option key={m.nome} value={m.nome}>
                {m.nome.replace(/\.html$/, "")}
              </option>
            ))}
          </select>
        ) : (
          <span className="pv-state">
            <b>{atual.nome.replace(/\.html$/, "")}</b>
          </span>
        )}
        <span className="pv-state pv-mk-hora">{horaPt(atual.alterado)}</span>
        <SeletorAparelho valor={aparelho} onChange={setAparelho} />
      </div>
      {erro ? (
        <div className="err small" role="alert">
          {erro}
        </div>
      ) : (
        <Moldura aparelho={aparelho}>
          <iframe className="pv-frame" sandbox="allow-scripts" srcDoc={html ?? ""} title={`Mockup ${atual.nome}`} />
        </Moldura>
      )}
      <p className="pv-note">
        Mockup gravado pelo agente em <code>.argus/mockups/</code>
        {atual.isolada ? " da cópia isolada desta conversa" : ""}. Responda na conversa qual opção segue ou o que ajustar.
      </p>
    </>
  );
}

// ------------------------------------------------------------ tela de aparelho

/**
 * Tamanho de tela emulado. "livre" ocupa o painel inteiro; celular e tablet
 * fixam a viewport do iframe (390×844 e 820×1180, CSS px) e encolhem a moldura
 * por escala para caber. Muda só a largura que o app enxerga — é o que dispara
 * layout responsivo (media queries, breakpoints do Tailwind, `innerWidth`).
 * Não muda o user agent, não liga `pointer: coarse` nem eventos de toque, e
 * as APIs nativas (Tauri, Capacitor) continuam ausentes como no navegador.
 */
export type Aparelho = "livre" | "celular" | "tablet";
const TELAS: Record<Exclude<Aparelho, "livre">, { w: number; h: number; nome: string }> = {
  celular: { w: 390, h: 844, nome: "celular" },
  tablet: { w: 820, h: 1180, nome: "tablet" },
};
const APARELHO_KEY = "argus.previa.aparelho";

function useAparelho(): [Aparelho, (a: Aparelho) => void] {
  const [a, setA] = useState<Aparelho>(() => {
    try {
      const v = localStorage.getItem(APARELHO_KEY);
      return v === "celular" || v === "tablet" ? v : "livre";
    } catch {
      return "livre";
    }
  });
  const set = (v: Aparelho) => {
    setA(v);
    try {
      localStorage.setItem(APARELHO_KEY, v);
    } catch {
      /* sem localStorage: vale só nesta aba */
    }
  };
  return [a, set];
}

/** Texto para o pedido: o agente precisa saber que o elemento veio da tela estreita. */
function telaDe(a: Aparelho): string {
  return a === "livre" ? "" : ` em tela de ${TELAS[a].nome} ${TELAS[a].w}×${TELAS[a].h}`;
}

function SeletorAparelho({ valor, onChange }: { valor: Aparelho; onChange: (a: Aparelho) => void }) {
  const ops: { id: Aparelho; rotulo: string; dica: string }[] = [
    { id: "livre", rotulo: "Livre", dica: "Ocupa o painel inteiro" },
    { id: "celular", rotulo: "Celular", dica: "Tela de 390×844, como um celular em retrato" },
    { id: "tablet", rotulo: "Tablet", dica: "Tela de 820×1180, como um tablet em retrato" },
  ];
  return (
    <span className="pv-dev" role="radiogroup" aria-label="Tamanho da tela">
      {ops.map((o) => (
        <button key={o.id} type="button" role="radio" aria-checked={valor === o.id} className={valor === o.id ? "on" : undefined} title={o.dica} onClick={() => onChange(o.id)}>
          {o.rotulo}
        </button>
      ))}
    </span>
  );
}

/** Moldura em volta da tela: 8 px de padding e 1 px de borda de cada lado. */
const MOLDURA = 18;

function Moldura({ aparelho, children }: { aparelho: Aparelho; children: ReactNode }) {
  const palco = useRef<HTMLDivElement>(null);
  const [esc, setEsc] = useState(1);
  useLayoutEffect(() => {
    if (aparelho === "livre" || !palco.current) return;
    const el = palco.current;
    const t = TELAS[aparelho];
    const medir = () => {
      const s = Math.min(1, (el.clientWidth - 24) / (t.w + MOLDURA), (el.clientHeight - 24) / (t.h + MOLDURA));
      setEsc(Math.max(0.15, s));
    };
    medir();
    const ro = new ResizeObserver(medir);
    ro.observe(el);
    return () => ro.disconnect();
  }, [aparelho]);
  if (aparelho === "livre") return <>{children}</>;
  const t = TELAS[aparelho];
  return (
    <div ref={palco} className="pv-palco">
      <div className="pv-encaixe" style={{ width: (t.w + MOLDURA) * esc, height: (t.h + MOLDURA) * esc }}>
        <div className={`pv-aparelho ${aparelho}`} style={{ width: t.w + MOLDURA, height: t.h + MOLDURA, transform: `scale(${esc})` }}>
          {children}
        </div>
      </div>
      <span className="pv-escala">
        {t.w}×{t.h}
        {esc < 1 ? ` · ${Math.round(esc * 100)}%` : ""}
      </span>
    </div>
  );
}

// ------------------------------------------------------------ página (aba do Ctrl+K)

/**
 * A Prévia aberta como aba do editor (Ctrl+K › Abrir como aba › Prévia), com o
 * espaço da área central em vez da coluna do inspetor. Segue o projeto ativo;
 * o elemento apontado vai para a conversa desse projeto que estiver aberta
 * numa aba (a ativa de algum grupo, senão a primeira que achar).
 */
export function PreviewPage() {
  const { project } = useActiveContext();
  const taskId = useWorkbench((s) => {
    if (!project) return null;
    const tasks = useApp.getState().tasks;
    const doProjeto = (task: TaskId | null) => task != null && samePath(tasks.find((t) => t.id === task)?.project ?? "", project);
    let achado: TaskId | null = null;
    for (const g of s.groups) {
      for (const t of g.tabs) {
        if (t.kind.type !== "chat" || !doProjeto(t.kind.task)) continue;
        if (g.active === t.id) return t.kind.task;
        achado ??= t.kind.task;
      }
    }
    return achado;
  });
  return (
    <div className="pv-page">
      <PreviewPanel project={project} taskId={taskId} />
    </div>
  );
}

function horaPt(ms: number): string {
  if (!ms) return "";
  return new Date(ms).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
}

function AppPreview({ project, taskId }: { project: Path | null; taskId: TaskId | null }) {
  useEffect(ensureRunsSync, []);
  const run = useRuns((s) => (project ? serverOf(s.runs, project) : undefined));
  const cmd = useRuns((s) => (project ? preferredServer(s, project) : undefined));
  // Recarregar o iframe sem reiniciar o servidor.
  const [frame, setFrame] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!project) {
    return (
      <div className="pv-empty">
        <h2>Nenhum projeto ativo</h2>
        <p>Abra uma conversa ou escolha um projeto na barra à esquerda para ver o frontend dele aqui.</p>
      </div>
    );
  }

  const start = () => {
    if (!cmd) return;
    setBusy(true);
    void act(() => startCommand(project, cmd.id), setError).finally(() => setBusy(false));
  };
  const stop = () => {
    if (!run) return;
    setBusy(true);
    void act(() => api.runsStop(run.id), setError).finally(() => setBusy(false));
  };

  // Servidor no ar com endereço: o `iframe` é o próprio app do usuário.
  if (run?.url) {
    return (
      <PreviewFrame
        key={`${run.url}#${frame}`}
        url={run.url}
        port={run.port}
        project={project}
        taskId={taskId}
        busy={busy}
        error={error}
        setError={setError}
        onReload={() => setFrame((n) => n + 1)}
        onStop={stop}
      />
    );
  }

  // Servidor subindo: a porta ainda não respondeu.
  if (run) {
    return (
      <div className="pv-empty">
        <h2>Subindo o servidor de dev</h2>
        <p>
          {run.label}
          {run.port != null ? ` — aguardando a porta ${run.port} responder.` : " — aguardando a porta responder."}
        </p>
        <div className="pv-actions">
          <button disabled={busy} onClick={stop}>
            <Icon name="stop" size={14} /> Parar
          </button>
        </div>
        {error && <div className="err small" role="alert">{error}</div>}
      </div>
    );
  }

  // Nada no ar: explica o que a aba é e oferece o botão quando há comando.
  return (
    <div className="pv-empty">
      <h2>Prévia do projeto</h2>
      <p>
        O Argus embute o servidor de dev de <b>{baseName(project)}</b> aqui. Com o servidor no ar, cada arquivo que o agente
        salva repinta esta região pelo HMR do próprio projeto.
      </p>
      {cmd ? (
        <p>
          Servidor detectado: <code>{cmd.label}</code>
          {cmd.port != null ? ` (porta ${cmd.port})` : ""}.
        </p>
      ) : (
        <p>Nenhum servidor de dev detectado neste projeto. Ele sai do script <code>dev</code> do package.json.</p>
      )}
      <div className="pv-actions">
        {cmd && (
          <button className="primary" disabled={busy} onClick={start}>
            <Icon name="play" size={14} /> Iniciar {cmd.label}
          </button>
        )}
      </div>
      {error && <div className="err small" role="alert">{error}</div>}
    </div>
  );
}

/** Estado do aperto de mão com o plugin dentro do app. */
type Plugin = "perguntando" | "ativo" | "ausente";

function PreviewFrame(props: {
  url: string;
  port: number | null;
  project: Path;
  taskId: TaskId | null;
  busy: boolean;
  error: string | null;
  setError: (m: string | null) => void;
  onReload: () => void;
  onStop: () => void;
}) {
  const { url, port, project, taskId, busy, error, setError, onReload, onStop } = props;
  const ref = useRef<HTMLIFrameElement>(null);
  const origem = origemDe(url);
  const [plugin, setPlugin] = useState<Plugin>("perguntando");
  const [apontando, setApontando] = useState(false);
  const semFoto = useRef(false);
  const [aviso, setAviso] = useState<string | null>(null);
  const [aparelho, setAparelho] = useAparelho();

  const postar = useCallback(
    (msg: Record<string, unknown>) => {
      if (origem) ref.current?.contentWindow?.postMessage({ argus: "apontar", ...msg }, origem);
    },
    [origem],
  );

  // A cada carregamento do iframe (inclusive navegação interna), pergunta pelo plugin.
  const aoCarregar = () => {
    setPlugin((p) => (p === "ativo" ? p : "perguntando"));
    setApontando(false);
    postar({ tipo: "ola" });
    window.setTimeout(() => setPlugin((p) => (p === "perguntando" ? "ausente" : p)), 1500);
  };

  useEffect(() => {
    const ouvir = async (e: MessageEvent) => {
      if (e.source !== ref.current?.contentWindow || e.origin !== origem) return;
      const m = e.data as { argus?: string; tipo?: string; dados?: Apontado } | null;
      if (!m || m.argus !== "apontar") return;
      if (m.tipo === "pronto") setPlugin("ativo");
      else if (m.tipo === "fim") setApontando(false);
      else if (m.tipo === "apontado" && m.dados) {
        const a = m.dados;
        if (taskId == null) {
          setAviso("Abra uma conversa para receber o elemento apontado.");
          return;
        }
        // A caixa vem em px do iframe; a foto é da janela inteira.
        // Em tela de celular/tablet o iframe está em escala (Moldura): a caixa
        // é multiplicada pelo fator antes de somar a posição na janela.
        const r = ref.current!.getBoundingClientRect();
        const k = ref.current!.offsetWidth ? r.width / ref.current!.offsetWidth : 1;
        const naJanela = {
          ...a,
          caixa: { x: r.left + a.caixa.x * k, y: r.top + a.caixa.y * k, w: a.caixa.w * k, h: a.caixa.h * k },
        };
        let foto: Blob | null = null;
        if (!semFoto.current) {
          try {
            foto = await recortar(await api.windowSnapshot(), naJanela.caixa);
          } catch (err) {
            semFoto.current = true;
            setAviso(`Sem a imagem do elemento: ${errorMessage(err)}. O texto com arquivo e linha vai igual.`);
          }
        }
        const entregue = entregarApontado(taskId, { a: naJanela, foto, onde: `no app do projeto ${baseName(project)} (${origem})${telaDe(aparelho)}` });
        setAviso(entregue ? null : "A conversa ativa não está aberta: abra a aba dela para receber o elemento.");
      }
    };
    const f = (e: MessageEvent) => void ouvir(e);
    addEventListener("message", f);
    return () => removeEventListener("message", f);
  }, [origem, taskId, project, aparelho]);

  // Sair da aba no meio do apontar não deixa o app do usuário preso no modo.
  useEffect(() => () => postar({ tipo: "desligar" }), [postar]);

  const alternar = () => {
    if (apontando) {
      postar({ tipo: "desligar" });
      setApontando(false);
      return;
    }
    const cs = getComputedStyle(document.documentElement);
    postar({ tipo: "ligar", cores: { destaque: cs.getPropertyValue("--accent").trim(), sobreDestaque: cs.getPropertyValue("--on-accent").trim() } });
    setApontando(true);
    setAviso(null);
    ref.current?.focus();
  };

  return (
    <div className="pv">
      <div className="pv-bar">
        <span className="pv-state">
          <b>{baseName(project)}</b> em <b>:{port}</b>
        </span>
        <div className="pv-actions">
          {plugin === "ativo" && (
            <button
              className={apontando ? "primary" : undefined}
              aria-pressed={apontando}
              title={apontando ? "Concluir (Enter ou Esc dentro da prévia)" : "Apontar elementos do app para a conversa"}
              onClick={alternar}
            >
              <Icon name="crosshair" size={14} /> {apontando ? "Concluir" : "Apontar"}
            </button>
          )}
          <SeletorAparelho valor={aparelho} onChange={setAparelho} />
          <button title="Recarregar a prévia" onClick={onReload}>
            <Icon name="refresh" size={14} />
          </button>
          <button title="Abrir no navegador" onClick={() => void act(() => api.systemOpenUrl(url), setError)}>
            <Icon name="globe" size={14} />
          </button>
          <button title="Parar o servidor de dev" disabled={busy} onClick={onStop}>
            <Icon name="stop" size={14} />
          </button>
        </div>
      </div>
      <Moldura aparelho={aparelho}>
        <iframe
          ref={ref}
          className="pv-frame"
          src={url}
          title={`Prévia de ${baseName(project)}`}
          allow="clipboard-read; clipboard-write; fullscreen"
          onLoad={aoCarregar}
        />
      </Moldura>
      {error && <div className="err small" role="alert">{error}</div>}
      {aviso && <div className="pv-note" role="status">{aviso}</div>}
      {plugin === "ausente" ? (
        <PluginSetup project={project} onReload={onReload} />
      ) : (
        <p className="pv-note">
          É o seu app, servido pelo seu próprio servidor de dev. O HMR repinta sozinho quando o agente salva um arquivo.
          {plugin === "ativo" && " Apontar manda o elemento, com arquivo e linha, para a caixa da conversa."}
        </p>
      )}
    </div>
  );
}

function origemDe(url: string): string | null {
  try {
    return new URL(url).origin;
  } catch {
    return null;
  }
}

/** Sem resposta do plugin: oferece copiá-lo para o projeto e mostra as linhas do vite.config. */
function PluginSetup({ project, onReload }: { project: Path; onReload: () => void }) {
  const [st, setSt] = useState<PreviewPlugin | null>(null);
  const [erro, setErro] = useState<string | null>(null);
  const [copiado, setCopiado] = useState(false);

  useEffect(() => {
    let vivo = true;
    api.previewPluginStatus(project).then(
      (v) => vivo && setSt(v),
      (e: unknown) => vivo && setErro(errorMessage(e)),
    );
    return () => {
      vivo = false;
    };
  }, [project]);

  const instalar = () => void api.previewPluginInstall(project).then(setSt, (e: unknown) => setErro(errorMessage(e)));
  const copiar = () =>
    st &&
    void navigator.clipboard.writeText(st.trecho).then(
      () => setCopiado(true),
      (e: unknown) => setErro(errorMessage(e)),
    );

  // Três passos numerados: copiar o plugin, ligar no vite.config, recarregar.
  // Passo feito vira "ok" e o passo atual é o único com botão de destaque.
  const copiado1 = !!st?.instalado && !!st.atualizado;
  const ligado = !!st?.ligado;
  const passo = !copiado1 ? 1 : !ligado ? 2 : 3;
  const Estado = ({ n }: { n: number }) => (
    <span className={`pv-step-n${n < passo ? " ok" : n === passo ? " on" : ""}`}>{n < passo ? <Icon name="check" size={12} /> : n}</span>
  );
  return (
    <div className="pv-setup" role="region" aria-label="Ligar o modo apontar">
      <div className="pv-setup-h">
        <b>Apontar elementos do seu app</b>
        <span>Precisa do plugin de desenvolvimento do Argus. Ele só age no <code>vite dev</code>; o build sai igual.</span>
      </div>
      {st && (
        <ol className="pv-steps">
          <li className={passo === 1 ? "on" : undefined}>
            <Estado n={1} />
            <div className="pv-step-c">
              <b>{st.instalado && !st.atualizado ? "Atualizar o plugin" : "Copiar o plugin"}</b>
              <span>
                {st.instalado && !st.atualizado
                  ? "O plugin do projeto é de outra versão do Argus."
                  : <>Grava só <code>.argus/argus-apontar.mjs</code> no projeto.</>}
              </span>
            </div>
            {passo === 1 && (
              <button type="button" className="ui-btn sm" onClick={instalar}>
                {st.instalado ? "Atualizar" : "Copiar para .argus/"}
              </button>
            )}
          </li>
          <li className={passo === 2 ? "on" : undefined}>
            <Estado n={2} />
            <div className="pv-step-c">
              <b>Ligar no {st.config ? <code>{st.config}</code> : "vite.config"}</b>
              <span>{ligado ? "O arquivo já liga o plugin." : "O Argus não edita esse arquivo: cole as duas linhas."}</span>
              {passo === 2 && (
                <div className="pv-code-box">
                  <div className="pv-code-h">
                    <span>{st.config ?? "vite.config"}</span>
                    <button type="button" className="ui-btn g sm" onClick={copiar}>
                      {copiado ? "Copiado" : "Copiar"}
                    </button>
                  </div>
                  <pre className="pv-code">{st.trecho}</pre>
                </div>
              )}
            </div>
          </li>
          <li className={passo === 3 ? "on" : undefined}>
            <Estado n={3} />
            <div className="pv-step-c">
              <b>Recarregar a prévia</b>
              <span>
                {passo === 3
                  ? "A página ainda não respondeu. Confira se o Vite reiniciou depois de salvar."
                  : "Depois de salvar, o Vite reinicia sozinho."}
              </span>
            </div>
            <button type="button" className={passo === 3 ? "ui-btn sm" : "ui-btn g sm"} disabled={passo < 2} onClick={onReload}>
              Recarregar
            </button>
          </li>
        </ol>
      )}
      {erro && <p className="err small">{erro}</p>}
    </div>
  );
}
