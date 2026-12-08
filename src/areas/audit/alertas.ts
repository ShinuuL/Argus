/**
 * Alertas de falhas repetidas da auditoria (8.6): o core conta as falhas e a
 * interface só consulta. Uma consulta a cada 20 s, compartilhada entre a barra
 * de status e a área Auditoria.
 */
import { create } from "zustand";
import { api, isTauri, type AuditAlert } from "@/api";

const INTERVALO_MS = 20_000;

interface AlertasState {
  lista: AuditAlert[];
  atualizar(): Promise<void>;
  dispensar(): Promise<void>;
}

export const useAuditAlerts = create<AlertasState>((set) => ({
  lista: [],
  atualizar: async () => {
    try {
      set({ lista: await api.auditAlerts() });
    } catch {
      // Sem trilha nesta sessão: nada a avisar.
    }
  },
  dispensar: async () => {
    await api.auditAlertsDismiss();
    set({ lista: [] });
  },
}));

let timer: ReturnType<typeof setInterval> | null = null;

/** Liga a consulta periódica uma vez por janela. */
export function iniciarAlertas() {
  if (timer || !isTauri()) return;
  void useAuditAlerts.getState().atualizar();
  timer = setInterval(() => void useAuditAlerts.getState().atualizar(), INTERVALO_MS);
}
