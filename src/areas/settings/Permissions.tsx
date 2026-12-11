/**
 * Permissões dos agentes como tabela de ações (tela 12). A política unificada ainda
 * não existe no backend: as linhas mapeiam o que existe hoje (modo Auto/Restrito,
 * git local/remoto, MCP do celular); o resto aparece desabilitado com "em breve".
 */
import { useCallback, useEffect, useState, type ReactNode } from "react";
import { api, errorMessage, samePath, type AuditRecord, type Path, type PermissionMode, type PermissionsInfo, type Project, type WorkMode, type WorkModeInfo } from "@/api";
import { useApp } from "@/store";
import { Btn, Chip, POLICY_OPTIONS, Seg, type PolicyValue, type SegOption, AreaStatus } from "@/ui";
import { AllowedCommands } from "@/views/servers";
import { Select } from "@/shell/Select";
import { PageBody } from "./PageBody";

type Row = {
  id: string;
  label: string;
  /** null = sem suporte no backend (linha desabilitada). */
  value: PolicyValue | null;
  options?: SegOption<PolicyValue>[];
  onChange?: (v: PolicyValue) => void;
  /** Valor herdado do padrão (sem escolha própria neste escopo). */
  inherited?: boolean;
  onReset?: () => void;
  note: ReactNode;
};

const TWO = POLICY_OPTIONS.filter((o) => o.value !== "ask");

function useData(project: Path | null) {
  const [perms, setPerms] = useState<PermissionsInfo | null>(null);
  const [mode, setMode] = useState<WorkModeInfo | null>(null);
  const [mcp, setMcp] = useState<boolean | null>(null);
  const [allowed, setAllowed] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  const load = useCallback(async () => {
    try {
      const [p, m] = await Promise.all([api.permissionsGet(project), api.workmodeGet(project)]);
      setPerms(p);
      setMode(m);
      setAllowed(project ? await api.allowedCommandsGet(project) : []);
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
    }
    api.devicesStatus().then((s) => setMcp(s.agentsMcp), () => setMcp(null));
  }, [project]);
  useEffect(() => {
    void load();
  }, [load]);
  const run = async (...actions: Promise<unknown>[]) => {
    try {
      await Promise.all(actions);
    } catch (e) {
      setError(errorMessage(e));
    }
    await load();
  };
  return { perms, mode, mcp, allowed, error, run };
}

const MODES: { id: string; label: string; hint: string; mode: PermissionMode; local: boolean; remote: boolean }[] = [
  { id: "leitura", label: "Leitura", hint: "Restrito, sem git local nem remoto", mode: "restricted", local: false, remote: false },
  { id: "interativo", label: "Interativo", hint: "Auto, git local ligado, sem push", mode: "auto", local: true, remote: false },
  { id: "total", label: "Total", hint: "Auto, git local e remoto ligados", mode: "auto", local: true, remote: true },
];

type Escopo = {
  project: Path | null;
  perms: PermissionsInfo | null;
  mode: WorkModeInfo | null;
  run: (...actions: Promise<unknown>[]) => Promise<void>;
};

/** Valores efetivos do escopo: o do projeto quando houver, senão o global, senão o padrão do Argus. */
function efetivos(project: Path | null, perms: PermissionsInfo | null, mode: WorkModeInfo | null) {
  const own = <T,>(proj: T | null | undefined, glob: T | null | undefined) => (project ? (proj ?? glob) : glob);
  const permMode: PermissionMode = own(perms?.project_mode, perms?.global_mode) ?? "auto";
  const workMode: WorkMode = (project ? mode?.project : null) ?? mode?.global ?? "Isolated";
  const localOn = own(perms?.project_local, perms?.global_local) ?? workMode === "Isolated";
  const remoteOn = own(perms?.project_remote, perms?.global_remote) ?? false;
  const buildOn = own(perms?.project_build, perms?.global_build) ?? true;
  return { permMode, workMode, localOn, remoteOn, buildOn };
}

export default function PermissionsPage() {
  const projects = useApp((s) => s.projects);
  const selected = useApp((s) => s.selected);
  const [scope, setScope] = useState<Path | "global">(() => selected ?? "global");
  const projectObj = scope === "global" ? null : (projects.find((p) => samePath(p.path, scope)) ?? null);
  const project = projectObj?.path ?? null;
  const { perms, mode, mcp, allowed, error, run } = useData(project);
  const [editCmds, setEditCmds] = useState(false);
  const ef = efetivos(project, perms, mode);
  const rows = linhas({ project, perms, mode, run }, ef, mcp, allowed, () => setEditCmds((v) => !v));

  return (
    <>
      <div className="ui-area-main sa-main">
        <PageBody
          title="Permissões dos agentes"
          lead="O que um agente pode fazer sem te perguntar. Vale para Claude, Codex e o MCP do celular."
          right={<ScopeTabs projects={projects} projectObj={projectObj} project={project} scope={scope} setScope={setScope} />}
        >
          {error && (
            <div className="err small" role="alert">
              {error}
            </div>
          )}
          <PermTable rows={rows} project={project} />
          {project && editCmds && (
            <div className="ui-card sa-card">
              <AllowedCommands key={project} project={project} />
            </div>
          )}
          <PresetsCard project={project} run={run} ef={ef} />
          <WorkModeCard project={project} mode={mode} run={run} />
        </PageBody>
        <AreaStatus>
          <span>salvo automaticamente</span>
          <span className="sa-grow" />
          <span>{project ? projectObj?.name : "padrão global"}</span>
        </AreaStatus>
      </div>
      <aside className="sa-panel" aria-label="Últimas decisões">
        <div className="sa-panel-h">
          <b>Últimas decisões</b>
          <div className="ui-mut ui-sm">ferramentas negadas na trilha de auditoria</div>
        </div>
        <RecentDenials project={project} />
      </aside>
    </>
  );
}

/** As linhas da tabela: o que existe no backend vira regra editável; o resto fica "em breve". */
function linhas(
  { project, perms, run }: Escopo,
  { permMode, workMode, localOn, remoteOn, buildOn }: ReturnType<typeof efetivos>,
  mcp: boolean | null,
  allowed: string[],
  toggleCmds: () => void,
): Row[] {
  const setOnOff = (level: "local" | "remote" | "build") => (v: PolicyValue) => void run(api.permissionsSet(project, level, v === "allow"));
  const inherit = (projVal: unknown) => (project ? projVal == null : false);
  return [
    { id: "read", label: "Ler arquivos do projeto", value: null, note: "Hoje o agente sempre pode ler." },
    { id: "edit", label: "Editar arquivos", value: null, note: workMode === "Isolated" ? "Modo Isolado: edita uma cópia e você aplica depois." : "Modo Direto: edita a pasta do projeto." },
    {
      id: "exec",
      label: "Executar comandos",
      value: perms ? (permMode === "auto" ? "allow" : "deny") : null,
      options: TWO,
      onChange: (v) => void run(api.permissionModeSet(project, v === "allow" ? "auto" : "restricted")),
      inherited: inherit(perms?.project_mode),
      onReset: () => void run(api.permissionModeSet(project, null)),
      note:
        permMode === "auto" ? (
          <span className="ui-mut">só os nocivos são bloqueados (formatar disco, push forçado, reset --hard…)</span>
        ) : (
          <span className="sa-chips">
            {(project ? allowed : (perms?.defaults.git_read ?? []).slice(0, 3)).map((c) => (
              <Chip key={c}>{c.replace(/:\*$/, " *")}</Chip>
            ))}
            {project ? (
              <button type="button" className="sa-link" onClick={toggleCmds}>
                {allowed.length ? "editar" : "liberar comandos…"}
              </button>
            ) : (
              <span className="ui-mut">e a lista padrão de inspeção</span>
            )}
          </span>
        ),
    },
    {
      id: "build",
      label: "Compilar e testar (build, testes, tipos)",
      value: perms ? (buildOn ? "allow" : "deny") : null,
      options: TWO,
      onChange: setOnOff("build"),
      inherited: project ? perms?.project_build == null : perms?.global_build == null,
      onReset: () => void run(api.permissionsSet(project, "build", null)),
      note: (
        <span className="ui-mut">
          ligado por padrão: npm run, cargo test, npx tsc, pytest… · instalar dependência e publicar continuam de fora
        </span>
      ),
    },
    { id: "net", label: "Acessar a internet", value: null, note: "Sem regra própria ainda." },
    {
      id: "phone",
      label: "Controlar o celular",
      value: mcp == null ? null : mcp ? "allow" : "deny",
      options: TWO,
      onChange: (v) => void run(api.devicesSetAgents(v === "allow")),
      note: <span className="ui-mut">MCP do Screen-Mirror nas conversas{project ? " · vale para todos os projetos" : ""}</span>,
    },
    { id: "admin", label: "Firewall, serviços e processos de outros usuários", value: null, note: "Sempre bloqueado pelo modo Auto." },
    {
      id: "gitlocal",
      label: "Git local (commit, checkout, merge)",
      value: perms ? (localOn ? "allow" : "deny") : null,
      options: TWO,
      onChange: setOnOff("local"),
      inherited: project ? perms?.project_local == null : perms?.global_local == null,
      onReset: () => void run(api.permissionsSet(project, "local", null)),
      note: <span className="ui-mut">padrão: ligado no Isolado, desligado no Direto</span>,
    },
    {
      id: "push",
      label: "Git push e abrir PR",
      value: perms ? (remoteOn ? "allow" : "deny") : null,
      options: TWO,
      onChange: setOnOff("remote"),
      inherited: project ? perms?.project_remote == null : perms?.global_remote == null,
      onReset: () => void run(api.permissionsSet(project, "remote", null)),
      note: <span className="ui-mut">push forçado: sempre bloqueado</span>,
    },
  ];
}

/** Abas de escopo: padrão global, os primeiros projetos e o selecionado. */
function ScopeTabs({
  projects,
  projectObj,
  project,
  scope,
  setScope,
}: {
  projects: Project[];
  projectObj: Project | null;
  project: Path | null;
  scope: Path | "global";
  setScope: (s: Path | "global") => void;
}) {
  // Tabs: padrão global + projeto selecionado + mais alguns (o mockup mostra poucos).
  const tabProjects = projects.slice(0, 4);
  if (projectObj && !tabProjects.some((p) => samePath(p.path, projectObj.path))) tabProjects.push(projectObj);
  return (
    <div className="sa-tabs" role="tablist" aria-label="Escopo das regras">
      <button type="button" role="tab" aria-selected={scope === "global"} className={scope === "global" ? "ui-tab on" : "ui-tab"} onClick={() => setScope("global")}>
        Padrão global
      </button>
      {tabProjects.map((p) => {
        const on = project != null && samePath(p.path, project);
        return (
          <button key={p.path} type="button" role="tab" aria-selected={on} className={on ? "ui-tab on" : "ui-tab"} onClick={() => setScope(p.path)}>
            {p.name}
          </button>
        );
      })}
    </div>
  );
}

function PermTable({ rows, project }: { rows: Row[]; project: Path | null }) {
  return (
    <div className="ui-card sa-tcard">
      <table className="ui-t sa-perm">
        <thead>
          <tr>
            <th>Ação</th>
            <th style={{ width: 250 }}>Regra</th>
            <th>Exceções</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr key={r.id} className={r.value == null && !r.onChange ? "sa-off" : undefined}>
              <td>{r.label}</td>
              <td>
                <RuleCell r={r} project={project} />
              </td>
              <td className="ui-sm">{r.note}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function RuleCell({ r, project }: { r: Row; project: Path | null }) {
  if (r.onChange && r.value)
    return (
      <span className="sa-rule">
        <Seg label={r.label} value={r.value} options={r.options ?? POLICY_OPTIONS} onChange={r.onChange} />
        {r.inherited ? (
          <span className="ui-mut ui-sm" title={project ? "Segue o padrão global" : "Segue o padrão do Argus"}>
            padrão
          </span>
        ) : (
          r.onReset && (
            <button type="button" className="sa-link" title={project ? "Voltar a seguir o padrão global" : "Voltar ao padrão do Argus"} onClick={r.onReset}>
              {project ? "seguir global" : "padrão"}
            </button>
          )
        )}
      </span>
    );
  if (r.onChange) return <span className="ui-mut ui-sm">carregando…</span>;
  return (
    <span className="sa-rule" title="A política por tipo de ação ainda não existe no backend.">
      <span className="sa-disabled">
        <Seg label={r.label} value={"" as PolicyValue} options={POLICY_OPTIONS} />
      </span>
      <Chip>em breve</Chip>
    </span>
  );
}

function PresetsCard({ project, run, ef }: { project: Path | null; run: Escopo["run"]; ef: ReturnType<typeof efetivos> }) {
  const applyMode = (m: (typeof MODES)[number]) =>
    void run(api.permissionModeSet(project, m.mode), api.permissionsSet(project, "local", m.local), api.permissionsSet(project, "remote", m.remote));
  const activeMode = MODES.find((m) => m.mode === ef.permMode && m.local === ef.localOn && m.remote === ef.remoteOn)?.id;
  const restore = () =>
    void run(
      api.permissionModeSet(project, null),
      api.permissionsSet(project, "local", null),
      api.permissionsSet(project, "remote", null),
      api.permissionsSet(project, "build", null),
    );
  return (
    <div className="ui-card sa-card sa-presets">
      <div className="sa-presets-h">
        <span className="sa-group-h">Modos prontos</span>
        <span className="ui-mut ui-sm sa-grow">Preenchem a tabela de uma vez. Depois você ajusta linha por linha.</span>
        <Btn variant="ghost" small onClick={restore}>
          {project ? "Seguir o global" : "Restaurar padrão"}
        </Btn>
      </div>
      <div className="sa-presets-list" role="group" aria-label="Modos prontos">
        {MODES.map((m) => (
          <button
            key={m.id}
            type="button"
            aria-pressed={activeMode === m.id}
            className={activeMode === m.id ? "sa-mode on" : "sa-mode"}
            title={m.hint}
            onClick={() => applyMode(m)}
          >
            <b>{m.label}</b>
            <span>{m.hint}</span>
          </button>
        ))}
      </div>
    </div>
  );
}

function WorkModeCard({ project, mode, run }: Omit<Escopo, "perms">) {
  return (
    <div className="ui-card sa-card sa-modes">
      <span className="sa-group-h sa-grow">Modo de trabalho {project ? "deste projeto" : "padrão"}</span>
      <Select
        ariaLabel="Modo de trabalho"
        disabled={project != null && mode != null && !mode.is_git}
        value={(project ? (mode?.project ?? "") : (mode?.global ?? "Isolated")) as string}
        options={[
          ...(project ? [{ value: "", label: "Seguir o geral" }] : []),
          { value: "Isolated", label: "Isolado (cópia do projeto)", hint: "revisa e aplica depois" },
          { value: "Direct", label: "Direto na pasta", hint: "vale na hora" },
        ]}
        onChange={(v) => void run(api.workmodeSet(project, (v || null) as WorkMode | null))}
      />
    </div>
  );
}

/**
 * Últimas ferramentas negadas aos agentes (`ferramenta.negada` e
 * `comando.bloqueado` da trilha), no projeto do escopo ou em todos. É o que
 * ajuda a decidir o que liberar.
 */
const NEGACOES = new Set(["ferramenta.negada", "comando.bloqueado"]);
function RecentDenials({ project }: { project: Path | null }) {
  const [rows, setRows] = useState<AuditRecord[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let vivo = true;
    api
      .auditList({ decision: "denied", project_id: project, limit: 40 })
      .then((p) => vivo && (setRows(p.rows.filter((r) => NEGACOES.has(r.action)).slice(0, 12)), setError(null)))
      .catch((e) => vivo && setError(errorMessage(e)));
    return () => {
      vivo = false;
    };
  }, [project]);
  if (error) return <div className="ui-empty ui-sm sa-panel-empty">Não foi possível ler a trilha: {error}</div>;
  if (!rows) return <div className="ui-empty ui-sm sa-panel-empty">Carregando…</div>;
  if (rows.length === 0)
    return <div className="ui-empty ui-sm sa-panel-empty">Nenhuma ferramenta negada {project ? "neste projeto" : "até agora"}.</div>;
  return (
    <ul className="sa-denials">
      {rows.map((r) => {
        const comando = typeof r.details?.comando === "string" ? r.details.comando : null;
        return (
          <li key={r.event_id} title={comando ?? undefined}>
            <div className="sa-denial-h">
              <b>{r.action === "comando.bloqueado" ? "Nocivo" : (r.resource_id ?? "ferramenta")}</b>
              <time className="ui-mut ui-sm" dateTime={new Date(r.occurred_at * 1000).toISOString()}>
                {new Date(r.occurred_at * 1000).toLocaleString("pt-BR", { dateStyle: "short", timeStyle: "short" })}
              </time>
            </div>
            {comando && <code className="sa-denial-cmd">{comando}</code>}
          </li>
        );
      })}
    </ul>
  );
}
