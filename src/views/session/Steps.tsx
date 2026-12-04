/**
 * Passos do agente fixos acima da caixa de composição (print-3).
 *
 * A lista vem do último `TodoWrite` do agente principal no turno (a mesma
 * leitura do inspetor › Pendências, `agentTodos`). Na linha do tempo ela
 * aparecia como uma ferramenta a mais, que rola para cima e some; aqui fica à
 * vista enquanto o turno roda, com feito / rodando / pendente.
 *
 * Depois do turno o bloco continua só se sobrou passo aberto: lista toda
 * feita não precisa ocupar a tela.
 */
import { useEffect, useMemo, useState } from "react";
import type { AgentEvent, TaskId } from "@/api";
import { Icon } from "@/shell/icons";
import { agentTodos } from "./checklist";

/** Recolhido por conversa, para a escolha não vazar de uma para outra. */
const recolhidos = new Set<TaskId>();

export function StepsBlock({ taskId, events, busy }: { taskId: TaskId; events: AgentEvent[]; busy: boolean }) {
  const todos = useMemo(() => agentTodos(events), [events]);
  const [fechado, setFechado] = useState(() => recolhidos.has(taskId));
  useEffect(() => setFechado(recolhidos.has(taskId)), [taskId]);

  if (!todos || todos.length === 0) return null;
  const feitos = todos.filter((t) => t.status === "completed").length;
  if (!busy && feitos === todos.length) return null;
  const atual = todos.find((t) => t.status === "in_progress");

  const alternar = () => {
    const v = !fechado;
    if (v) recolhidos.add(taskId);
    else recolhidos.delete(taskId);
    setFechado(v);
  };

  return (
    <section className={fechado ? "cv-steps fechado" : "cv-steps"} aria-label="Passos do agente">
      <button type="button" className="cv-steps-h" aria-expanded={!fechado} onClick={alternar}>
        <Icon name="chevronRight" size={12} className="cv-steps-chev" />
        <b>Passos</b>
        <span className="cv-steps-n">
          {feitos} de {todos.length}
        </span>
        {fechado && atual ? <span className="cv-steps-atual ellipsis">{atual.activeForm || atual.content}</span> : null}
        <span className="cv-steps-barra" aria-hidden="true">
          <span style={{ width: `${(feitos / todos.length) * 100}%` }} />
        </span>
      </button>
      {!fechado && (
        <ol className="cv-steps-lista">
          {todos.map((t, i) => (
            <li key={i} className={`cv-step ${t.status}`}>
              <Icon name={t.status === "completed" ? "circleCheck" : t.status === "in_progress" ? "circleDot" : "circle"} size={14} />
              <span>{t.status === "in_progress" && t.activeForm ? t.activeForm : t.content}</span>
              <em>{t.status === "completed" ? "feito" : t.status === "in_progress" ? (busy ? "rodando" : "parado") : "pendente"}</em>
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}
