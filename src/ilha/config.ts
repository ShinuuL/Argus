/**
 * Configuração da ilha, guardada no localStorage. As duas janelas (principal e
 * ilha) têm a mesma origem, então a página de Configurações grava aqui e a
 * ilha recebe a mudança pelo evento `storage`, sem comando no Rust.
 */
import { useEffect, useState } from "react";

export type Borda = "top" | "bottom" | "left" | "right";
export type Aparencia = "spatial" | "oled";

export interface IlhaConfig {
  /** Borda em que a ilha está encaixada. */
  borda: Borda;
  /** Centro da ilha ao longo da borda, de 0 a 1 da área útil do monitor. */
  frac: number;
  /** Nome do monitor; null = o da janela principal. */
  monitor: string | null;
  aparencia: Aparencia;
  /** Som curto no fim de turno, só com o Argus e a ilha sem foco. */
  som: boolean;
  /** Fica escondida (só uma faixa na borda) até o mouse passar por cima. */
  ocultar: boolean;
}

export const ILHA_KEY = "argus.ilha";

export const ILHA_PADRAO: IlhaConfig = { borda: "top", frac: 0.5, monitor: null, aparencia: "spatial", som: true, ocultar: true };

const BORDAS: Borda[] = ["top", "bottom", "left", "right"];

export function lerConfig(): IlhaConfig {
  try {
    const raw = JSON.parse(localStorage.getItem(ILHA_KEY) ?? "null") as Partial<IlhaConfig> | null;
    if (!raw || typeof raw !== "object") return { ...ILHA_PADRAO };
    return {
      borda: BORDAS.includes(raw.borda as Borda) ? (raw.borda as Borda) : ILHA_PADRAO.borda,
      frac: typeof raw.frac === "number" && raw.frac >= 0 && raw.frac <= 1 ? raw.frac : ILHA_PADRAO.frac,
      monitor: typeof raw.monitor === "string" ? raw.monitor : null,
      aparencia: raw.aparencia === "oled" ? "oled" : "spatial",
      som: raw.som !== false,
      ocultar: raw.ocultar !== false,
    };
  } catch {
    return { ...ILHA_PADRAO };
  }
}

export function gravarConfig(parcial: Partial<IlhaConfig>): IlhaConfig {
  const nova = { ...lerConfig(), ...parcial };
  try {
    localStorage.setItem(ILHA_KEY, JSON.stringify(nova));
  } catch {
    // sem armazenamento: vale só nesta abertura
  }
  // O evento `storage` só chega às *outras* janelas; esta avisa a si mesma.
  window.dispatchEvent(new CustomEvent("argus-ilha-config"));
  return nova;
}

/** Configuração atual, atualizada quando qualquer janela grava. */
export function useIlhaConfig(): IlhaConfig {
  const [cfg, setCfg] = useState(lerConfig);
  useEffect(() => {
    const reler = () => setCfg(lerConfig());
    const onStorage = (e: StorageEvent) => {
      if (e.key === ILHA_KEY || e.key === null) reler();
    };
    window.addEventListener("storage", onStorage);
    window.addEventListener("argus-ilha-config", reler);
    return () => {
      window.removeEventListener("storage", onStorage);
      window.removeEventListener("argus-ilha-config", reler);
    };
  }, []);
  return cfg;
}
