/**
 * Pílulas e avisos da caixa de composição que dependem da conversa: a pílula
 * "provedor · modelo", o botão de opções (modo de trabalho, modo de permissão,
 * auto-work) e o aviso que segura o envio
 * quando a cópia isolada não teria o que o pedido precisa.
 */
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import {
  api,
  errorMessage,
  isTaskActive,
  type AccessMode,
  type IsolationReport,
  type ModelInfo,
  type Path,
  type Task,
  type TaskId,
  type WorkMode,
  type WorkModeInfo,
} from "@/api";
import { gravarConfig, useIlhaConfig } from "@/ilha/config";
import { Icon } from "@/shell/icons";
import { Popover } from "@/shell/Popover";
import { useApp } from "@/store";
import AutoWorkPanel, { useAutoWork } from "@/views/autowork";
import { canFork } from "./actions";
import { taskTitle } from "./events";
import { avisarOpcoes } from "./opcoes";

// ---------------------------------------------------------------------- modelo

/** Lista de modelos por provedor, guardada enquanto o app está aberto (só listas com modelos). */
const modelsCache = new Map<string, ModelInfo[]>();
/** Consulta em andamento por provedor: quem pede durante ela espera a mesma resposta. */
const modelsInflight = new Map<string, Promise<ModelInfo[]>>();

function fetchModels(provider: string, refresh: boolean): Promise<ModelInfo[]> {
  const running = modelsInflight.get(provider);
  if (running && !refresh) return running;
  const p = api
    .agentsModels(provider, refresh)
    .then((list) => {
      if (!list.length) throw new Error("A CLI não informou nenhum modelo.");
      modelsCache.set(provider, list);
      return list;
    })
    .finally(() => {
      if (modelsInflight.get(provider) === p) modelsInflight.delete(provider);
    });
  modelsInflight.set(provider, p);
  return p;
}

/**
 * Modelos do provedor, com cache em memória. A consulta começa assim que a
 * caixa de composição aparece (a CLI do claude leva de 5 a 20 s para
 * responder), não só quando a lista abre. Erro nunca vai para o cache.
 */
export function useModels(provider: string) {
  const [models, setModels] = useState<ModelInfo[]>(() => modelsCache.get(provider) ?? []);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const current = useRef(provider);
  current.current = provider;

  const load = useCallback(
    async (refresh = false): Promise<ModelInfo[]> => {
      if (!provider) return [];
      const cached = modelsCache.get(provider);
      if (cached?.length && !refresh) {
        setModels(cached);
        setError(null);
        return cached;
      }
      setLoading(true);
      setError(null);
      try {
        const list = await fetchModels(provider, refresh);
        if (current.current === provider) setModels(list);
        return list;
      } catch (e) {
        if (current.current === provider) setError(errorMessage(e));
        return [];
      } finally {
        if (current.current === provider) setLoading(false);
      }
    },
    [provider],
  );

  useEffect(() => {
    setModels(modelsCache.get(provider) ?? []);
    setError(null);
    setLoading(false);
    void load();
  }, [provider, load]);

  return { models, loading, error, load };
}

/** Mesma regra do backend (`valid_model_name`): nada de espaço nem começo com "-". */
export function isValidModelName(m: string): boolean {
  return m.length > 0 && m.length <= 200 && !m.startsWith("-") && /^[A-Za-z0-9._\-/:[\]#@+]+$/.test(m);
}

/**
 * Modelo que o item padrão resolve ("Opus 5 · 1M"), tirado da dica do item
 * marcado como `default`. Vazio enquanto a lista não carregou ou quando o
 * provedor não informa.
 */
export function defaultResolves(models: ModelInfo[]): string {
  const hint = models.find((m) => m.default)?.hint ?? "";
  const i = hint.indexOf(" — ");
  const which = i > 0 ? hint.slice(0, i).trim() : "";
  return which && which !== "o padrão da CLI" ? which : "";
}

export interface ProviderChoice {
  id: string;
  name: string;
}

export interface AgentModelPillProps {
  providers: ProviderChoice[];
  provider: string;
  onProvider(id: string): void;
  /** Troca de provedor bloqueada (turno em andamento, tarefa encerrada). */
  providerDisabled?: boolean;
  /** Por que o provedor não pode ser trocado agora (ou o que acontece ao trocar). */
  providerHint?: string;
  /** Modelo escolhido; "" = padrão da CLI. */
  model: string;
  onModel(model: string): void;
  disabled?: boolean;
  /** Dica do modelo (ex.: vale a partir do próximo turno). */
  modelHint?: string;
  /** Aviso no fim do menu (ex.: custo de trocar o modelo de uma conversa com histórico). */
  warning?: string | null;
}

/**
 * Pílula única "provedor · modelo": abre um menu com o agente (provedor) e o
 * modelo. Os modelos vêm da CLI; enquanto ela não responde aparece
 * "Carregando modelos…", em erro a mensagem e "Tentar de novo", e sempre dá
 * para digitar o nome de um modelo. `/modelo` abre este menu
 * (`[data-model-pill]`).
 */
export function AgentModelPill(props: AgentModelPillProps) {
  const { providers, provider, model, disabled } = props;
  const { models, load } = useModels(provider);
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement>(null);
  const close = useCallback((focus: boolean) => {
    setOpen(false);
    if (focus) btn.current?.focus();
  }, []);

  const providerName = providers.find((p) => p.id === provider)?.name ?? provider;
  const info = models.find((m) => !m.default && m.value === model);
  const modelLabel = model ? (info ? info.label + (info.badge ? ` · ${info.badge}` : "") : model) : "padrão";
  // Sem modelo escolhido: qual modelo o padrão resolve, se a lista já disse.
  const resolved = model ? "" : defaultResolves(models);

  return (
    <>
      <button
        ref={btn}
        type="button"
        className={`sel-btn sel-pill am-pill${open ? " open" : ""}`}
        data-model-pill=""
        aria-label={`Agente e modelo: ${providerName}, ${model || "padrão da CLI"}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={open ? undefined : `${providerName} · ${model || "Padrão da CLI"}\nClique para trocar o agente ou o modelo.`}
        disabled={disabled}
        onClick={() => (open ? close(true) : (setOpen(true), void load()))}
      >
        <Icon name="bot" size={12} />
        <span className="sel-label">
          <span className="am-prov">{providerName} · </span>
          <span className="am-model">
            {modelLabel}
            {resolved && <span className="am-model-resolved"> ({resolved})</span>}
          </span>
        </span>
        <svg className="sel-chev" width="10" height="10" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M6 9l6 6 6-6" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </button>
      <Popover anchor={btn} open={open} onClose={close} ariaLabel="Agente e modelo" width={340} className="am-pop">
        <AgentModelPanel {...props} onPicked={() => close(true)} />
      </Popover>
    </>
  );
}

/**
 * Conteúdo da escolha "agente · modelo": a lista de agentes e a de modelos.
 * Fica no menu da pílula e, sem o foco automático na busca, na seção
 * "Projeto e modelo" das opções da conversa.
 */
export function AgentModelPanel(props: AgentModelPillProps & { onPicked?(): void; autoFocus?: boolean }) {
  const { providers, provider, onProvider, providerDisabled, providerHint, model, onModel, disabled, modelHint, warning, onPicked, autoFocus = true } = props;
  const { models, loading, error, load } = useModels(provider);
  const pickModel = (m: string) => {
    if (m !== model) onModel(m);
    onPicked?.();
  };
  const pickProvider = (id: string) => {
    if (id !== provider) onProvider(id);
  };
  return (
    <>
      <div className="pop-sec">
        <div className="pop-title">Agente</div>
        {providerHint && <p className="pop-help">{providerHint}</p>}
        <div className="pop-list" role="radiogroup" aria-label="Agente">
          {providers.map((p) => (
            <button
              key={p.id}
              type="button"
              role="radio"
              aria-checked={p.id === provider}
              className={`sel-opt pop-opt${p.id === provider ? " cur" : ""}`}
              disabled={disabled || (providerDisabled && p.id !== provider)}
              onClick={() => pickProvider(p.id)}
            >
              <span className="sel-opt-label">{p.name}</span>
              {p.id === provider && <Check />}
            </button>
          ))}
        </div>
      </div>
      {disabled ? (
        <div className="pop-sec">
          <p className="pop-help">
            Modelo: <b>{model || "padrão da CLI"}</b>
          </p>
        </div>
      ) : (
        <ModelPicker
          models={models}
          loading={loading}
          error={error}
          model={model}
          modelHint={modelHint}
          autoFocus={autoFocus}
          onPick={pickModel}
          onRetry={() => void load(true)}
        />
      )}
      {warning && (
        <div className="sel-note sel-warn" role="note">
          {warning}
        </div>
      )}
    </>
  );
}

/** Sem acentos e sem caixa, para a busca. */
function fold(s: string): string {
  return s.normalize("NFD").replace(/[̀-ͯ]/g, "").toLowerCase();
}

/** A partir de quantos modelos a lista é agrupada por provedor. */
const GROUP_FROM = 12;

interface PickRow {
  key: string;
  /** Valor escolhido ("" = padrão da CLI). */
  value: string;
  label: string;
  hint: string;
  badge: string;
  group: string;
  /** Id técnico, só na dica do mouse. */
  id?: string;
  kind: "default" | "model" | "current" | "typed";
  invalid?: boolean;
}

interface ModelPickerProps {
  models: ModelInfo[];
  loading: boolean;
  error: string | null;
  model: string;
  modelHint?: string;
  /** Foco na busca ao aparecer (no menu da pílula, sim; dentro das opções, não). */
  autoFocus?: boolean;
  onPick(value: string): void;
  onRetry(): void;
}

/**
 * Seção "Selecione um modelo": busca fixa no topo (foco ao abrir; filtra por
 * nome, id, descrição e provedor, sem acentos nem caixa), lista em duas linhas
 * (nome em destaque, descrição abaixo), agrupada por provedor quando é grande.
 * Setas, PageUp/PageDown e Enter navegam; Esc fecha (o Popover cuida). Quando
 * o digitado não é um modelo da lista, oferece usá-lo como nome.
 */
function ModelPicker({ models, loading, error, model, modelHint, autoFocus = true, onPick, onRetry }: ModelPickerProps) {
  const [typed, setTyped] = useState("");
  const [active, setActive] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);
  const listId = useId();

  const typedName = typed.trim();
  const typedOk = isValidModelName(typedName);
  const searching = typedName.length > 0;

  const rows = useMemo<PickRow[]>(() => {
    const words = fold(typedName).split(/\s+/).filter(Boolean);
    const matches = (text: string) => words.every((w) => fold(text).includes(w));
    const def = models.find((m) => m.default);
    const list = models.filter((m) => !m.default);
    const out: PickRow[] = [];
    const defRow: PickRow = {
      key: "__default",
      value: "",
      label: def?.label ?? "Padrão da CLI",
      hint: def?.hint ?? "o padrão da CLI — usado quando nenhum é escolhido",
      badge: "",
      group: "",
      kind: "default",
    };
    if (matches(`${defRow.label} padrao default ${defRow.hint}`)) out.push(defRow);
    const grouped = list.length >= GROUP_FROM;
    for (const m of list) {
      if (!matches(`${m.label} ${m.value} ${m.hint} ${m.group} ${m.badge}`)) continue;
      out.push({
        key: m.value,
        value: m.value,
        label: m.label,
        // Agrupado, o provedor já está no cabeçalho do grupo.
        hint: grouped && m.hint === m.group ? "" : m.hint,
        badge: m.badge,
        group: grouped ? m.group : "",
        id: m.value,
        kind: "model",
      });
    }
    // O modelo em uso aparece mesmo fora da lista da CLI.
    if (!words.length && model && !list.some((m) => m.value === model)) {
      out.push({ key: "__current", value: model, label: model, hint: "em uso (fora da lista da CLI)", badge: "", group: "", kind: "current" });
    }
    if (typedName && !list.some((m) => m.value.toLowerCase() === typedName.toLowerCase())) {
      out.push({
        key: "__typed",
        value: typedName,
        label: `Usar “${typedName}”`,
        hint: typedOk ? "nome digitado, passado à CLI como está" : "nome inválido: sem espaços e sem começar com hífen",
        badge: "",
        group: "",
        kind: "typed",
        invalid: !typedOk,
      });
    }
    return out;
  }, [models, model, typedName, typedOk]);

  // Ao abrir ou filtrar: destaca o escolhido (sem busca) ou o primeiro resultado.
  useEffect(() => {
    const cur = rows.findIndex((r) => r.kind !== "typed" && r.value === model);
    setActive(searching ? 0 : Math.max(0, cur));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [typedName, models.length]);

  useEffect(() => {
    listRef.current?.querySelector(".am-opt.on")?.scrollIntoView({ block: "nearest" });
  }, [active, rows]);

  const choose = (r: PickRow | undefined) => {
    if (!r || r.invalid) return;
    onPick(r.value);
  };
  const optId = (i: number) => `${listId}-o${i}`;
  const at = Math.min(active, rows.length - 1);

  const onKey = (e: React.KeyboardEvent) => {
    const last = rows.length - 1;
    if (e.key === "ArrowDown") setActive((i) => (i >= last ? 0 : i + 1));
    else if (e.key === "ArrowUp") setActive((i) => (i <= 0 ? last : i - 1));
    else if (e.key === "PageDown") setActive((i) => Math.min(last, i + 8));
    else if (e.key === "PageUp") setActive((i) => Math.max(0, i - 8));
    else if (e.key === "Enter") choose(rows[at]);
    else return;
    e.preventDefault();
  };

  const items: React.ReactNode[] = [];
  let lastGroup = "";
  rows.forEach((r, i) => {
    if (r.group && r.group !== lastGroup) {
      items.push(
        <div key={`g-${r.group}`} className="am-group" role="presentation">
          {r.group}
        </div>,
      );
    }
    lastGroup = r.group;
    const selected = r.kind !== "typed" && r.value === model;
    items.push(
      <div
        key={r.key}
        id={optId(i)}
        role="option"
        aria-selected={selected}
        aria-disabled={r.invalid || undefined}
        title={r.id && r.id !== r.label ? `id: ${r.id}` : undefined}
        className={`sel-opt am-opt${i === at ? " on" : ""}${selected ? " cur" : ""}${r.invalid ? " off" : ""}`}
        onMouseEnter={() => setActive(i)}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => choose(r)}
      >
        <span className="am-opt-text">
          <span className="am-opt-name">
            <span className="am-opt-label">{r.label}</span>
            {r.badge && <span className="am-badge">{r.badge}</span>}
          </span>
          {r.hint && <span className="am-opt-hint">{r.hint}</span>}
        </span>
        {selected && <Check />}
      </div>,
    );
  });

  return (
    <div className="pop-sec am-models">
      <div className="pop-title">Selecione um modelo</div>
      {modelHint && <p className="pop-help">{modelHint}</p>}
      <input
        className="sel-search pop-input"
        placeholder="Buscar ou digitar um modelo…"
        aria-label="Buscar ou digitar o nome de um modelo"
        role="combobox"
        aria-expanded
        aria-controls={listId}
        aria-autocomplete="list"
        aria-activedescendant={rows.length ? optId(at) : undefined}
        value={typed}
        data-autofocus={autoFocus ? "" : undefined}
        spellCheck={false}
        onChange={(e) => setTyped(e.target.value)}
        onKeyDown={onKey}
      />
      <div ref={listRef} id={listId} className="am-list" role="listbox" aria-label="Modelos">
        {items}
        {!rows.length && !loading && <div className="sel-empty">Nenhum modelo encontrado.</div>}
        {loading && (
          <div className="pop-status" role="status">
            Carregando modelos…
          </div>
        )}
        {!loading && error && (
          <div className="pop-status pop-err" role="alert">
            <span>Não foi possível listar os modelos: {error}</span>
            <button type="button" className="pop-link" onClick={onRetry}>
              Tentar de novo
            </button>
          </div>
        )}
      </div>
    </div>
  );
}

function Check() {
  return (
    <svg className="sel-check" width="12" height="12" viewBox="0 0 24 24" aria-hidden="true">
      <path d="M5 12l5 5 9-10" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

// ------------------------------------------------------------- modo de trabalho

export const WORK_MODE_LABEL: Record<WorkMode, string> = {
  Isolated: "Isolado (cópia do projeto)",
  Direct: "Direto na pasta",
};

export const WORK_MODE_HELP: Record<WorkMode, string> = {
  Isolated:
    "Isolado: o agente trabalha numa cópia do projeto (git worktree) e você revisa antes de aplicar. A cópia só tem o que está commitado: pastas fora do git, arquivos ignorados (.env) e alterações não commitadas não aparecem para ele.",
  Direct:
    "Direto na pasta: o agente trabalha na própria pasta do projeto e enxerga tudo. As alterações valem na hora, sem etapa de aplicar ou descartar.",
};

/** Modo de trabalho padrão do projeto (preferência geral e do projeto), relido quando `rev` muda. */
export function useWorkModeInfo(project: Path | null, rev: unknown): WorkModeInfo | null {
  const [info, setInfo] = useState<WorkModeInfo | null>(null);
  useEffect(() => {
    setInfo(null);
    if (!project) return;
    let alive = true;
    api.workmodeGet(project).then(
      (i) => alive && setInfo(i),
      () => undefined,
    );
    return () => {
      alive = false;
    };
  }, [project, rev]);
  return info;
}

// ------------------------------------------------------------ opções da conversa

/** Rótulos e explicações do modo de acesso da conversa. */
export const ACCESS_LABEL: Record<AccessMode, string> = { plan: "Planejar", normal: "Normal", bypass: "Bypass" };
/** Uma linha no menu; o texto completo (`ACCESS_HELP`) fica no tooltip. */
const ACCESS_SHORT: Record<AccessMode, string> = {
  plan: "Só lê e propõe; no fim, \"Executar o plano\".",
  normal: "Edita sem perguntar; shell só com comandos permitidos.",
  bypass: "Qualquer comando, sem aprovação. Só nesta conversa.",
};

/** Uma linha no menu; o texto completo (`WORK_MODE_HELP`) fica no tooltip. */
const WORK_MODE_SHORT: Record<WorkMode, string> = {
  Isolated: "Numa cópia (worktree); você revisa e aplica.",
  Direct: "Na própria pasta; vale na hora.",
};

/** Ação pedida pelo painel de opções; a janela que o hospeda decide como cumprir. */
export type OpcoesPedido = "ramificar" | "mapa" | "servidores" | "configuracoes";

export interface ComposerOptionsProps {
  project: Path | null;
  taskId: TaskId | null;
  /** Tarefa da conversa (ações da sessão); ausente na conversa nova. */
  task?: Task | null;
  /** Modo de trabalho em vigor (o da tarefa, ou o escolhido para a conversa nova). */
  mode: WorkMode;
  /** Padrão do projeto para conversas novas (para marcar o que foge dele). */
  defaultMode: WorkMode;
  /** Conversa nova num repositório git: o modo pode ser escolhido. Fora disso, é fixo. */
  modeEditable: boolean;
  /** Projeto sem git (só existe "Direto na pasta"). */
  noGit?: boolean;
  onMode(mode: WorkMode): void;
  /** Modo de acesso da conversa (só com tarefa criada). */
  access?: AccessMode;
  onAccess?: (a: AccessMode) => void;
  /** Acesso fixo (chat geral): o texto aparece no lugar das opções. */
  accessLocked?: string;
  /**
   * "Resumir a resposta": resposta final curta e didática. Ausente (conversa
   * nova, ainda sem tarefa) esconde a seção — a opção é gravada por conversa.
   */
  brief?: boolean;
  onBrief?: (on: boolean) => void;
  /** Seção "Agente" (esforço, teto de custo, reserva); `extraChanged` = quantas fogem do padrão. */
  extra?: React.ReactNode;
  extraChanged?: number;
  extraSummary?: string;
  /** Escolha do projeto (só na conversa nova). */
  projectPicker?: React.ReactNode;
  /** Escolha do agente e do modelo (as mesmas regras da pílula da barra). */
  agent?: AgentModelPillProps;
  /** Ações da sessão e atalhos para outras telas. */
  onPedido?: (p: OpcoesPedido) => void;
  /** Erros das ações do painel (renomear, ramificar). */
  onError?: (msg: string | null) => void;
}

/** Seções recolhidas ou abertas, lembradas entre aberturas e entre janelas. */
const SECOES_KEY = "argus.opcoes.secoes";

function lerSecoes(): Record<string, boolean> {
  try {
    const v = JSON.parse(localStorage.getItem(SECOES_KEY) ?? "{}") as unknown;
    return v && typeof v === "object" ? (v as Record<string, boolean>) : {};
  } catch {
    return {};
  }
}

/** Seção do painel de opções com cabeçalho que recolhe; `resumo` aparece com ela fechada. */
function Secao(props: { id: string; titulo: string; resumo?: string; aberta?: boolean; children: React.ReactNode }) {
  const { id, titulo, resumo, aberta = true, children } = props;
  const [open, setOpen] = useState(() => lerSecoes()[id] ?? aberta);
  const corpo = useId();
  const alternar = () => {
    const v = !open;
    setOpen(v);
    try {
      localStorage.setItem(SECOES_KEY, JSON.stringify({ ...lerSecoes(), [id]: v }));
    } catch {
      // sem armazenamento: vale só enquanto o painel está aberto
    }
  };
  return (
    <div className={`pop-sec opt-sec${open ? "" : " fechada"}`}>
      <button type="button" className="opt-sec-h" aria-expanded={open} aria-controls={corpo} onClick={alternar}>
        <Icon name="chevronRight" size={12} className="opt-sec-chev" />
        <span className="pop-title">{titulo}</span>
        {!open && resumo && <span className="opt-sec-resumo">{resumo}</span>}
      </button>
      {open && (
        <div id={corpo} className="opt-sec-corpo">
          {children}
        </div>
      )}
    </div>
  );
}

/**
 * Botão de opções da conversa (ícone de ajustes): abre o painel de opções num
 * menu preso ao botão. O botão mostra quantas opções fogem do padrão. "Abrir
 * em janela" solta o mesmo painel numa janela flutuante (src/opcoes).
 */
export function ComposerOptions(props: ComposerOptionsProps) {
  const { project, taskId, mode, defaultMode, access = "normal", brief, extraChanged = 0, extraSummary } = props;
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement>(null);
  const aw = useAutoWork(project, taskId);
  const close = useCallback((focus: boolean) => {
    setOpen(false);
    if (focus) btn.current?.focus();
  }, []);

  const offMode = taskId == null && mode !== defaultMode;
  const changed = (offMode ? 1 : 0) + (aw.on ? 1 : 0) + (access !== "normal" ? 1 : 0) + (brief ? 1 : 0) + extraChanged;
  const summary = [
    mode === "Isolated" ? "isolado" : "direto na pasta",
    access === "normal" ? "edições automáticas" : `acesso ${ACCESS_LABEL[access]}`,
    aw.on ? `auto-work${aw.progress || " ligado"}` : null,
    brief ? "resposta resumida" : null,
    extraSummary || null,
  ]
    .filter(Boolean)
    .join(", ");

  const abrirJanela = () => {
    if (taskId == null) return;
    close(false);
    void api.opcoesAbrir(taskId).catch((e) => props.onError?.(errorMessage(e)));
  };

  return (
    <>
      <button
        ref={btn}
        type="button"
        className={`chat-ibtn opt-btn${changed ? " on" : ""}${open ? " open" : ""}`}
        aria-label={`Opções da conversa: ${summary}${changed ? ` (${changed} fora do padrão)` : ""}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        title={open ? undefined : `Opções da conversa: ${summary}`}
        onClick={() => (open ? close(true) : setOpen(true))}
      >
        <Icon name="sliders" size={15} />
        {changed > 0 && <span className="opt-count">{changed}</span>}
      </button>
      <Popover anchor={btn} open={open} onClose={close} ariaLabel="Opções da conversa" width={380} className="opt-pop">
        <div className="opt-topo">
          <span className="opt-topo-t">Opções da conversa</span>
          <button
            type="button"
            className="pop-link opt-janela"
            disabled={taskId == null}
            title={
              taskId == null
                ? "Disponível depois do primeiro envio: a janela mostra as opções de uma conversa que já existe."
                : "Abre este painel numa janela pequena, sempre no topo, que acompanha a conversa ativa."
            }
            onClick={abrirJanela}
          >
            <Icon name="expand" size={12} /> Abrir em janela
          </button>
        </div>
        <OpcoesPainel {...props} aw={aw} onFechar={() => close(false)} />
      </Popover>
    </>
  );
}

/**
 * Corpo do painel de opções: as seções, na ordem do menu. Usado no menu do
 * botão de ajustes e na janela flutuante.
 */
export function OpcoesPainel(props: ComposerOptionsProps & { aw: ReturnType<typeof useAutoWork>; onFechar?(): void }) {
  const {
    project,
    task,
    mode,
    defaultMode,
    modeEditable,
    noGit,
    onMode,
    access = "normal",
    onAccess,
    accessLocked,
    brief,
    onBrief,
    extra,
    extraSummary,
    projectPicker,
    agent,
    onPedido,
    onError,
    aw,
    onFechar,
  } = props;
  const [limitesAbertos, setLimitesAbertos] = useState(false);
  const pedir = (p: OpcoesPedido) => {
    if (p !== "ramificar") onFechar?.();
    onPedido?.(p);
  };

  return (
    <>
      {(projectPicker || agent) && (
        <Secao
          id="projeto-modelo"
          titulo={projectPicker ? "Projeto e modelo" : "Agente e modelo"}
          resumo={agent ? `${agent.providers.find((p) => p.id === agent.provider)?.name ?? agent.provider} · ${agent.model || "padrão"}` : undefined}
          aberta={false}
        >
          {projectPicker && <div className="pop-fields opt-campo">{projectPicker}</div>}
          {agent && <AgentModelPanel {...agent} autoFocus={false} />}
        </Secao>
      )}
      {task && onPedido && <AcoesSessao task={task} onPedido={pedir} onError={onError} />}
      {/* Sem projeto, modo de trabalho e auto-work não se aplicam: some a seção, fica uma dica. */}
      {!project && <p className="pop-help pop-note">Escolha o projeto em "Projeto e modelo" para definir o modo de trabalho e o auto-work.</p>}
      {project && (
        <Secao id="modo" titulo="Modo de trabalho" resumo={WORK_MODE_LABEL[mode]}>
          {modeEditable ? (
            <div className="pop-list" role="radiogroup" aria-label="Modo de trabalho">
              {(["Isolated", "Direct"] as WorkMode[]).map((m) => (
                <button
                  key={m}
                  type="button"
                  role="radio"
                  aria-checked={m === mode}
                  className={`sel-opt pop-opt pop-opt-tall${m === mode ? " cur" : ""}`}
                  onClick={() => onMode(m)}
                >
                  <span className="pop-opt-text">
                    <span className="sel-opt-label">
                      {WORK_MODE_LABEL[m]}
                      {m === defaultMode && <span className="pop-tag">padrão</span>}
                    </span>
                    <span className="pop-help">{WORK_MODE_SHORT[m]}</span>
                  </span>
                  {m === mode && <Check />}
                </button>
              ))}
            </div>
          ) : (
            <p className="pop-help" title={WORK_MODE_HELP[mode]}>
              <b>{WORK_MODE_LABEL[mode]}</b>
              {" · "}
              {noGit ? "o projeto não é um repositório git" : "fixo nesta conversa"}
            </p>
          )}
        </Secao>
      )}
      {/*
        * Seção própria, e não um campo da seção "Agente": a seção "Agente" só
        * aparece no claude (esforço, teto, reserva são opções da CLI dele), e
        * resumir a resposta é instrução no pedido — funciona em qualquer
        * provedor.
        */}
      {onBrief && (
        <Secao id="resposta" titulo="Resposta do agente" resumo={brief ? "resumida" : "livre"}>
          <div className="pop-row">
            <label
              className="pop-switch"
              title={
                "Pede ao agente que termine o turno em no máximo seis linhas, escrevendo para quem não acompanhou o passo a passo. " +
                "É instrução no pedido, não reescrita do texto pronto: não custa chamada, não atrasa o turno e não mexe em número nem em caminho de arquivo. " +
                "Vale a partir do próximo turno."
              }
            >
              <input type="checkbox" checked={!!brief} onChange={(e) => onBrief(e.target.checked)} />
              <span>{brief ? "Resumida: até seis linhas" : "Do tamanho que o agente achar"}</span>
            </label>
          </div>
        </Secao>
      )}
      {extra && (
        <Secao id="agente" titulo="Agente" resumo={extraSummary || "padrão"}>
          <div className="pop-fields">{extra}</div>
        </Secao>
      )}
      <Secao id="acesso" titulo="Acesso nesta conversa" resumo={accessLocked ? "fixo" : ACCESS_LABEL[access]}>
        {accessLocked ? (
          <p className="pop-help">{accessLocked}</p>
        ) : onAccess ? (
          <div className="pop-list" role="radiogroup" aria-label="Acesso nesta conversa">
            {(["plan", "normal", "bypass"] as AccessMode[]).map((a) => (
              <button
                key={a}
                type="button"
                role="radio"
                aria-checked={a === access}
                className={`sel-opt pop-opt pop-opt-tall${a === access ? " cur" : ""}`}
                onClick={() => {
                  if (a !== access) onAccess(a);
                }}
              >
                <span className="pop-opt-text">
                  <span className="sel-opt-label">
                    {ACCESS_LABEL[a]}
                    {a === "normal" && <span className="pop-tag">padrão</span>}
                    {a === "bypass" && <span className="pop-tag bypass-tag">perigoso</span>}
                  </span>
                  <span className="pop-help">{ACCESS_SHORT[a]}</span>
                </span>
                {a === access && <Check />}
              </button>
            ))}
          </div>
        ) : (
          <p className="pop-help">Conversa encerrada.</p>
        )}
        {/* O antigo "Modo de permissão" (só leitura) é o que vale no Normal: vira este atalho. */}
        {onPedido && (
          <button type="button" className="pop-link" onClick={() => pedir("configuracoes")}>
            Comandos permitidos
          </button>
        )}
      </Secao>
      {project && (
        <Secao id="autowork" titulo="Auto-work" resumo={aw.on ? `ligado${aw.progress}` : "desligado"}>
          <div className="pop-row">
            <label
              className="pop-switch"
              title={`Ao fim de cada turno, o Argus verifica as pendências e dispara novos turnos sozinho, dentro dos limites.${aw.detail ? ` ${aw.detail}` : ""}`}
            >
              <input type="checkbox" checked={aw.on} disabled={!aw.ready || aw.busy} onChange={() => void aw.toggle()} />
              <span>{aw.on ? `Ligado neste projeto${aw.progress ? ` (${aw.progress.trim()})` : ""}` : "Desligado neste projeto"}</span>
            </label>
            <button type="button" className="pop-link" aria-expanded={limitesAbertos} onClick={() => setLimitesAbertos((v) => !v)}>
              {limitesAbertos ? "Ocultar limites" : "Limites"}
            </button>
          </div>
          {limitesAbertos && (
            <div className="opt-limites">
              <p className="pop-help">Valem para todas as conversas deste projeto, como em Configurações.</p>
              <AutoWorkPanel project={project} soLimites />
            </div>
          )}
        </Secao>
      )}
      <Notificacoes />
    </>
  );
}

/** Ramificar, renomear, mapa de agentes e servidores de uma conversa já criada. */
function AcoesSessao({ task, onPedido, onError }: { task: Task; onPedido(p: OpcoesPedido): void; onError?(msg: string | null): void }) {
  const [renomeando, setRenomeando] = useState(false);
  const servidores = useApp((s) => s.servers.filter((x) => x.owner.kind === "Session" && x.owner.id === task.id).length);
  const ativo = isTaskActive(task.state);
  const falhar = (e: unknown) => onError?.(errorMessage(e));

  /** Grava o nome novo; vazio apaga o título e volta ao texto do primeiro pedido. */
  const gravarNome = async (valor: string) => {
    setRenomeando(false);
    if (valor.trim() === taskTitle(task)) return;
    try {
      await api.taskSetTitle(task.id, valor);
      await useApp.getState().refreshTasks();
      avisarOpcoes(task.id);
      onError?.(null);
    } catch (e) {
      falhar(e);
    }
  };

  // Mesma regra do menu da lista de sessões: devolve o último nome do titler;
  // se a conversa nunca teve um, pede ao titler.
  const nomeAutomatico = async () => {
    try {
      const voltou = await api.taskRestoreAutoTitle(task.id);
      if (!voltou && !ativo) await api.taskRetitle(task.id);
      await useApp.getState().refreshTasks();
      avisarOpcoes(task.id);
      onError?.(null);
    } catch (e) {
      falhar(e);
    }
  };

  return (
    <Secao id="acoes" titulo="Ações da sessão" resumo={taskTitle(task)}>
      {renomeando ? (
        <input
          autoFocus
          className="sel-search pop-input"
          aria-label={`Novo nome da sessão #${task.id}`}
          placeholder="Vazio volta ao texto do primeiro pedido"
          defaultValue={taskTitle(task)}
          onBlur={(e) => void gravarNome(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void gravarNome(e.currentTarget.value);
            // Escape só fecha a edição; o `blur` que vem junto não grava.
            if (e.key === "Escape") {
              e.stopPropagation();
              e.preventDefault();
              setRenomeando(false);
            }
          }}
        />
      ) : (
        <p className="pop-help opt-nome" title={taskTitle(task)}>
          <b>{taskTitle(task)}</b> · #{task.id}
        </p>
      )}
      <div className="opt-acoes">
        <button type="button" className="ui-btn g sm" onClick={() => setRenomeando(true)} disabled={renomeando}>
          <Icon name="pencil" size={12} /> Renomear
        </button>
        {task.title && !task.title_auto && (
          <button type="button" className="ui-btn g sm" onClick={() => void nomeAutomatico()}>
            Voltar ao nome automático
          </button>
        )}
        <button
          type="button"
          className="ui-btn g sm"
          disabled={!canFork(task)}
          title={
            canFork(task)
              ? "Abre uma cópia desta conversa em outra aba para testar outro caminho. A original continua como está (a pasta é a mesma)."
              : "Só no modo Direto na pasta, com a sessão da CLI aberta e o turno parado."
          }
          onClick={() => onPedido("ramificar")}
        >
          <Icon name="splitH" size={12} /> Ramificar
        </button>
        <button
          type="button"
          className="ui-btn g sm"
          title="Subagentes e tarefas em segundo plano desta sessão (painel direito)"
          onClick={() => onPedido("mapa")}
        >
          <Icon name="tree" size={12} /> Mapa de agentes
        </button>
        <button
          type="button"
          className="ui-btn g sm"
          title="Servidores iniciados por esta sessão"
          onClick={() => onPedido("servidores")}
        >
          <Icon name="server" size={12} /> {servidores === 0 ? "Servidores (nenhum)" : servidores === 1 ? "1 servidor" : `${servidores} servidores`}
        </button>
      </div>
    </Secao>
  );
}

/**
 * Som e aviso do fim do turno. Hoje são opções gerais (as mesmas de
 * Configurações › Aparência), não da conversa: o painel diz isso.
 */
function Notificacoes() {
  const cfg = useIlhaConfig();
  return (
    <Secao id="notificacoes" titulo="Notificações" resumo={cfg.som ? "som ligado" : "som desligado"} aberta={false}>
      <p className="pop-help">Valem para todas as conversas, não só para esta.</p>
      <div className="pop-row">
        <label className="pop-switch" title="Toca só quando nem o Argus nem a ilha estão em foco.">
          <input type="checkbox" checked={cfg.som} onChange={(e) => gravarConfig({ som: e.target.checked })} />
          <span>Som no fim do turno</span>
        </label>
      </div>
      <div className="pop-row">
        <label className="pop-switch" title="Escondida, a ilha fica numa faixa fina na borda; o aviso de fim de turno a abre sozinho por alguns segundos.">
          <input type="checkbox" checked={!cfg.ocultar} onChange={(e) => gravarConfig({ ocultar: !e.target.checked })} />
          <span>Ilha sempre visível</span>
        </label>
      </div>
      <p className="pop-help">O aviso de turno concluído, com falha ou parado aparece na ilha flutuante.</p>
    </Secao>
  );
}

// ------------------------------------------------------------ avisos de envio

/** O relatório tem algo que a cópia isolada não teria? */
export function hasGaps(r: IsolationReport): boolean {
  return r.untracked_total > 0 || r.ignored_total > 0 || r.modified_total > 0 || r.mentioned.length > 0;
}

function Group({ title, items, total }: { title: string; items: string[]; total: number }) {
  if (total === 0) return null;
  const MAX = 6;
  const shown = items.slice(0, MAX);
  return (
    <div className="cv-hold-group">
      <span className="cv-hold-label">
        {title} ({total})
      </span>
      <span className="cv-hold-items">
        {shown.map((p) => (
          <code key={p}>{p}</code>
        ))}
        {total > shown.length && <span className="cv-hold-more">e mais {total - shown.length}</span>}
      </span>
    </div>
  );
}

/** Aviso antes do envio no modo isolado: o que o agente não vai ver, com as duas saídas. */
export function IsolationHold(props: {
  report: IsolationReport;
  busy: boolean;
  onDirect(): void;
  onIsolated(): void;
  onCancel(): void;
}) {
  const { report, busy, onDirect, onIsolated, onCancel } = props;
  return (
    <div className="cv-hold" role="alertdialog" aria-label="O agente não vai ver tudo no modo isolado">
      <div className="cv-hold-head">
        <Icon name="alert" size={15} />
        <b>No modo Isolado o agente não vai ver parte do projeto</b>
        <button type="button" className="cv-hold-x" title="Cancelar e voltar a editar o pedido" aria-label="Cancelar" onClick={onCancel}>
          <Icon name="close" size={13} />
        </button>
      </div>
      <p>
        A cópia isolada só tem o que está commitado no git. O pedido ainda <b>não foi enviado</b>.
      </p>
      {report.mentioned.length > 0 && (
        <div className="cv-hold-cited">
          <span>
            {report.mentioned.length === 1 ? "O pedido cita um caminho que não existirá" : "O pedido cita caminhos que não existirão"} na
            cópia:
          </span>
          {report.mentioned.map((p) => (
            <code key={p}>{p}</code>
          ))}
        </div>
      )}
      <Group title="Fora do git" items={report.untracked} total={report.untracked_total} />
      <Group title="Ignorados pelo git" items={report.ignored} total={report.ignored_total} />
      <Group title="Alterações não commitadas" items={report.modified} total={report.modified_total} />
      <div className="cv-hold-actions">
        <button type="button" className="primary" disabled={busy} title={WORK_MODE_HELP.Direct} onClick={onDirect}>
          Usar Direto na pasta
        </button>
        <button type="button" disabled={busy} title="Envia assim mesmo: o agente trabalha só com o que está commitado" onClick={onIsolated}>
          Continuar isolado
        </button>
      </div>
    </div>
  );
}

/** Selo vermelho "Bypass": a conversa roda sem pedir aprovação (cabeçalho, aba e barra de status). */
export function BypassBadge({ compact = false }: { compact?: boolean }) {
  return (
    <span
      className={`bypass-badge${compact ? " compact" : ""}`}
      title="Bypass ligado nesta conversa: o agente roda sem pedir aprovação e sem a política de shell do Argus."
    >
      Bypass
    </span>
  );
}
