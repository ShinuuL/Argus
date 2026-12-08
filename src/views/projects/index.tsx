/**
 * Barra esquerda: os projetos da pasta raiz, cada um expandido nas suas
 * sessões (conversas com agentes). Busca no topo; cada sessão mostra o modelo
 * à direita e a selecionada fica num cartão. Ramos (forks do Claude) aparecem
 * com o chip "ramo"; no rodapé, "Selecionar" liga a seleção múltipla para
 * arquivar várias de uma vez e "Arquivadas" mostra o que foi guardado.
 */
import { useMemo, useState, type KeyboardEvent, type MouseEvent } from "react";
import {
  api,
  baseName,
  errorMessage,
  isTaskActive,
  samePath,
  variantOf,
  type Path,
  type Project,
  type ProjectStatus,
  type Task,
} from "@/api";
import { ContextMenu, type MenuItem } from "@/shell/ContextMenu";
import { Icon } from "@/shell/icons";
import { activeTab, useApp, useLayout, useWorkbench } from "@/store";
import { cancelTask, deleteClosedTasks, deleteTask, discardTask } from "@/views/session/actions";
import { taskTitle } from "@/views/session/events";
import { StatusDot } from "@/ui";
import { agentStateLabel, agentStateOf, agentStateTitle, type AgentStateKind } from "@/views/session/AgentState";

/** Cor do ponto de status (o neutro fica sem tom). */
const DOT_TONE: Record<AgentStateKind, "ok" | "warn" | "bad" | "info" | undefined> = {
  working: "ok",
  queued: "info",
  attention: "warn",
  failed: "bad",
  done: undefined,
  applied: undefined,
  interrupted: "warn",
  idle: undefined,
};
import { devServerMenuItems, ProjectServerButton } from "@/views/servers/devservers";
import "@/views/session/session.css";
import "./projects.css";


function onActivateKey(e: KeyboardEvent, action: () => void) {
  if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
    e.preventDefault();
    action();
  }
}

function GitInfo({ status, kinds, missing }: { status: ProjectStatus | null | undefined; kinds: string[]; missing?: boolean }) {
  if (missing)
    return (
      <span className="pj-git pj-missing" title="A pasta foi removida do disco; as sessões continuam aqui até serem excluídas">
        pasta ausente
      </span>
    );
  if (status === undefined) return <span className="pj-git">calculando…</span>;
  if (status === null) return <span className="pj-git">{kinds.join(", ") || "sem git"}</span>;
  const changed = status.changed_files.length;
  return (
    <span className="pj-git">
      <span className="ellipsis">{status.branch ?? "(detached)"}</span>
      {changed > 0 && (
        <span className="pj-changed" title={changed === 1 ? "1 arquivo alterado" : `${changed} arquivos alterados`}>
          ±{changed}
        </span>
      )}
    </span>
  );
}

/** Modelo da sessão em forma curta ("opus-4.5"); sem modelo fixo, o provedor. */
function shortModel(task: Task): string {
  const m = task.model?.trim();
  if (!m) return task.provider;
  return m.replace(/^claude-/, "").replace(/-\d{8}$/, "").replace(/(\d+)-(\d+)$/, "$1.$2");
}

/** Uma sessão e os ramos que saíram dela. */
interface SessionNode {
  task: Task;
  children: SessionNode[];
}

/**
 * Aninha as sessões pelo `fork_of`, que já existia e ninguém usava.
 *
 * "Voltar a este ponto" cria uma sessão nova com `fork_of` apontando para a
 * de origem — o banco guarda isso desde sempre (`tasks.fork_of`), a API
 * entrega e a barra até desenhava a etiqueta "ramo". Só que a lista era
 * chapada: o ramo aparecia longe do tronco, às vezes com dez conversas de
 * outros projetos no meio, e a etiqueta dizia "#41" para o usuário procurar
 * o #41 com o olho.
 *
 * Duas regras que não são óbvias:
 *
 * - **Ramo cujo pai não está à vista vira raiz.** O pai pode ter sido escondido
 *   pelo filtro de encerradas, pelo de arquivadas ou pela busca. Pendurar o
 *   filho num pai invisível sumiria com ele da lista — e sumir é pior do que
 *   aparecer sem o tronco. Aí a etiqueta "ramo" continua valendo, e é por isso
 *   que ela só é desenhada na profundidade 0.
 * - **A ordem de entrada é preservada.** `tasks` já chega ordenado; reordenar
 *   aqui mudaria a lista inteira para resolver um caso raro.
 */
function branchTree(sessions: Task[]): SessionNode[] {
  const byId = new Map<number, SessionNode>(sessions.map((t) => [t.id, { task: t, children: [] }]));
  const roots: SessionNode[] = [];
  for (const node of byId.values()) {
    const pai = node.task.fork_of != null ? byId.get(node.task.fork_of) : undefined;
    if (pai && pai !== node) pai.children.push(node);
    else roots.push(node);
  }
  return roots;
}

interface SessionRowProps {
  task: Task;
  current: boolean;
  /** Modo de seleção múltipla: o clique marca em vez de abrir. */
  picking: boolean;
  picked: boolean;
  onToggle(id: number): void;
  onMenu(e: MouseEvent, task: Task): void;
  /** Quantos ramos acima: 0 é a sessão de origem. */
  depth: number;
  /** Quantos ramos saem desta sessão; 0 esconde a seta. */
  branches: number;
  /** Os ramos estão à vista. */
  open?: boolean;
  onToggleOpen?(id: number): void;
}

function SessionRow({ task, current, picking, picked, onToggle, onMenu, depth, branches, open: aberta, onToggleOpen }: SessionRowProps) {
  const unread = useApp((s) => !!s.unread[task.id]);
  const auto = useApp((s) => s.autowork[task.id]);
  const denied = useApp((s) => s.attention[task.id]);
  const servers = useApp((s) => s.servers.filter((x) => x.owner.kind === "Session" && x.owner.id === task.id).length);
  const open = () => (picking ? onToggle(task.id) : useWorkbench.getState().openSession(task.id));
  const { kind } = variantOf(task.state);
  const closed = kind === "Applied" || kind === "Discarded";
  const estado = agentStateOf(task.state, denied);
  const cls = [
    "pj-session",
    current && "sel",
    unread && "unread",
    closed && "closed",
    picking && "picking",
    picking && picked && "picked",
    task.archived && "archived",
    depth > 0 && "branch",
    estado === "working" && "working",
  ]
    .filter(Boolean)
    .join(" ");
  const autoKind = auto ? variantOf(auto.status).kind : null;
  return (
    <div
      className={cls}
      role="treeitem"
      tabIndex={0}
      aria-current={current}
      aria-selected={picking ? picked : undefined}
      aria-level={depth + 1}
      aria-expanded={branches > 0 ? aberta : undefined}
      style={depth > 0 ? { marginLeft: 6 + depth * 12 } : undefined}
      title={`#${task.id} · ${agentStateTitle(agentStateOf(task.state, denied), task.state, denied)}${task.fork_of != null ? ` · ramo de #${task.fork_of}` : ""}${task.archived ? " · arquivada" : ""}\n${task.provider}${task.model ? ` · ${task.model}` : ""}\n${task.prompt}`}
      onClick={open}
      onKeyDown={(e) => onActivateKey(e, open)}
      onContextMenu={(e) => onMenu(e, task)}
    >
      {picking && (
        <span className={picked ? "pj-check on" : "pj-check"} aria-hidden="true">
          {picked && <Icon name="check" size={10} />}
        </span>
      )}
      {branches > 0 ? (
        <button
          type="button"
          className="pj-caret"
          aria-label={aberta ? `Recolher os ${branches} ramos` : `Mostrar os ${branches} ramos`}
          title={aberta ? "Recolher os ramos" : `${branches} ramo${branches === 1 ? "" : "s"} desta sessão`}
          onClick={(e) => {
            e.stopPropagation();
            onToggleOpen?.(task.id);
          }}
        >
          <Icon name={aberta ? "chevronDown" : "chevronRight"} size={12} />
        </button>
      ) : (
        /* Sem ramo, o lugar da seta continua reservado: senão o título de
           cada linha começa numa coluna diferente e a lista vira serrote. */
        <span className="pj-caret empty" aria-hidden="true" />
      )}
      {estado === "working" ? (
        /* A mesma esteira da conversa (`WorkingLine`), em miniatura: a sessão
           que trabalha se mexe na lateral, as outras ficam no ponto parado. */
        <span className="pj-belt" role="img" aria-label={agentStateLabel(estado)} title={agentStateLabel(estado)}>
          <svg viewBox="0 0 26 18" width="16" height="11" fill="none" aria-hidden="true">
            <path d="M2 13l4-6 4 4 4-7 4 5" />
            <path d="M2 13l4-6 4 4 4-7 4 5" />
          </svg>
        </span>
      ) : (
        <StatusDot tone={DOT_TONE[estado]} title={agentStateLabel(estado)} />
      )}
      <span className="pj-session-title ellipsis">{taskTitle(task)}</span>
      {/* A etiqueta "ramo" só aparece solta: aninhada, o recuo já diz isso. */}
      {task.fork_of != null && depth === 0 && (
        <span className="pj-tag fork" title={`Ramo da sessão #${task.fork_of}`}>
          ramo
        </span>
      )}
      {task.archived && (
        <span className="pj-tag arch" title="Sessão arquivada">
          <Icon name="archive" size={10} />
        </span>
      )}
      {auto && (
        <span
          className={autoKind === "Running" ? "pj-tag run" : "pj-tag"}
          title={`Auto-work: ${auto.done}/${auto.total} itens`}
        >
          auto
        </span>
      )}
      {servers > 0 && (
        <span className="pj-tag ok" title={servers === 1 ? "1 servidor rodando nesta sessão" : `${servers} servidores rodando nesta sessão`}>
          <Icon name="server" size={10} />
          {servers}
        </span>
      )}
      <span className="pj-provider ellipsis">{shortModel(task)}</span>
    </div>
  );
}

export default function ProjectsView() {
  const root = useApp((s) => s.root);
  const ready = useApp((s) => s.ready);
  const projects = useApp((s) => s.projects);
  const statuses = useApp((s) => s.statuses);
  const chatDir = useApp((s) => s.chatDir);
  const tasks = useApp((s) => s.tasks);
  const selected = useApp((s) => s.selected);
  const pickRoot = useApp((s) => s.pickRoot);
  const currentTask = useWorkbench((s) => {
    const kind = activeTab(s.groups.find((g) => g.id === s.activeGroup))?.kind;
    return kind?.type === "chat" ? kind.task : null;
  });

  const [query, setQuery] = useState("");
  /** Projetos recolhidos (por caminho); o padrão é expandido. */
  const [collapsed, setCollapsed] = useState<Record<Path, boolean>>({});
  const [hideClosed, setHideClosed] = useState(false);
  /** Mostrar as sessões arquivadas (padrão: ficam escondidas da lista). */
  const [showArchived, setShowArchived] = useState(false);
  /** Modo de seleção múltipla (para arquivar várias de uma vez). */
  const [picking, setPicking] = useState(false);
  const [picked, setPicked] = useState<Set<number>>(new Set());
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuItem[] } | null>(null);
  /*
   * Ramos recolhidos, por id da sessão de origem. O padrão é **aberto**: quem
   * tem ramo tem poucos, e o motivo de aninhar era justamente poder ver o
   * tronco e o ramo juntos. Guardar o que está fechado (e não o que está
   * aberto) é o que faz uma sessão nova já nascer visível.
   */
  const [foldedBranches, setFoldedBranches] = useState<Set<number>>(new Set());
  const toggleBranch = (id: number) =>
    setFoldedBranches((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      return next;
    });

  const q = query.trim().toLowerCase();
  const rows = useMemo(() => {
    // O chat geral entra como um grupo à parte, antes dos projetos.
    const listed: Project[] = chatDir ? [{ name: "Chat geral", path: chatDir, kinds: [] }, ...projects] : projects;
    return listed
      .map((p: Project) => {
        const all = tasks.filter((t) => samePath(t.project, p.path));
        const nameHit = !q || p.name.toLowerCase().includes(q);
        const sessions = all.filter((t) => {
          const kind = variantOf(t.state).kind;
          if (hideClosed && (kind === "Applied" || kind === "Discarded")) return false;
          if (!showArchived && t.archived) return false;
          return nameHit || t.prompt.toLowerCase().includes(q) || `#${t.id}` === q;
        });
        return { project: p, sessions, tree: branchTree(sessions), total: all.length, show: nameHit || sessions.length > 0 };
      })
      .filter((r) => r.show);
  }, [projects, chatDir, tasks, q, hideClosed, showArchived]);

  const allCollapsed = projects.length > 0 && projects.every((p) => collapsed[p.path]);
  const toggleAll = () =>
    setCollapsed(allCollapsed ? {} : Object.fromEntries(projects.map((p) => [p.path, true])));

  const archivedCount = useMemo(() => tasks.filter((t) => t.archived).length, [tasks]);
  const pickedTasks = tasks.filter((t) => picked.has(t.id));
  const canArchive = pickedTasks.some((t) => !t.archived);
  const canUnarchive = pickedTasks.some((t) => !!t.archived);

  const fail = (e: unknown) => useApp.getState().setError(errorMessage(e));

  /** Desenha a sessão e, se os ramos dela estiverem abertos, os ramos abaixo. */
  const renderBranches = (nodes: SessionNode[], depth: number): JSX.Element[] =>
    nodes.flatMap((n) => {
      const aberta = !foldedBranches.has(n.task.id);
      const linha = (
        <SessionRow
          key={n.task.id}
          task={n.task}
          current={n.task.id === currentTask}
          picking={picking}
          picked={picked.has(n.task.id)}
          onToggle={togglePick}
          onMenu={sessionMenu}
          depth={depth}
          branches={n.children.length}
          open={aberta}
          onToggleOpen={toggleBranch}
        />
      );
      return aberta ? [linha, ...renderBranches(n.children, depth + 1)] : [linha];
    });

  const togglePick = (id: number) =>
    setPicked((p) => {
      const next = new Set(p);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const leavePicking = () => {
    setPicking(false);
    setPicked(new Set());
  };

  /**
   * Arquiva/desarquiva as sessões marcadas. A lista é atualizada pelo
   * `refreshTasks` (o backend é a fonte da verdade); em caso de erro, a barra
   * de erro do app avisa e nada muda na tela.
   */
  const archiveIds = async (ids: number[], value: boolean) => {
    const todo = ids.filter((id) => {
      const t = tasks.find((x) => x.id === id);
      return !!t && !!t.archived !== value;
    });
    if (todo.length === 0) return;
    try {
      await api.tasksArchive(todo, value);
      setPicked(new Set());
      await useApp.getState().refreshTasks();
    } catch (e) {
      fail(e);
    }
  };

  const sessionMenu = (e: MouseEvent, task: Task) => {
    e.preventDefault();
    const active = isTaskActive(task.state);
    const kind = variantOf(task.state).kind;
    const closed = kind === "Applied" || kind === "Discarded";
    setMenu({
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: "Abrir", onSelect: () => useWorkbench.getState().openSession(task.id) },
        {
          label: "Ver diff",
          onSelect: () => {
            useWorkbench.getState().openSession(task.id);
            useLayout.getState().showChanges();
          },
        },
        { label: "Cancelar o turno", disabled: !active, separator: true, onSelect: () => void cancelTask(task.id).catch(fail) },
        {
          label: "Gerar nome curto",
          disabled: active,
          onSelect: () => {
            void api.taskRetitle(task.id).catch(fail);
          },
        },
        {
          label: "Descartar alterações…",
          danger: true,
          disabled: active || closed,
          onSelect: () =>
            void api
              .systemConfirm("Descartar alterações", `Descartar as alterações da sessão #${task.id}? Isso não pode ser desfeito.`)
              .then((ok) => (ok ? discardTask(task.id) : false))
              .catch(fail),
        },
        {
          label: task.archived ? "Desarquivar sessão" : "Arquivar sessão",
          onSelect: () => void archiveIds([task.id], !task.archived),
        },
        {
          label: "Excluir sessão…",
          danger: true,
          separator: true,
          onSelect: () => void deleteTask(task).catch(fail),
        },
      ],
    });
  };

  const projectMenu = (e: MouseEvent, p: Project) => {
    e.preventDefault();
    const closedCount = tasks.filter(
      (t) => samePath(t.project, p.path) && ["Applied", "Discarded"].includes(variantOf(t.state).kind),
    ).length;
    setMenu({
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: "Nova conversa", disabled: !!p.missing, onSelect: () => newChat(p.path) },
        {
          label: closedCount > 0 ? `Excluir encerradas (${closedCount})…` : "Excluir encerradas",
          danger: true,
          separator: true,
          disabled: closedCount === 0,
          onSelect: () => void deleteClosedTasks(p.path).catch(fail),
        },
        ...(p.missing ? [] : devServerMenuItems(p.path)),
      ],
    });
  };

  const [refreshing, setRefreshing] = useState(false);
  const refresh = () => {
    setRefreshing(true);
    void useApp
      .getState()
      .refreshRoot()
      .finally(() => setRefreshing(false));
  };

  const newChat = (project: Path) => {
    useApp.getState().select(project);
    useWorkbench.getState().openNewChat(project);
  };

  return (
    <aside
      className="pj side"
      aria-label="Sessões por projeto"
      onKeyDown={(e) => {
        // Esc sai da seleção em lote (com o menu aberto, o menu fecha primeiro).
        if (e.key === "Escape" && picking && !menu) {
          e.stopPropagation();
          leavePicking();
        }
      }}
    >
      <div className="pj-search">
        <Icon name="search" size={12} />
        <input
          placeholder="Filtrar sessões…"
          aria-label="Buscar projeto ou sessão"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        {query ? (
          <button className="pj-ibtn" title="Limpar a busca" aria-label="Limpar a busca" onClick={() => setQuery("")}>
            <Icon name="close" size={12} />
          </button>
        ) : (
          <>
            <button
              className="pj-ibtn"
              aria-pressed={hideClosed}
              title={hideClosed ? "Mostrar também as sessões encerradas" : "Ocultar as sessões encerradas (aplicadas e descartadas)"}
              aria-label="Filtrar sessões encerradas"
              onClick={() => setHideClosed((v) => !v)}
            >
              <Icon name="filter" size={13} />
            </button>
            <button
              className="pj-ibtn"
              title="Atualizar a lista de projetos, branches e alterados"
              aria-label="Atualizar projetos"
              disabled={!root || refreshing}
              onClick={refresh}
            >
              <Icon name="refresh" size={13} className={refreshing ? "pj-spin" : undefined} />
            </button>
            <button className="pj-ibtn" title="Abrir pasta raiz" aria-label="Abrir pasta raiz" onClick={() => void pickRoot()}>
              <Icon name="folderOpen" size={13} />
            </button>
            <button
              className="pj-ibtn"
              title={allCollapsed ? "Expandir todos os projetos" : "Recolher todos os projetos"}
              aria-label={allCollapsed ? "Expandir tudo" : "Recolher tudo"}
              onClick={toggleAll}
            >
              <Icon name="collapse" size={13} />
            </button>
          </>
        )}
      </div>

      <div className="pj-list" role="tree">
        {!root && ready && (
          <div className="pj-empty">
            {/* O botão "Abrir pasta raiz" fica só no centro (e no ícone de pasta acima): aqui, só o texto. */}
            <p>Nenhuma pasta raiz aberta. Os projetos dela aparecem aqui.</p>
            {tasks.length > 0 && (
              <p className="pj-empty-note">
                {tasks.length} {tasks.length === 1 ? "sessão anterior continua" : "sessões anteriores continuam"} na paleta (Ctrl+K).
              </p>
            )}
          </div>
        )}
        {root && projects.length === 0 && <div className="pj-empty">Nenhum projeto encontrado nesta pasta.</div>}
        {root && projects.length > 0 && rows.length === 0 && (
          <div className="pj-empty">
            {q
              ? `Nada encontrado para “${query}”.`
              : showArchived
                ? "Nenhuma sessão arquivada."
                : "Nenhuma sessão neste filtro."}
          </div>
        )}
        {rows.map(({ project: p, sessions, tree, total }) => {
          const open = q ? true : !collapsed[p.path];
          const isSel = samePath(p.path, selected);
          const isChat = samePath(p.path, chatDir);
          const toggle = () => {
            useApp.getState().select(p.path);
            if (open && !isSel) return;
            setCollapsed((c) => ({ ...c, [p.path]: open }));
          };
          return (
            <div key={p.path} className="pj-group">
              <h4
                className={["pj-project", isSel && "sel", p.missing && "missing"].filter(Boolean).join(" ")}
                role="treeitem"
                aria-expanded={open}
                tabIndex={0}
                title={isChat ? "Conversas fora de projeto: lê o computador inteiro e, no Claude, grava só na pasta pessoal" : p.missing ? `${p.path}
(pasta ausente)` : p.path}
                onClick={toggle}
                onContextMenu={isChat ? undefined : (e) => projectMenu(e, p)}
                onKeyDown={(e) => onActivateKey(e, toggle)}
              >
                <span className="pj-name ellipsis">{p.name || baseName(p.path)}</span>
                {!isChat && <GitInfo status={statuses[p.path]} kinds={p.kinds} missing={p.missing} />}
                {!p.missing && !isChat && <ProjectServerButton project={p.path} />}
                {!p.missing && (
                  <button
                    className="pj-ibtn pj-add"
                    title={`Nova conversa em ${p.name}`}
                    aria-label={`Nova conversa em ${p.name}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      newChat(p.path);
                    }}
                  >
                    <Icon name="plus" size={13} />
                  </button>
                )}
              </h4>
              {open && (
                <div className="pj-sessions" role="group">
                  {renderBranches(tree, 0)}
                  {/* Projeto sem nenhuma sessão: só o cabeçalho (o "+" dele começa uma conversa). */}
                  {sessions.length === 0 && total > 0 && !p.missing && (
                    <button className="pj-none" onClick={() => newChat(p.path)}>
                      {total > 0 ? "Nenhuma sessão neste filtro" : "Nenhuma sessão · começar uma conversa"}
                    </button>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
      {(root && projects.length > 0) || picking ? (
        <div className="pj-foot" role="toolbar" aria-label={picking ? "Seleção de sessões" : "Filtros da lista"}>
          {/* `key` nos botões: ao trocar de modo o React não reaproveita o nó e não
              herda o `data-tip` que o Tooltips deixou em "Arquivadas". */}
          {picking ? (
            <>
              <span className="pj-foot-count">{picked.size === 1 ? "1 marcada" : `${picked.size} marcadas`}</span>
              <button key="pick-archive" className="pj-foot-btn" disabled={!canArchive} onClick={() => void archiveIds([...picked], true)}>
                Arquivar
              </button>
              <button key="pick-unarchive" className="pj-foot-btn" disabled={!canUnarchive} onClick={() => void archiveIds([...picked], false)}>
                Desarquivar
              </button>
              <button key="pick-cancel" className="pj-foot-btn ghost" onClick={leavePicking}>
                Cancelar
              </button>
            </>
          ) : (
            <>
              <button
                key="filter-select"
                className="pj-foot-btn"
                title="Selecionar várias sessões e arquivar de uma vez"
                onClick={() => setPicking(true)}
              >
                <Icon name="listChecks" size={12} />
                Selecionar
              </button>
              <button
                key="filter-archived"
                className="pj-foot-btn"
                aria-pressed={showArchived}
                title={showArchived ? "Voltar às sessões ativas" : "Mostrar as sessões arquivadas"}
                onClick={() => setShowArchived((v) => !v)}
              >
                <Icon name="archive" size={12} />
                Arquivadas{archivedCount > 0 ? ` (${archivedCount})` : ""}
              </button>
            </>
          )}
        </div>
      ) : null}
      {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => setMenu(null)} />}
    </aside>
  );
}
