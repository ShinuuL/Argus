/**
 * Faixa superior do Modo Foco: as outras conversas em chips e a pergunta
 * pendente em destaque. Não mexe nas abas nem no rascunho: só troca qual
 * conversa está à vista.
 */
import { type TaskId } from "@/api";
import { useApp, useLayout, useWorkbench } from "@/store";
import { Btn } from "@/ui";

const rotulo = (id: TaskId | null): string => {
  if (id == null) return "Nova conversa";
  const t = useApp.getState().tasks.find((x) => x.id === id);
  return t?.title || t?.prompt.split("\n")[0].slice(0, 40) || `Conversa #${id}`;
};

export default function FocusStrip() {
  const groups = useWorkbench((s) => s.groups);
  const attention = useApp((s) => s.attention);
  const ativo = groups[0]?.active ?? null;
  const chats = groups.flatMap((g) => g.tabs).filter((t) => t.kind.type === "chat");
  const pendente = chats.find((t) => t.kind.type === "chat" && t.kind.task != null && attention[t.kind.task] != null);
  const pendenteTask = pendente && pendente.kind.type === "chat" ? pendente.kind.task : null;
  const aviso = pendenteTask != null ? `${rotulo(pendenteTask)} · ${attention[pendenteTask]}` : null;

  return (
    <div className="foco-faixa" data-ponte="foco-faixa">
      <Btn small onClick={() => useLayout.getState().toggleFoco()} title="Sair do Modo Foco (Ctrl Shift F)">← Início do Foco</Btn>
      <span className="foco-chips">
        {chats.map((t) => {
          const task = t.kind.type === "chat" ? t.kind.task : null;
          const on = t.id === ativo;
          return (
            <button
              key={t.id}
              className={`foco-chip ${on ? "on" : ""}`}
              aria-current={on ? "page" : undefined}
              title={rotulo(task)}
              onClick={() => {
                if (task == null) useWorkbench.getState().openNewChat();
                else useWorkbench.getState().openSession(task);
              }}
            >
              {rotulo(task)}
            </button>
          );
        })}
      </span>
      {aviso && pendenteTask != null && <button className="foco-aviso" onClick={() => {
        useWorkbench.getState().openSession(pendenteTask);
      }}>{aviso}</button>}
      <Btn small onClick={() => useLayout.getState().toggleFoco()}>Sair (Ctrl Shift F)</Btn>
    </div>
  );
}
