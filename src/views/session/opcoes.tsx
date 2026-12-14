/**
 * Opções de uma conversa já criada, compartilhadas pelo botão de ajustes da
 * caixa de composição e pela janela flutuante "Opções da conversa"
 * (src/opcoes): leitura e gravação de esforço, teto, reserva e resumo, troca
 * de acesso, modelo e agente, e o aviso entre janelas.
 *
 * O core não emite evento quando essas opções mudam; quem grava chama
 * `avisarOpcoes` e as outras janelas relêem (`useOpcoesRev`).
 */
import { useEffect, useState } from "react";
import {
  api,
  emitSessaoOpcoes,
  errorMessage,
  formatUsdPt,
  onSessaoOpcoes,
  type AccessMode,
  type Effort,
  type Limits,
  type Path,
  type Task,
  type TaskId,
} from "@/api";
import { Icon } from "@/shell/icons";
import { Select } from "@/shell/Select";
import { useApp } from "@/store";
import type { AgentModelPillProps, ProviderChoice } from "./pills";

/** Avisa as outras janelas que as opções da conversa (ou o auto-work do projeto) mudaram. */
export function avisarOpcoes(task: TaskId | null, project: Path | null = null): void {
  emitSessaoOpcoes({ task, project });
}

/** Contador que sobe quando outra janela muda as opções de `taskId`: use como dependência para reler. */
export function useOpcoesRev(taskId: TaskId | null): number {
  const [rev, setRev] = useState(0);
  useEffect(() => {
    if (taskId == null) return;
    const off = onSessaoOpcoes((p) => {
      if (p.task === taskId) setRev((n) => n + 1);
    });
    return () => void off.then((f) => f());
  }, [taskId]);
  return rev;
}

// --------------------------------------------------------- esforço, teto, resumo

export const BUDGETS = [0.5, 1, 2, 5, 10];

export const EFFORTS: { value: Effort; label: string }[] = [
  { value: "low", label: "Esforço baixo" },
  { value: "medium", label: "Esforço médio" },
  { value: "high", label: "Esforço alto" },
  { value: "xhigh", label: "Esforço muito alto" },
  { value: "max", label: "Esforço máximo" },
];

const SEM_LIMITES: Limits = { max_budget_usd: null, fallback_model: null };

/**
 * Esforço, teto de custo, modelo reserva e "Resumir a resposta" de uma
 * conversa. Sem tarefa (conversa nova), o esforço fica só aqui e quem cria a
 * tarefa o grava; os outros não se aplicam. Relê quando outra janela muda.
 */
export function useAjustesAgente(taskId: TaskId | null, onError: (msg: string | null) => void) {
  const rev = useOpcoesRev(taskId);
  const [effort, setEffort] = useState<Effort | "">("");
  const [brief, setBrief] = useState(false);
  const [limits, setLimits] = useState<Limits>(SEM_LIMITES);

  // Outra conversa: resumo e limites voltam ao padrão até a leitura chegar.
  // O esforço fica: na conversa nova ele é escolhido antes de a tarefa existir.
  useEffect(() => {
    setBrief(false);
    setLimits(SEM_LIMITES);
  }, [taskId]);

  useEffect(() => {
    if (taskId == null) return;
    let alive = true;
    api.taskEffort(taskId).then(
      (e) => alive && setEffort(e ?? ""),
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [taskId, rev]);

  useEffect(() => {
    if (taskId == null) return;
    let alive = true;
    api.taskBrief(taskId).then(
      (b) => alive && setBrief(b),
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [taskId, rev]);

  useEffect(() => {
    if (taskId == null) return;
    let alive = true;
    api.taskLimits(taskId).then(
      (l) => alive && setLimits(l),
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [taskId, rev]);

  const changeBrief = async (on: boolean) => {
    if (taskId == null) return;
    setBrief(on);
    try {
      await api.taskSetBrief(taskId, on);
      avisarOpcoes(taskId);
      onError(null);
    } catch (err) {
      setBrief(!on);
      onError(errorMessage(err));
    }
  };

  const changeLimits = async (next: Limits) => {
    if (taskId == null) return;
    setLimits(next);
    try {
      await api.taskSetLimits(taskId, next);
      avisarOpcoes(taskId);
      onError(null);
    } catch (err) {
      onError(errorMessage(err));
    }
  };

  const changeEffort = async (v: string) => {
    const e = (v || "") as Effort | "";
    setEffort(e);
    if (taskId == null) return;
    try {
      await api.taskSetEffort(taskId, e || null);
      avisarOpcoes(taskId);
      onError(null);
    } catch (err) {
      onError(errorMessage(err));
    }
  };

  const changed = (effort ? 1 : 0) + (limits.max_budget_usd != null ? 1 : 0) + (limits.fallback_model ? 1 : 0);
  const summary = [
    effort && `esforço ${effort}`,
    limits.max_budget_usd != null && `teto US$ ${limits.max_budget_usd}`,
    limits.fallback_model && `reserva ${limits.fallback_model}`,
  ]
    .filter(Boolean)
    .join(", ");

  return { effort, brief, limits, changeEffort, changeBrief, changeLimits, changed, summary };
}

export type AjustesAgente = ReturnType<typeof useAjustesAgente>;

/**
 * Campos da seção "Agente" (só no claude): esforço sempre; teto de custo e
 * modelo reserva só com a tarefa criada.
 */
export function CamposAgente({ ajustes, comTarefa, disabled }: { ajustes: AjustesAgente; comTarefa: boolean; disabled?: boolean }) {
  const { effort, limits, changeEffort, changeLimits } = ajustes;
  return (
    <>
      <Select
        variant="field"
        ariaLabel="Nível de esforço"
        title="Nível de esforço do agente (quanto ele pensa antes de agir). Vale a partir do próximo turno."
        icon={<Icon name="brain" size={12} />}
        placeholder="Esforço padrão"
        value={effort}
        disabled={disabled}
        options={[{ value: "", label: "Esforço padrão" }, ...EFFORTS.map((e) => ({ value: e.value, label: e.label }))]}
        onChange={(v) => void changeEffort(v)}
      />
      {comTarefa && (
        <>
          <Select
            variant="field"
            ariaLabel="Teto de custo por turno"
            title="Teto de custo de cada turno (equivalente em API). Ao passar, a CLI encerra o turno. Vale a partir do próximo turno."
            icon={<Icon name="shield" size={12} />}
            placeholder="Sem teto"
            value={limits.max_budget_usd == null ? "" : String(limits.max_budget_usd)}
            disabled={disabled}
            options={[{ value: "", label: "Sem teto" }, ...BUDGETS.map((b) => ({ value: String(b), label: `Teto ${formatUsdPt(b)}/turno` }))]}
            onChange={(v) => void changeLimits({ ...limits, max_budget_usd: v ? Number(v) : null })}
          />
          <Select
            variant="field"
            ariaLabel="Modelo reserva"
            title="Modelo usado quando o principal estiver sobrecarregado ou indisponível. Vale a partir do próximo turno."
            icon={<Icon name="refresh" size={12} />}
            placeholder="Sem reserva"
            value={limits.fallback_model ?? ""}
            disabled={disabled}
            options={[
              { value: "", label: "Sem reserva" },
              { value: "sonnet", label: "Reserva: Sonnet" },
              { value: "haiku", label: "Reserva: Haiku" },
              { value: "opus", label: "Reserva: Opus" },
            ]}
            onChange={(v) => void changeLimits({ ...limits, fallback_model: v || null })}
          />
        </>
      )}
    </>
  );
}

// ------------------------------------------------- acesso, modelo e agente

/** Pede confirmação para ligar o Bypass. false = o usuário desistiu. */
export async function confirmarAcesso(access: AccessMode): Promise<boolean> {
  if (access !== "bypass") return true;
  return api.systemConfirm(
    "Ligar o Bypass",
    "Nesta conversa o agente vai rodar qualquer comando sem pedir aprovação e sem a política de shell do Argus. Ligar o Bypass?",
    true,
  );
}

/** Troca o acesso da conversa (com a confirmação do Bypass). false = o usuário desistiu. */
export async function trocarAcesso(taskId: TaskId, access: AccessMode): Promise<boolean> {
  if (!(await confirmarAcesso(access))) return false;
  await api.taskSetAccess(taskId, access);
  await useApp.getState().refreshTasks();
  avisarOpcoes(taskId);
  return true;
}

/** Troca o modelo da conversa ("" = padrão da CLI). */
export async function trocarModelo(taskId: TaskId, model: string): Promise<void> {
  await api.taskSetModel(taskId, model || null);
  await useApp.getState().refreshTasks();
  avisarOpcoes(taskId);
}

/** Troca o agente (provedor) da conversa. */
export async function trocarProvedor(taskId: TaskId, provider: string): Promise<void> {
  await api.taskSetProvider(taskId, provider);
  await useApp.getState().refreshTasks();
  avisarOpcoes(taskId);
}

/**
 * Propriedades da escolha "agente · modelo" de uma conversa já criada: as
 * mesmas na pílula da barra, no painel de opções e na janela flutuante.
 */
export function agentePropsDaTarefa(
  task: Task,
  providers: ProviderChoice[],
  opts: { busy: boolean; closed: boolean; onError(msg: string | null): void },
): AgentModelPillProps {
  const { busy, closed, onError } = opts;
  const run = (p: Promise<void>) =>
    void p.then(
      () => onError(null),
      (e) => onError(errorMessage(e)),
    );
  return {
    providers: providers.length ? providers : [{ id: task.provider, name: task.provider }],
    provider: task.provider,
    onProvider: (v) => run(trocarProvedor(task.id, v)),
    providerDisabled: busy || closed,
    providerHint: busy
      ? "Aguarde o turno terminar para trocar de agente."
      : closed
        ? "Esta tarefa foi encerrada."
        : "Ao trocar, a tarefa e a pasta continuam as mesmas: o outro agente abre uma sessão nova e recebe um resumo da conversa até aqui.",
    model: task.model ?? "",
    onModel: (v) => run(trocarModelo(task.id, v)),
    disabled: closed,
    modelHint: busy
      ? "Vale a partir do próximo turno (o turno em andamento segue com o modelo com que começou)."
      : "Vale a partir do próximo turno desta conversa.",
    warning:
      task.provider === "claude" && (task.turns > 0 || task.session_id)
        ? "Trocar o modelo reprocessa a conversa inteira no próximo turno (fica mais caro)."
        : null,
  };
}

/** Texto fixo do acesso no chat geral. */
export const ACESSO_CHAT_GERAL =
  "Chat geral: acesso fixo. O agente lê qualquer arquivo do computador e usa a web; no Claude, também grava na pasta pessoal, abre arquivos e para processos e serviços do usuário. Sem sudo.";
