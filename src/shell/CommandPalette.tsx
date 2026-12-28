/**
 * Paleta de comandos (Ctrl+K), tela 04 do mockup: busca em sessões, projetos,
 * arquivos alterados, servidores/portas, ações e telas, em grupos. Setas
 * navegam, Enter abre, Tab troca o filtro por tipo, Esc fecha.
 */
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { baseName, buscaConteudo, isTaskActive, samePath } from "@/api";
import type { ConteudoHit } from "@/api";
import { requestNewTask } from "@/areas/tasks/intent";
import { AREAS, PAGES, tabTitle, useApp, useEditorSettings, useLayout, useWorkbench, type Area } from "@/store";
import { taskTitle } from "@/views/session/events";
import { ErrorBoundary } from "./ErrorBoundary";
import { Icon, type IconName } from "./icons";
import { areaIcon } from "./NavRail";
import "./CommandPalette.css";

type Group = "Abas abertas" | "Sessões" | "Projetos" | "Arquivos" | "Portas" | "Ações" | "Abrir como aba" | "Ir para" | "Ajuda" | "Conteúdo";
const GROUPS: Group[] = ["Abas abertas", "Portas", "Sessões", "Projetos", "Arquivos", "Ações", "Abrir como aba", "Ir para", "Ajuda", "Conteúdo"];

interface Cmd {
  id: string;
  group: Group;
  label: string;
  /** Texto extra usado só na busca. */
  keys?: string;
  lead?: ReactNode;
  meta?: ReactNode;
  run(): void;
  /** Pergunta de ajuda: mostra os passos e o botão que abre a tela. */
  help?: AjudaHelp;
}

/** Pergunta de ajuda: passos curtos, conteúdo local, sem IA. */
interface AjudaHelp {
  id: string;
  question: string;
  keys: string;
  steps: string[];
  alvo: string;
  open(): void;
}

/** Ícone padrão de cada grupo (itens sem `lead` próprio). */
const GROUP_ICON: Record<string, IconName> = {
  Sessões: "chat",
  Projetos: "folder",
  Arquivos: "file",
  Ações: "plus",
  "Abrir como aba": "plus",
  "Ir para": "gear",
  Ajuda: "listChecks",
};

/** O que cada grupo de comandos usa dos stores. */
interface Ctx {
  layout: ReturnType<typeof useLayout.getState>;
  wb: ReturnType<typeof useWorkbench.getState>;
  app: ReturnType<typeof useApp.getState>;
  go: (a: Area) => () => void;
}

function abasAbertas({ layout, wb, app }: Ctx, list: Cmd[]) {
  // Abas abertas em todos os grupos do editor (inclusive o espelhamento do celular).
  wb.groups.forEach((g, gi) => {
    for (const t of g.tabs) {
      const k = t.kind;
      const task = k.type === "chat" && k.task != null ? app.tasks.find((x) => x.id === k.task) : undefined;
      const title = task ? taskTitle(task, 60) : tabTitle(t.kind);
      const on = gi === wb.groups.findIndex((x) => x.id === wb.activeGroup) && g.active === t.id;
      list.push({
        id: `tab-${g.id}-${t.id}`,
        group: "Abas abertas",
        label: title,
        keys: `aba ${t.kind.type}`,
        lead: <Icon name={t.kind.type === "mirror" ? "phone" : t.kind.type === "chat" ? "chat" : t.kind.type === "terminal" ? "terminal" : "file"} size={14} className="pal-ic" />,
        meta: on ? <span className="pal-meta">atual</span> : wb.groups.length > 1 ? <span className="pal-meta">grupo {gi + 1}</span> : undefined,
        run: () => (layout.setArea("chat"), wb.activate(g.id, t.id)),
      });
    }
  });
}

/** Servidores em escuta. */
function portas({ layout, app }: Ctx, list: Cmd[]) {
  for (const s of app.servers) {
    list.push({
      id: `port-${s.pid}-${s.port}`,
      group: "Portas",
      label: `${s.name}${s.cwd ? ` · ${baseName(s.cwd)}` : ""}`,
      keys: `porta ${s.port} ${s.cmdline}`,
      lead: <span className="ui-mono">:{s.port}</span>,
      meta: <span className="ui-chip ok">em uso</span>,
      run: () => layout.openServersPanel(),
    });
  }
}

/** Conversas, da mais nova para a mais antiga. */
function sessoes({ wb, app }: Ctx, list: Cmd[]) {
  for (const t of [...app.tasks].sort((a, b) => b.id - a.id)) {
    list.push({
      id: `ses-${t.id}`,
      group: "Sessões",
      label: `#${t.id} ${taskTitle(t, 60)}`,
      keys: `sessao ${baseName(t.project)}`,
      meta: (
        <span className="pal-meta">
          {isTaskActive(t.state) ? "rodando" : baseName(t.project)}
          {!app.projects.some((p) => samePath(p.path, t.project)) && " · fora da raiz"}
        </span>
      ),
      run: () => wb.openSession(t.id),
    });
  }
}

/** Projetos da raiz e os arquivos alterados de cada um. */
function projetos({ layout, wb, app }: Ctx, list: Cmd[]) {
  for (const p of app.projects) {
    const st = app.statuses[p.path];
    list.push({
      id: `proj-${p.path}`,
      group: "Projetos",
      label: p.name,
      keys: `projeto ${p.path}`,
      meta: <span className="pal-meta">{st?.branch ?? p.kinds.join(" · ")}</span>,
      run: () => {
        app.select(p.path);
        wb.openNewChat(p.path);
      },
    });
    for (const [rel] of st?.changed_files ?? []) {
      list.push({
        id: `file-${p.path}-${rel}`,
        group: "Arquivos",
        label: rel,
        keys: `arquivo ${p.name}`,
        meta: <span className="pal-meta">{p.name} · alterado</span>,
        run: () => {
          layout.setArea("chat");
          wb.openFile(`${p.path.replace(/[\\/]$/, "")}/${rel}`);
        },
      });
    }
  }
}

/** Ações soltas. */
function acoes({ layout, wb, app, go }: Ctx, list: Cmd[]) {
  list.push(
    { id: "new-chat", group: "Ações", lead: <Icon name="chat" size={14} className="pal-ic" />, label: "Nova conversa", meta: <span className="kbd">Ctrl N</span>, run: () => wb.openNewChat(app.selected) },
    {
      id: "editor-settings",
      group: "Ações",
      lead: <Icon name="sliders" size={14} className="pal-ic" />,
      label: "Configurações do editor",
      meta: <span className="kbd">Ctrl ,</span>,
      keys: "settings preferencias fonte salvar automaticamente formatar tabulacao",
      run: () => useEditorSettings.getState().openDialog(app.selected),
    },
    { id: "open-folder", group: "Ações", lead: <Icon name="folderOpen" size={14} className="pal-ic" />, label: "Abrir pasta", run: () => void app.pickRoot() },
    { id: "refresh", group: "Ações", lead: <Icon name="refresh" size={14} className="pal-ic" />, label: "Atualizar projetos", run: () => void app.refreshRoot() },
    { id: "inspector", group: "Ações", lead: <Icon name="sidebarRight" size={14} className="pal-ic" />, label: "Alternar o inspetor", meta: <span className="kbd">Ctrl .</span>, run: () => (layout.setArea("chat"), layout.toggleInspector()) },
    { id: "changes", group: "Ações", lead: <Icon name="diff" size={14} className="pal-ic" />, label: "Ver alterações da sessão", run: () => layout.showChanges() },
    { id: "agents", group: "Ações", lead: <Icon name="bot" size={14} className="pal-ic" />, label: "Ver agentes em tela cheia", run: go("agents") },
    {
      id: "new-schedule",
      group: "Ações",
      label: "Nova rotina",
      keys: "agendar agendamento lembrete cron recorrente tarefa agendada rotinas",
      run: () => (layout.setArea("tasks"), requestNewTask()),
    },
    { id: "foco", group: "Ações", label: layout.foco ? "Sair do Modo Foco" : "Modo Foco", meta: <span className="kbd">Ctrl Shift F</span>, keys: "foco concentracao uma conversa sem barra lateral", run: () => layout.toggleFoco() },
    { id: "rail-wide", group: "Ações", label: layout.railWide ? "Barra lateral só com ícones" : "Barra lateral com nomes", keys: "barra lateral estreita larga recolher expandir", run: () => layout.toggleRailWide() },
    { id: "mirror", group: "Ações", lead: <Icon name="phone" size={14} className="pal-ic" />, label: "Espelhar celular como aba", keys: "celular espelhamento screen mirror android", run: () => wb.openMirror() },
  );
}

/** Telas e extras que abrem como aba. */
function abrirComoAba({ layout, wb }: Ctx, list: Cmd[]) {
  // Quase todas as telas podem virar aba. "chat" já é aba por padrão; o
  // terminal reaproveita a aba de terminal existente (com processo próprio).
  for (const a of AREAS) {
    if (a.id === "chat") continue;
    const A = areaIcon(a.id);
    const lead = A ? <A size={14} className="pal-ic" aria-hidden="true" /> : undefined;
    list.push({
      id: `tabarea-${a.id}`,
      group: "Abrir como aba",
      label: a.label,
      keys: `${a.label} tela area aba`,
      lead,
      run: () => wb.openAreaTab(a.id),
    });
  }
  // Extras que não são áreas do rail. `openPageTab` não navega em tela cheia.
  for (const p of PAGES.filter((p) => ["deps", "builds", "connections", "remote"].includes(p.id))) {
    list.push({
      id: `tabpage-${p.id}`,
      group: "Abrir como aba",
      label: p.label,
      keys: `${p.title} aba`,
      meta: <span className="pal-meta">extras</span>,
      run: () => wb.openPageTab(p.id),
    });
  }
  list.push({
    id: "tabpage-melhorias",
    group: "Abrir como aba",
    label: "Melhorias",
    keys: "melhorias editor pedido prints imagens formatar ia exportar importar html aba",
    lead: <Icon name="pencil" size={14} className="pal-ic" />,
    run: () => (layout.setArea("chat"), wb.openPageTab("melhorias")),
  });
  list.push({
    id: "tabpage-preview",
    group: "Abrir como aba",
    label: "Prévia",
    keys: "previa preview app mockup celular emular mobile tela responsiva aba",
    lead: <Icon name="eye" size={14} className="pal-ic" />,
    run: () => (layout.setArea("chat"), wb.openPageTab("preview")),
  });
  list.push({
    id: "tabarea-dashboard",
    group: "Abrir como aba",
    label: "Painel",
    lead: <Icon name="grid" size={14} className="pal-ic" />,
    run: () => wb.openDashboard(),
  });
}

/** Navegação: áreas, Configurações e extras. */
function irPara({ layout, wb, go }: Ctx, list: Cmd[]) {
  for (const a of AREAS) {
    const I = areaIcon(a.id);
    list.push({ id: `area-${a.id}`, group: "Ir para", label: a.label, keys: "tela area", lead: I ? <I size={14} className="pal-ic" aria-hidden="true" /> : undefined, run: go(a.id) });
  }
  for (const s of [
    ["theme", "Tema"],
    ["agents", "Política de agentes"],
    ["providers", "Provedores"],
    ["project", "Projeto"],
  ] as const) {
    list.push({ id: `set-${s[0]}`, group: "Ir para", label: `Configurações › ${s[1]}`, run: () => wb.openSettings(s[0]) });
  }
  for (const p of PAGES.filter((p) => p.id === "builds" || p.id === "deps" || p.id === "remote")) {
    list.push({ id: `page-${p.id}`, group: "Ir para", label: p.label, keys: p.title, meta: <span className="pal-meta">extras</span>, run: () => (layout.setArea("chat"), wb.openPage(p.id)) });
  }
  list.push(
    { id: "x-autowork", group: "Ir para", label: "Autowork", keys: "auto work", meta: <span className="pal-meta">extras · na conversa</span>, run: () => (layout.setArea("chat"), layout.openRight("agents")) },
    { id: "x-player", group: "Ir para", label: "Player", keys: "musica", meta: <span className="pal-meta">extras · barra de status</span>, run: () => undefined },
    { id: "x-pet", group: "Ir para", label: "Pet", meta: <span className="pal-meta">extras · barra de status</span>, run: () => undefined },
  );
}

/** Perguntas de ajuda: conteúdo local, sem IA. */
function ajuda(ctx: Ctx, list: Cmd[]) {
  const layout = ctx.layout;
  const itens: AjudaHelp[] = [
    {
      id: "nova-rotina",
      question: "Como criar uma rotina",
      keys: "criar rotina nova agenda",
      steps: [
        "Abra a área Rotinas.",
        "Clique em \"Nova rotina\".",
        "Preencha o nome, o tipo e a agenda.",
      ],
      alvo: "Rotinas",
      open: () => (layout.setArea("tasks"), requestNewTask()),
    },
    {
      id: "foco",
      question: "Como entrar e sair do Modo Foco",
      keys: "foco modo conversa",
      steps: [
        "Pressione Ctrl+Shift+F.",
        "Só a conversa aberta aparece, sem barra lateral nem inspetor.",
        "Pressione de novo para sair: abas, terminais e rascunho ficam preservados.",
      ],
      alvo: "Modo Foco",
      open: () => layout.toggleFoco(),
    },
    {
      id: "railra",
      question: "Como alternar a barra lateral",
      keys: "barra lateral nomes ícones",
      steps: [
        "O clique na seta alterna entre 200 px com nomes e 48 px só ícones.",
        "A preferência fica salva ao fechar e reabrir o app.",
      ],
      alvo: "Barra lateral",
      open: () => layout.toggleRailWide(),
    },
  ];
  for (const a of itens) {
    list.push({ id: `ajuda-${a.id}`, group: "Ajuda", label: a.question, keys: a.keys, run: () => {}, help: a });
  }
}

function commands(conteudo: ConteudoHit[] | null): Cmd[] {
  const layout = useLayout.getState();
  const ctx: Ctx = { layout, wb: useWorkbench.getState(), app: useApp.getState(), go: (a: Area) => () => layout.setArea(a) };
  const list: Cmd[] = [];
  for (const montar of [abasAbertas, portas, sessoes, projetos, acoes, abrirComoAba, irPara, ajuda]) montar(ctx, list);
  // Resultados do índice de conteúdo (FTS5): pedido ou resposta de uma conversa.
  if (conteudo) {
    // Pedido, resposta e mensagens da mesma conversa casam juntos: um item só.
    const vistas = new Set<number>();
    for (const h of conteudo) {
      if (vistas.has(h.tarefa)) continue;
      vistas.add(h.tarefa);
      const t = ctx.app.tasks.find((x) => x.id === h.tarefa);
      list.push({
        id: `conteudo-${h.tarefa}`,
        group: "Conteúdo",
        label: `${t ? taskTitle(t, 40) : `#${h.tarefa}`} · ${h.texto.replace(/\s+/g, " ").slice(0, 60)}`,
        keys: h.projeto,
        meta: <span className="pal-meta">{h.projeto}</span>,
        run: () => ctx.wb.openSession(h.tarefa),
      });
    }
  }
  return list;
}

const norm = (s: string) => s.normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase();
const LIMIT = 8;

export function CommandPalette() {
  const open = useLayout((s) => s.paletteOpen);
  if (!open) return null;
  return (
    <ErrorBoundary>
      <Palette />
    </ErrorBoundary>
  );
}

type Grupo = { g: Group; items: Cmd[] };

/** Quantos itens de um grupo cabem: sem busca, só os grupos de navegação vêm inteiros. */
function teto(g: Group, filtrando: boolean, filter: Group | null): number {
  if (filtrando) return filter ? 50 : LIMIT * 2;
  return g === "Ir para" || g === "Ações" || g === "Abrir como aba" ? 40 : 4;
}

/** Comandos que casam com todas as palavras da busca, por grupo. */
function filtrar(all: Cmd[], q: string, filter: Group | null): Grupo[] {
  const words = norm(q.trim()).split(/\s+/).filter(Boolean);
  const hit = (c: Cmd) => {
    const hay = norm(`${c.group} ${c.label} ${c.keys ?? ""}`);
    return words.every((w) => hay.includes(w));
  };
  const filtrando = !!filter || words.length > 0;
  return GROUPS.filter((g) => !filter || g === filter)
    .map((g) => ({ g, items: all.filter((c) => c.group === g && hit(c)).slice(0, teto(g, filtrando, filter)) }))
    .filter((x) => x.items.length > 0);
}

function Palette() {
  const [q, setQ] = useState("");
  const [filter, setFilter] = useState<Group | null>(null);
  const [sel, setSel] = useState(0);
  const [detalhe, setDetalhe] = useState<AjudaHelp | null>(null);
  const [conteudo, setConteudo] = useState<ConteudoHit[] | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const close = () => useLayout.getState().closePalette();

  // Conteúdo das conversas (índice FTS5): busca quando há texto, com uma
  // pequena pausa para não chamar a cada tecla.
  useEffect(() => {
    if (!q.trim()) {
      setConteudo(null);
      return;
    }
    const t = setTimeout(() => {
      let vivo = true;
      buscaConteudo(q.trim()).then(
        (r) => vivo && setConteudo(r),
        () => vivo && setConteudo(null),
      );
      return () => {
        vivo = false;
      };
    }, 300);
    return () => clearTimeout(t);
  }, [q]);
  const all = useMemo(() => commands(conteudo), [conteudo]);
  const groups = useMemo(() => filtrar(all, q, filter), [all, q, filter]);
  const flat = groups.flatMap((x) => x.items);

  useEffect(() => {
    input.current?.focus();
  }, []);
  useEffect(() => {
    setSel(0);
  }, [q, filter]);
  // A pergunta de ajuda acompanha a opção destacada; clicar nela mostra os
  // passos sem fechar a paleta.
  useEffect(() => {
    const c = flat[sel];
    setDetalhe(c && c.help ? c.help : null);
  }, [sel, flat]);

  const run = (c: Cmd | undefined) => {
    if (!c) return;
    if (c.help) {
      setDetalhe(c.help);
      return;
    }
    close();
    c.run();
  };
  const cycle = (dir: 1 | -1) => {
    const opts: (Group | null)[] = [null, ...GROUPS];
    setFilter((f) => opts[(opts.indexOf(f) + dir + opts.length) % opts.length]);
  };
  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Escape") close();
    else if (e.key === "ArrowDown") (e.preventDefault(), setSel((s) => Math.min(s + 1, flat.length - 1)));
    else if (e.key === "ArrowUp") (e.preventDefault(), setSel((s) => Math.max(s - 1, 0)));
    else if (e.key === "Enter") (e.preventDefault(), run(flat[sel]));
    else if (e.key === "Tab") (e.preventDefault(), cycle(e.shiftKey ? -1 : 1));
    else if (e.key === "Backspace" && !q && filter) setFilter(null);
  };

  const activeId = flat[sel] ? `pal-opt-${flat[sel].id}` : undefined;
  return (
    <div className="pal-scrim" onMouseDown={close}>
      <div className="pal" role="dialog" aria-modal="true" aria-label="Paleta de comandos" onMouseDown={(e) => e.stopPropagation()}>
        <div className="pal-top">
          {filter && <span className="ui-chip info">{filter}</span>}
          <input
            ref={input}
            className="pal-input"
            placeholder="Buscar ou executar…"
            role="combobox"
            aria-expanded="true"
            aria-autocomplete="list"
            aria-label="Buscar comando"
            aria-controls="pal-listbox"
            aria-activedescendant={activeId}
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={onKeyDown}
          />
        </div>
        <ListaComandos groups={groups} empty={flat.length === 0} sel={sel} setSel={setSel} onRun={run} />
        {detalhe && (
          <div className="pal-help">
            <div className="pal-help-q">{detalhe.question}</div>
            <div className="pal-help-alvo">Tela: {detalhe.alvo}</div>
            <ol className="pal-help-steps">
              {detalhe.steps.map((st, i) => (
                <li key={i}>{st}</li>
              ))}
            </ol>
            <button className="ui-btn" onClick={() => { detalhe.open(); close(); }}>
              Abrir {detalhe.alvo}
            </button>
          </div>
        )}
        <div className="pal-foot">
          <span>↑↓ navegar</span>
          <span>Enter abrir</span>
          <span>Tab filtrar por tipo</span>
          <span>Esc fechar</span>
        </div>
      </div>
    </div>
  );
}

/** Os grupos com seus comandos; `sel` é o índice na lista achatada. */
function ListaComandos({
  groups,
  empty,
  sel,
  setSel,
  onRun,
}: {
  groups: Grupo[];
  empty: boolean;
  sel: number;
  setSel: (n: number) => void;
  onRun: (c: Cmd) => void;
}) {
  const listRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    listRef.current?.querySelector(".pal-it.on")?.scrollIntoView({ block: "nearest" });
  }, [sel]);
  let i = -1;
  return (
    <div className="pal-list" id="pal-listbox" role="listbox" aria-label="Comandos" ref={listRef}>
      {empty && <div className="ui-empty">Nada encontrado.</div>}
      {groups.map(({ g, items }) => (
        <div key={g} role="group" aria-label={g}>
          <h4 className="pal-h">{g}</h4>
          {items.map((c) => {
            i += 1;
            const n = i;
            return (
              <button
                key={c.id}
                id={`pal-opt-${c.id}`}
                role="option"
                aria-selected={n === sel}
                className={n === sel ? "pal-it on" : "pal-it"}
                onMouseMove={() => n !== sel && setSel(n)}
                onClick={() => onRun(c)}
              >
                {c.lead ?? <Icon name={GROUP_ICON[c.group] ?? "chevronRight"} size={14} className="pal-ic" />}
                <span className="grow">{c.label}</span>
                {n === sel && !c.meta ? <span className="kbd">Enter</span> : c.meta}
              </button>
            );
          })}
        </div>
      ))}
    </div>
  );
}
