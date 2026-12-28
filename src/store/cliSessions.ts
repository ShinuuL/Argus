//! Sessões da CLI do Claude, inclusive as abertas fora do Argus.
//!
//! O comando `claude agents --json --all` é local e não gasta token. Só consulta
//! com a janela visível, a cada 10 s; em segundo plano não há polling.

import { create } from "zustand";
import { api, type CliSession, type Project, type Task } from "@/api";

const INTERVALO_MS = 10_000;

/** Estado traduzido da CLI. Nunca inventa "Concluída" para valor desconhecido. */
export function estadoSessaoCli(s: CliSession): { label: string; tone?: "ok" | "warn" | "bad" | "info" } {
  const v = s.state ?? s.status ?? "";
  if (v === "busy" || v === "working") return { label: "Rodando", tone: "info" };
  if (v === "blocked") return { label: "Esperando você", tone: "warn" };
  if (v === "idle") return { label: "Ociosa" };
  return { label: "Sem resposta" };
}

function norm(p: string): string {
  return p.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
}

/** Liga o `cwd` da sessão ao projeto da pasta raiz aberta, se casar. */
export function projetoDaSessao(cwd: string, projetos: Project[]): Project | null {
  if (!cwd) return null;
  const alvo = norm(cwd);
  let melhor: Project | null = null;
  for (const p of projetos) {
    const base = norm(p.path);
    if (alvo === base || alvo.startsWith(base + "/")) {
      if (melhor === null || base.length > norm(melhor.path).length) melhor = p;
    }
  }
  return melhor;
}

/** Sessão que não casou com nenhuma conversa conhecida do Argus. */
export function ehExterna(s: CliSession, tasks: Task[]): boolean {
  if (!s.session_id) return false;
  return !tasks.some((t) => t.session_id === s.session_id);
}

interface CliSessionsState {
  sessions: CliSession[];
  carregando: boolean;
  erro: string | null;
  refresh: () => Promise<void>;
}

export const useCliSessions = create<CliSessionsState>()((set) => ({
  sessions: [],
  carregando: false,
  erro: null,
  refresh: async () => {
    set({ carregando: true });
    try {
      const sessions = await api.claudeSessionsList();
      set({ sessions, carregando: false, erro: null });
    } catch (e) {
      set({ carregando: false, erro: e instanceof Error ? e.message : String(e) });
    }
  },
}));

/** Liga o polling moderado, somente com a janela visível. Devolve o cleanup. */
export function startCliSessions(): () => void {
  let timer: number | undefined;
  let emVoar = false;

  const consultar = () => {
    if (emVoar || document.visibilityState !== "visible") return;
    emVoar = true;
    void useCliSessions.getState().refresh().finally(() => { emVoar = false; });
  };

  const agendar = () => {
    if (timer !== undefined) window.clearInterval(timer);
    timer = undefined;
    if (document.visibilityState === "visible") {
      consultar();
      timer = window.setInterval(consultar, INTERVALO_MS);
    }
  };

  document.addEventListener("visibilitychange", agendar);
  window.addEventListener("focus", consultar);
  agendar();
  return () => {
    if (timer !== undefined) window.clearInterval(timer);
    document.removeEventListener("visibilitychange", agendar);
    window.removeEventListener("focus", consultar);
  };
}
