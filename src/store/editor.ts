import { create } from "zustand";
import { api, errorMessage, type Path } from "@/api";
import { useApp } from "./app";

/**
 * Configurações do editor (Monaco), em duas camadas: global (localStorage,
 * vale para todos os projetos) e por projeto (`.argus/editor.json`, vence o
 * global). Cada camada guarda só o que foi mudado; o resto é o padrão.
 */

export type AutoSave = "off" | "afterDelay" | "onFocusChange" | "onWindowChange";

export interface EditorSettings {
  /** null: segue a fonte do código escolhida em Aparência. */
  fontSize: number | null;
  /** "": a fonte padrão do editor. */
  fontFamily: string;
  fontLigatures: boolean;
  autoSave: AutoSave;
  autoSaveDelay: number;
  formatOnSave: boolean;
  tabSize: number;
  insertSpaces: boolean;
  detectIndentation: boolean;
  wordWrap: "off" | "on" | "wordWrapColumn" | "bounded";
  minimap: boolean;
  lineNumbers: "on" | "relative" | "off";
  renderWhitespace: "none" | "selection" | "trailing" | "all";
  bracketGuides: boolean;
  cursorStyle: "line" | "block" | "underline";
  cursorBlinking: "blink" | "smooth" | "phase" | "solid";
  smoothScrolling: boolean;
}

export type EditorKey = keyof EditorSettings;
export type EditorLayer = Partial<EditorSettings>;

export const EDITOR_DEFAULTS: EditorSettings = {
  fontSize: null,
  fontFamily: "",
  fontLigatures: false,
  autoSave: "off",
  autoSaveDelay: 1000,
  formatOnSave: false,
  tabSize: 4,
  insertSpaces: true,
  detectIndentation: true,
  wordWrap: "off",
  minimap: true,
  lineNumbers: "on",
  renderWhitespace: "selection",
  bracketGuides: true,
  cursorStyle: "line",
  cursorBlinking: "blink",
  smoothScrolling: false,
};

const STORAGE_KEY = "argus.editor";

/** Faixas aceitas para os números; fora delas o valor é descartado. */
export const EDITOR_LIMITS: Partial<Record<EditorKey, [number, number]>> = {
  fontSize: [8, 40],
  autoSaveDelay: [200, 60000],
  tabSize: [1, 8],
};

const CHOICES: Partial<Record<EditorKey, readonly string[]>> = {
  autoSave: ["off", "afterDelay", "onFocusChange", "onWindowChange"],
  wordWrap: ["off", "on", "wordWrapColumn", "bounded"],
  lineNumbers: ["on", "relative", "off"],
  renderWhitespace: ["none", "selection", "trailing", "all"],
  cursorStyle: ["line", "block", "underline"],
  cursorBlinking: ["blink", "smooth", "phase", "solid"],
};

/** Mantém só chaves conhecidas com valor do tipo certo (arquivo editado à mão, versão antiga). */
export function cleanLayer(raw: unknown): EditorLayer {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(raw as Record<string, unknown>)) {
    if (!(k in EDITOR_DEFAULTS)) continue;
    const key = k as EditorKey;
    const def = EDITOR_DEFAULTS[key];
    const choices = CHOICES[key];
    const lim = EDITOR_LIMITS[key];
    if (choices) {
      if (typeof v === "string" && choices.includes(v)) out[k] = v;
    } else if (lim) {
      if (typeof v === "number" && Number.isFinite(v) && v >= lim[0] && v <= lim[1]) out[k] = Math.round(v);
    } else if (typeof def === "boolean") {
      if (typeof v === "boolean") out[k] = v;
    } else if (typeof def === "string") {
      if (typeof v === "string") out[k] = v.slice(0, 300);
    }
  }
  return out as EditorLayer;
}

function loadGlobal(): EditorLayer {
  try {
    return cleanLayer(JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "{}"));
  } catch {
    return {};
  }
}

function saveGlobal(layer: EditorLayer): void {
  try {
    if (Object.keys(layer).length === 0) localStorage.removeItem(STORAGE_KEY);
    else localStorage.setItem(STORAGE_KEY, JSON.stringify(layer));
  } catch {
    // sem armazenamento: vale só nesta abertura
  }
}

/** Chave de caminho: barras normais e minúsculas (o Windows não diferencia). */
const pathKey = (p: Path) => p.replace(/[\\/]+/g, "/").replace(/\/$/, "").toLowerCase();

/** Projeto (da lista aberta) que contém o arquivo; o mais fundo, se houver aninhados. */
export function projectOf(file: Path | null | undefined): Path | null {
  if (!file) return null;
  const f = pathKey(file);
  let best: Path | null = null;
  for (const p of useApp.getState().projects) {
    const k = pathKey(p.path);
    if ((f === k || f.startsWith(`${k}/`)) && (!best || k.length > pathKey(best).length)) best = p.path;
  }
  return best;
}

interface EditorSettingsState {
  global: EditorLayer;
  /** Camada de cada projeto já lida, pela chave do caminho. */
  projects: Record<string, EditorLayer>;
  /** Erro da última gravação ou leitura do arquivo do projeto. */
  error: string | null;
  dialogOpen: boolean;
  /** Projeto que o diálogo mostra no escopo "Este projeto". */
  dialogProject: Path | null;
  openDialog(project?: Path | null): void;
  closeDialog(): void;
  /** Lê `.argus/editor.json` do projeto uma vez (as próximas chamadas voltam na hora). */
  ensureProject(project: Path | null): Promise<void>;
  /** `value` undefined: volta ao padrão nesta camada. */
  setGlobal<K extends EditorKey>(key: K, value: EditorSettings[K] | undefined): void;
  setProject<K extends EditorKey>(project: Path, key: K, value: EditorSettings[K] | undefined): void;
  resetGlobal(): void;
  resetProject(project: Path): void;
}

const loading = new Map<string, Promise<void>>();

function without<K extends EditorKey>(layer: EditorLayer, key: K, value: EditorSettings[K] | undefined): EditorLayer {
  const next: EditorLayer = { ...layer };
  if (value === undefined) delete next[key];
  else next[key] = value;
  return next;
}

export const useEditorSettings = create<EditorSettingsState>()((set, get) => {
  const writeProject = (project: Path, layer: EditorLayer) => {
    const k = pathKey(project);
    set((s) => ({ projects: { ...s.projects, [k]: layer }, error: null }));
    const body = Object.keys(layer).length === 0 ? "" : `${JSON.stringify(layer, null, 2)}\n`;
    api.editorSettingsWrite(project, body).catch((e) => set({ error: errorMessage(e) }));
  };
  return {
    global: loadGlobal(),
    projects: {},
    error: null,
    dialogOpen: false,
    dialogProject: null,
    openDialog: (project) => {
      const p = project === undefined ? (useApp.getState().selected ?? null) : project;
      void get().ensureProject(p);
      set({ dialogOpen: true, dialogProject: p, error: null });
    },
    closeDialog: () => set({ dialogOpen: false }),
    ensureProject: (project) => {
      if (!project) return Promise.resolve();
      const k = pathKey(project);
      if (k in get().projects) return Promise.resolve();
      let p = loading.get(k);
      if (!p) {
        p = api
          .editorSettingsRead(project)
          .then(
            (text) => {
              let layer: EditorLayer = {};
              try {
                layer = text.trim() ? cleanLayer(JSON.parse(text)) : {};
              } catch {
                set({ error: `.argus/editor.json de ${project} não é JSON válido; o projeto segue o global.` });
              }
              set((s) => ({ projects: { ...s.projects, [k]: layer } }));
            },
            (e) => {
              set((s) => ({ projects: { ...s.projects, [k]: {} }, error: errorMessage(e) }));
            },
          )
          .finally(() => loading.delete(k));
        loading.set(k, p);
      }
      return p;
    },
    setGlobal: (key, value) => {
      const next = without(get().global, key, value);
      saveGlobal(next);
      set({ global: next });
    },
    setProject: (project, key, value) => {
      writeProject(project, without(get().projects[pathKey(project)] ?? {}, key, value));
    },
    resetGlobal: () => {
      saveGlobal({});
      set({ global: {} });
    },
    resetProject: (project) => writeProject(project, {}),
  };
});

/** Camada do projeto já lida (vazia enquanto não leu ou sem projeto). */
export function projectLayer(project: Path | null, s = useEditorSettings.getState()): EditorLayer {
  return project ? (s.projects[pathKey(project)] ?? {}) : {};
}

/** Valor final: padrão, por cima o global, por cima o do projeto. */
export function effectiveEditor(project: Path | null, s = useEditorSettings.getState()): EditorSettings {
  return { ...EDITOR_DEFAULTS, ...s.global, ...projectLayer(project, s) };
}
