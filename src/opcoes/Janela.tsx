/**
 * Janela flutuante "Opções da conversa" (rótulo `opcoes`, criada por
 * src-tauri/src/commands/opcoes.rs). Mostra o mesmo painel do botão de
 * ajustes para a conversa ativa da principal.
 *
 * É outro contexto JS: o zustand daqui é só desta janela. A lista de tarefas,
 * os servidores e o auto-work vêm pelos mesmos comandos e eventos que a
 * principal usa; mudanças feitas aqui avisam a principal (`avisarOpcoes`) e as
 * feitas lá chegam por `onSessaoOpcoes`.
 */
import { useCallback, useEffect, useState } from "react";
import {
  api,
  baseName,
  errorMessage,
  isTaskActive,
  onOpcoesTarefa,
  onOrch,
  onServersChanged,
  onSessaoOpcoes,
  samePath,
  type TaskId,
  type Unlisten,
} from "@/api";
import { Icon } from "@/shell/icons";
import { useApp } from "@/store";
import { useProviders } from "@/views/agents";
import { useAutoWork } from "@/views/autowork";
import { taskTitle } from "@/views/session/events";
import { ACESSO_CHAT_GERAL, agentePropsDaTarefa, CamposAgente, trocarAcesso, useAjustesAgente } from "@/views/session/opcoes";
import { OpcoesPainel, type OpcoesPedido } from "@/views/session/pills";

/** Conversa seguida por esta janela, para sobreviver a um recarregamento. */
const TAREFA_KEY = "argus.opcoes.tarefa";

/** Liga o estado desta janela aos eventos do backend; devolve a função que desfaz. */
function ligarEstado(): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const refresh = () => {
    clearTimeout(timer);
    timer = setTimeout(() => void useApp.getState().refreshTasks(), 150);
  };
  const offs: Promise<Unlisten>[] = [
    onOrch((ev) => {
      if ("StateChanged" in ev || "Removed" in ev) refresh();
      else if ("AutoWork" in ev) {
        const aw = ev.AutoWork;
        useApp.setState((s) => ({ autowork: { ...s.autowork, [aw.task]: aw } }));
      }
    }),
    onServersChanged((servers) => useApp.setState({ servers })),
    onSessaoOpcoes(({ task }) => {
      if (task != null) refresh();
    }),
  ];
  void useApp.getState().refreshTasks();
  void api.serversList().then(
    (servers) => useApp.setState({ servers }),
    () => undefined,
  );
  void api.autoworkAllStatus().then(
    (list) => useApp.setState({ autowork: Object.fromEntries(list.map((a) => [a.task, a])) }),
    () => undefined,
  );
  void api.chatGeralDir().then(
    (chatDir) => useApp.setState({ chatDir }),
    () => undefined,
  );
  return () => {
    clearTimeout(timer);
    offs.forEach((off) => void off.then((f) => f()));
  };
}

export default function Janela() {
  const [taskId, setTaskId] = useState<TaskId | null>(null);
  const [carregou, setCarregou] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => ligarEstado(), []);
  useEffect(() => {
    let alive = true;
    // Recarregada (troca de tema), a janela volta à conversa que seguia, não à
    // da abertura: a principal muda a conversa só por evento.
    const seguida = Number(sessionStorage.getItem(TAREFA_KEY));
    if (seguida > 0) {
      setTaskId(seguida);
      setCarregou(true);
    } else {
      void api.opcoesTarefa().then(
        (t) => {
          if (!alive) return;
          if (t != null) setTaskId(t);
          setCarregou(true);
        },
        () => alive && setCarregou(true),
      );
    }
    const off = onOpcoesTarefa((t) => {
      setTaskId(t);
      setError(null);
      sessionStorage.setItem(TAREFA_KEY, String(t));
    });
    return () => {
      alive = false;
      void off.then((f) => f());
    };
  }, []);

  const task = useApp((s) => (taskId == null ? undefined : s.tasks.find((t) => t.id === taskId)));
  const tasksLoaded = useApp((s) => s.tasks.length > 0);
  const chatDir = useApp((s) => s.chatDir);
  const providers = useProviders();
  const ajustes = useAjustesAgente(taskId, setError);
  const aw = useAutoWork(task?.project ?? null, taskId);

  useEffect(() => {
    document.title = task ? `Opções · ${taskTitle(task)}` : "Opções da conversa";
  }, [task]);

  const onPedido = useCallback(
    (p: OpcoesPedido) => {
      if (!task) return;
      const run = async () => {
        if (p === "ramificar") {
          const id = await api.taskFork(task.id);
          await useApp.getState().refreshTasks();
          await api.opcoesAcao(id, "sessao");
        } else {
          await api.opcoesAcao(task.id, p);
        }
        setError(null);
      };
      void run().catch((e) => setError(errorMessage(e)));
    },
    [task],
  );

  if (!task) {
    return (
      <div className="opj opj-vazia">
        <Icon name="sliders" size={22} />
        <p>
          {!carregou || (taskId != null && !tasksLoaded)
            ? "Carregando…"
            : taskId == null
              ? "Abra uma conversa na janela principal e use \"Abrir em janela\" nas opções dela."
              : "Esta conversa não existe mais. Abra outra na janela principal."}
        </p>
      </div>
    );
  }

  const busy = isTaskActive(task.state);
  const closed = task.state === "Applied" || task.state === "Discarded";
  const isChatGeral = !!chatDir && samePath(task.project, chatDir);
  const choices = providers.map((p) => ({ id: p.id, name: p.display_name }));
  const nome = (id: string) => providers.find((p) => p.id === id)?.display_name ?? id;

  return (
    <div className="opj">
      <header className="opj-head">
        <div className="opj-titulo ellipsis" title={taskTitle(task)}>
          {taskTitle(task)}
        </div>
        <div className="opj-sub ellipsis">
          #{task.id} · {isChatGeral ? "Chat geral" : baseName(task.project)} · {nome(task.provider)}
          {busy ? " · trabalhando" : ""}
        </div>
      </header>
      {error && (
        <div className="opj-erro" role="alert">
          <span>{error}</span>
          <button type="button" className="pop-link" onClick={() => setError(null)}>
            Fechar
          </button>
        </div>
      )}
      <div className="opj-corpo opt-pop" role="region" aria-label="Opções da conversa">
        <OpcoesPainel
          aw={aw}
          project={task.project}
          taskId={task.id}
          task={task}
          mode={task.mode}
          defaultMode={task.mode}
          modeEditable={false}
          onMode={() => undefined}
          access={isChatGeral ? "plan" : (task.access ?? "normal")}
          onAccess={
            closed
              ? undefined
              : (a) =>
                  void trocarAcesso(task.id, a).then(
                    () => setError(null),
                    (e) => setError(errorMessage(e)),
                  )
          }
          accessLocked={isChatGeral ? ACESSO_CHAT_GERAL : undefined}
          brief={ajustes.brief}
          onBrief={closed ? undefined : (on) => void ajustes.changeBrief(on)}
          extra={task.provider === "claude" ? <CamposAgente ajustes={ajustes} comTarefa disabled={closed} /> : undefined}
          extraChanged={ajustes.changed}
          extraSummary={ajustes.summary}
          agent={agentePropsDaTarefa(task, choices.length ? choices : [{ id: task.provider, name: nome(task.provider) }], {
            busy,
            closed,
            onError: setError,
          })}
          onPedido={onPedido}
          onError={setError}
        />
      </div>
    </div>
  );
}
