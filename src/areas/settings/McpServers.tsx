/**
 * Configurações › Ferramentas MCP › Servidores: os MCP de todos os provedores
 * registrados (Claude Code, OpenCode, Codex e Gemini), no escopo global e no do
 * projeto aberto, com um formulário só para adicionar em qualquer um.
 *
 * A lista vem de `argus_core::mcp::list_all`: o Claude responde pelo próprio
 * `mcp list`; OpenCode, Gemini e Codex têm os arquivos de configuração lidos
 * direto. Adicionar e remover passam pela CLI de cada provedor (o OpenCode não
 * tem `mcp remove`, então o Argus tira do opencode.json).
 */
import { useEffect, useState } from "react";
import { api, baseName, errorMessage, samePath, type McpDoProvedor, type McpServer, type Path, type Plugin } from "@/api";
import { useApp, useWorkbench } from "@/store";
import { Select } from "@/shell/Select";
import { Chip, type Tone } from "@/ui";
import { Seg } from "@/ui/components";

const STATUS: Record<McpServer["status"], { label: string; tone: Tone }> = {
  connected: { label: "conectado", tone: "ok" },
  needs_auth: { label: "precisa entrar", tone: "warn" },
  failed: { label: "falhou", tone: "bad" },
  unknown: { label: "desconhecido", tone: "info" },
};

/** Mesma lista de `argus_core::mcp::PROVEDORES`. */
export const PROVEDORES = [
  { id: "claude", label: "Claude Code" },
  { id: "opencode", label: "OpenCode" },
  { id: "codex", label: "Codex" },
  { id: "gemini", label: "Gemini" },
] as const;

type Transport = "stdio" | "http" | "sse";
type Scope = "global" | "project";

const escopoLabel = (s: string) => (s === "project" ? "projeto" : s === "global" ? "global" : "—");

export function McpServers() {
  const projects = useApp((s) => s.projects);
  const selected = useApp((s) => s.selected);
  const [chosen, setChosen] = useState<Path | null>(null);
  const project = projects.find((p) => samePath(p.path, chosen ?? selected ?? "")) ?? projects[0] ?? null;
  const [list, setList] = useState<McpDoProvedor[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [msg, setMsg] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);

  const load = () => {
    setLoading(true);
    api.mcpList(project?.path ?? null).then(
      (l) => {
        setList(l);
        setErr(null);
        setLoading(false);
      },
      (e) => {
        setErr(errorMessage(e));
        setLoading(false);
      },
    );
  };
  useEffect(load, [project?.path]);

  const remove = async (p: McpDoProvedor, s: McpServer) => {
    const onde = s.scope ? escopoLabel(s.scope) : "onde a CLI achar";
    if (!window.confirm(`Remover o servidor MCP "${s.name}" do ${p.label} (${onde})?`)) return;
    setBusy(`${p.provider}:${s.name}`);
    try {
      setMsg(await api.mcpRemove({ provider: p.provider, project: project?.path ?? null, scope: s.scope, name: s.name }));
      load();
    } catch (e) {
      setErr(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };

  const login = (p: McpDoProvedor, name: string) =>
    useWorkbench
      .getState()
      .openTerminal({
        title: `MCP: entrar em ${name}`,
        cwd: null,
        command: { program: p.provider, args: ["mcp", "login", name] },
      });

  return (
    <section className="mcp" aria-label="Servidores MCP de todos os provedores">
      <div className="mcp-head">
        <h3>Servidores MCP</h3>
        {projects.length > 0 && (
          <Select ariaLabel="Projeto" value={project?.path ?? ""} options={projects.map((p) => ({ value: p.path, label: p.name }))} onChange={setChosen} />
        )}
        <button type="button" onClick={load} disabled={loading}>
          {loading ? "Conferindo…" : "Conferir de novo"}
        </button>
        <button type="button" className="primary" onClick={() => setAdding(!adding)} aria-expanded={adding}>
          Adicionar
        </button>
      </div>
      <p className="small muted">
        Vale para todas as conversas dos agentes no Argus. O escopo de projeto usa {project ? project.name : "a pasta aberta"}; a lista confere a
        conexão de cada servidor e pode levar alguns segundos.
      </p>
      {adding && (
        <AddForm
          project={project?.path ?? null}
          onDone={(m) => {
            setMsg(m);
            setAdding(false);
            load();
          }}
        />
      )}
      {err && <div className="err small">{err}</div>}
      {msg && <div className="small muted mcp-msg">{msg}</div>}
      {list == null && !err && <p className="small muted">Conferindo os servidores…</p>}
      {list?.map((p) => (
        <ProviderCard key={p.provider} p={p} busy={busy} onRemove={remove} onLogin={login} />
      ))}
    </section>
  );
}

function ProviderCard({
  p,
  busy,
  onRemove,
  onLogin,
}: {
  p: McpDoProvedor;
  busy: string | null;
  onRemove: (p: McpDoProvedor, s: McpServer) => void;
  onLogin: (p: McpDoProvedor, name: string) => void;
}) {
  const linhas = [...p.servidores.filter((s) => !s.remote), ...p.servidores.filter((s) => s.remote)];
  return (
    <div className="mcp-prov">
      <div className="mcp-prov-h">
        <b>{p.label}</b>
        <Chip tone={p.disponivel ? "ok" : "warn"}>{p.disponivel ? "CLI pronta" : "CLI ausente"}</Chip>
        <span className="small muted">
          {p.servidores.length} servidor{p.servidores.length === 1 ? "" : "es"}
        </span>
      </div>
      {p.erro && <div className="err small">{p.erro}</div>}
      {linhas.length === 0 ? (
        <p className="small muted">Nenhum servidor.</p>
      ) : (
        <table className="ui-t">
          <thead>
            <tr>
              <th>Servidor</th>
              <th>Endereço ou comando</th>
              <th style={{ width: 90 }}>Escopo</th>
              <th style={{ width: 130 }}>Estado</th>
              <th style={{ width: 150 }} />
            </tr>
          </thead>
          <tbody>
            {linhas.map((s) => {
              const st = STATUS[s.status];
              const chave = `${p.provider}:${s.name}`;
              return (
                <tr key={`${s.scope}:${s.name}`}>
                  <td className="ui-mono">{s.name.replace(/^claude\.ai /, "")}</td>
                  <td className="ui-mut ui-mono mcp-target" title={s.target}>
                    {s.target || "—"}
                  </td>
                  <td className="ui-mut">{escopoLabel(s.scope)}</td>
                  <td>
                    <Chip tone={st.tone} title={s.status_text}>
                      {st.label}
                    </Chip>
                  </td>
                  <td>
                    <div className="mcp-actions">
                      {s.status === "needs_auth" && !s.remote && p.provider === "claude" && (
                        <button type="button" onClick={() => onLogin(p, s.name)}>
                          Entrar
                        </button>
                      )}
                      {s.remote ? (
                        <span className="small muted">conta</span>
                      ) : s.name.startsWith("plugin:") ? (
                        <span className="small muted">do plugin</span>
                      ) : (
                        <button type="button" disabled={busy === chave} onClick={() => onRemove(p, s)}>
                          {busy === chave ? "Removendo…" : "Remover"}
                        </button>
                      )}
                    </div>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </div>
  );
}

function AddForm({ project, onDone }: { project: Path | null; onDone: (msg: string) => void }) {
  const [provider, setProvider] = useState<string>("claude");
  const [scope, setScope] = useState<Scope>("global");
  const [name, setName] = useState("");
  const [transport, setTransport] = useState<Transport>("stdio");
  const [target, setTarget] = useState("");
  const [env, setEnv] = useState("");
  const [headers, setHeaders] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [sending, setSending] = useState(false);

  const linhas = (t: string) => t.split(/\n/).map((l) => l.trim()).filter(Boolean);
  const submit = async () => {
    setSending(true);
    setErr(null);
    // stdio: o primeiro termo é o comando, o resto são argumentos.
    const parts = target.trim().split(/\s+/);
    try {
      const out = await api.mcpAdd({
        provider,
        project,
        scope,
        name: name.trim(),
        transport,
        target: transport === "stdio" ? (parts[0] ?? "") : target.trim(),
        args: transport === "stdio" ? parts.slice(1) : [],
        env: linhas(env),
        headers: transport === "stdio" ? [] : linhas(headers),
      });
      onDone(out || `Servidor ${name} adicionado.`);
    } catch (e) {
      setErr(errorMessage(e));
    } finally {
      setSending(false);
    }
  };
  const trocarProvider = (v: string) => {
    setProvider(v);
    if (v === "codex") setScope("global");
  };
  const escopos: { value: Scope; label: string }[] = [{ value: "global", label: "Global (todos os projetos)" }];
  if (project) escopos.push({ value: "project", label: `Projeto (${baseName(project)})` });

  return (
    <form
      className="mcp-form"
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <div className="mcp-field">
        <span>Provedor</span>
        <Seg<string>
          label="Provedor"
          value={provider}
          onChange={trocarProvider}
          options={PROVEDORES.map((p) => ({ value: p.id, label: p.label }))}
        />
      </div>
      <div className="mcp-field">
        <span>Vale para</span>
        <Seg<Scope> label="Escopo" value={scope} onChange={setScope} options={escopos} />
        {provider === "codex" && <span className="small muted">O Codex só tem configuração global.</span>}
      </div>
      <label>
        Nome
        <input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="ex.: sentry"
          required
          pattern="[A-Za-z0-9._\-]+"
        />
      </label>
      <div className="mcp-field">
        <span>Tipo</span>
        <Seg<Transport>
          label="Tipo de conexão"
          value={transport}
          onChange={setTransport}
          options={[
            { value: "stdio", label: "Comando local" },
            { value: "http", label: "HTTP" },
            { value: "sse", label: "SSE" },
          ]}
        />
      </div>
      <label>
        {transport === "stdio" ? "Comando" : "URL"}
        <input
          className="ui-mono"
          value={target}
          onChange={(e) => setTarget(e.target.value)}
          placeholder={
            transport === "stdio"
              ? "npx -y @modelcontextprotocol/server-filesystem C:\\pasta"
              : "https://mcp.exemplo.com/mcp"
          }
          required
        />
      </label>
      {transport === "stdio" ? (
        <label>
          Variáveis de ambiente (uma por linha, CHAVE=valor)
          <textarea rows={2} className="ui-mono" value={env} onChange={(e) => setEnv(e.target.value)} placeholder="API_KEY=..." />
        </label>
      ) : (
        <label>
          Cabeçalhos (um por linha, Nome: valor)
          <textarea
            rows={2}
            className="ui-mono"
            value={headers}
            onChange={(e) => setHeaders(e.target.value)}
            placeholder="X-Goog-Api-Key: ..."
          />
        </label>
      )}
      <p className="small muted">
        Chaves e senhas ficam no arquivo de configuração de cada CLI, em texto. Prefira o login (OAuth) quando o servidor oferecer.
      </p>
      {err && <div className="err small">{err}</div>}
      <div className="mcp-actions">
        <button type="submit" className="primary" disabled={sending || !name.trim() || !target.trim()}>
          {sending ? "Adicionando…" : "Adicionar servidor"}
        </button>
      </div>
    </form>
  );
}

/** Plugins da CLI do Claude: lista, ativar e desativar (`claude plugin list/enable/disable`). */
export function Plugins() {
  const [list, setList] = useState<Plugin[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const load = () =>
    api.pluginsList().then(
      (l) => {
        setList(l);
        setErr(null);
      },
      (e) => setErr(errorMessage(e)),
    );
  useEffect(() => {
    void load();
  }, []);
  const toggle = async (p: Plugin) => {
    setBusy(p.id);
    try {
      await api.pluginSet(p.id, !p.enabled);
      await load();
    } catch (e) {
      setErr(errorMessage(e));
    } finally {
      setBusy(null);
    }
  };
  return (
    <section className="mcp" aria-label="Plugins da CLI do Claude">
      <div className="mcp-head">
        <h3>Plugins da CLI do Claude</h3>
        <button type="button" onClick={() => void load()}>
          Conferir de novo
        </button>
      </div>
      <p className="small muted">
        Plugins trazem skills, comandos, agentes e servidores MCP. Para instalar
        novos, use <code>claude plugin install</code> num terminal.
      </p>
      {err && <div className="err small">{err}</div>}
      {list == null && !err && <p className="small muted">Lendo os plugins…</p>}
      {list && list.length === 0 && (
        <p className="small muted">Nenhum plugin instalado.</p>
      )}
      {list && list.length > 0 && (
        <table className="ui-t">
          <thead>
            <tr>
              <th>Plugin</th>
              <th style={{ width: 90 }}>Versão</th>
              <th style={{ width: 140 }}>Escopo</th>
              <th>MCP</th>
              <th style={{ width: 120 }} />
            </tr>
          </thead>
          <tbody>
            {list.map((p) => (
              <tr key={p.id}>
                <td className="ui-mono">{p.id}</td>
                <td className="ui-mut ui-mono">{p.version || "—"}</td>
                <td className="ui-mut">{SCOPE_LABEL[p.scope] ?? p.scope}</td>
                <td className="ui-mut ui-mono">
                  {p.mcp_servers.join(", ") || "—"}
                </td>
                <td>
                  <div className="mcp-actions">
                    <button
                      type="button"
                      disabled={busy === p.id}
                      onClick={() => void toggle(p)}
                      aria-pressed={p.enabled}
                    >
                      {busy === p.id ? "…" : p.enabled ? "Desativar" : "Ativar"}
                    </button>
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

const SCOPE_LABEL: Record<string, string> = {
  user: "todos os projetos",
  project: "projeto",
  local: "pasta",
};
