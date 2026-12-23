/** Árvore de subagentes da sessão (somente leitura): status e duração de cada um. */
import { capitalizeSentenceStart, subagentDuration, subagentModelLabel, subagentStatus, subagentStatusLabel, type SubagentNode } from "./events";

export interface SubagentTreeProps {
  nodes: SubagentNode[];
  /** Subagente aberto; null = chat principal. */
  selected: string | null;
  taskActive: boolean;
  now: number;
  onSelect(id: string | null): void;
}

export function SubagentTree({ nodes, selected, taskActive, now, onSelect }: SubagentTreeProps) {
  const running = nodes.filter((n) => ["running", "background"].includes(subagentStatus(n, taskActive))).length;
  return (
    <nav className="ses-tree" aria-label="Subagentes da sessão">
      <div className="ses-tree-title">
        <span>Subagentes</span>
        <span className="muted">{running > 0 ? `${running} de ${nodes.length} rodando` : nodes.length}</span>
      </div>
      <button
        className={selected === null ? "ses-tree-row sel" : "ses-tree-row"}
        aria-current={selected === null}
        onClick={() => onSelect(null)}
      >
        <span className={`ses-dot ${taskActive ? "running" : "ok"}`} aria-hidden="true" />
        <span className="ses-tree-name ellipsis">Sessão principal</span>
      </button>
      {nodes.map((node) => {
        const status = subagentStatus(node, taskActive);
        const duration = subagentDuration(node, status, now);
        const model = subagentModelLabel(node.model);
        const name = capitalizeSentenceStart(node.description || node.subagent_type || node.id);
        return (
          <button
            key={node.id}
            className={selected === node.id ? "ses-tree-row sel" : "ses-tree-row"}
            style={{ paddingLeft: 22 + node.depth * 14 }}
            aria-current={selected === node.id}
            title={`${name}\n${node.subagent_type} · ${subagentStatusLabel(status)}${model ? ` · ${model}` : ""}${duration ? ` · ${duration}` : ""}`}
            onClick={() => onSelect(node.id)}
          >
            <span className={`ses-dot ${status}`} aria-hidden="true" />
            <span className="ses-tree-name ellipsis">{name}</span>
            <span className="ses-tree-meta small muted">{[model, duration ?? subagentStatusLabel(status)].filter(Boolean).join(" · ")}</span>
          </button>
        );
      })}
    </nav>
  );
}

/**
 * Faixa na conversa principal com os subagentes que seguem vivos em segundo
 * plano depois que o turno acabou. Sem ela, eles só existiam no painel lateral
 * e na área Agentes: a conversa parecia parada enquanto eles trabalhavam.
 * Clicar abre o subagente.
 */
export function BackgroundStrip({
  nodes,
  taskActive,
  now,
  onOpen,
}: {
  nodes: SubagentNode[];
  taskActive: boolean;
  now: number;
  onOpen(id: string): void;
}) {
  const vivos = nodes.filter((n) => subagentStatus(n, taskActive) === "background");
  if (!vivos.length) return null;
  return (
    <div className="ses-bgstrip" role="status" aria-label="Subagentes em segundo plano">
      <span className="ses-bgstrip-label">
        <span className="ses-dot running" aria-hidden="true" />
        {vivos.length === 1 ? "1 subagente em segundo plano" : `${vivos.length} subagentes em segundo plano`}
      </span>
      {vivos.map((n) => {
        const name = capitalizeSentenceStart(n.description || n.subagent_type || n.id);
        const duration = subagentDuration(n, "background", now);
        const model = subagentModelLabel(n.model);
        return (
          <button key={n.id} type="button" className="ses-bgstrip-chip" title={`${name}${model ? ` · ${model}` : ""}\nAbrir o subagente`} onClick={() => onOpen(n.id)}>
            <span className="ellipsis">{name}</span>
            {model && <span className="muted">{model}</span>}
            {duration && <span className="muted">{duration}</span>}
          </button>
        );
      })}
    </div>
  );
}
