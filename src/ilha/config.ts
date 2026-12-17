/**
 * Configuração da ilha, guardada no localStorage. As duas janelas (principal e
 * ilha) têm a mesma origem, então a página de Configurações grava aqui e a
 * ilha recebe a mudança pelo evento `storage`, sem comando no Rust.
 */
import { useEffect, useState } from "react";

export type Borda = "top" | "bottom" | "left" | "right";
/** Nebulosa: espaço com estrelas. Spatial: o vidro do tema Vidro. OLED: pílula preta. */
export type Aparencia = "nebulosa" | "spatial" | "oled";
/** Cores da nebulosa: as do tema do Argus, as do VS Code (sempre) ou livres. */
export type CoresNebulosa = "tema" | "vscode" | "livre";
export type Intensidade = "suave" | "media" | "forte";

/** Opacidade das três nuvens da Nebulosa em cada intensidade (porcentagens prontas). */
export const ALFA_NEBULOSA: Record<Intensidade, readonly [string, string, string]> = {
  suave: ["20%", "18%", "13%"],
  media: ["34%", "30%", "22%"],
  forte: ["48%", "42%", "31%"],
};

export interface CoresLivres {
  c1: string;
  c2: string;
  fundo: string;
}

export interface IlhaConfig {
  /** Borda em que a ilha está encaixada. */
  borda: Borda;
  /** Centro da ilha ao longo da borda, de 0 a 1 da área útil do monitor. */
  frac: number;
  /** Nome do monitor; null = o da janela principal. */
  monitor: string | null;
  aparencia: Aparencia;
  cores: CoresNebulosa;
  livres: CoresLivres;
  intensidade: Intensidade;
  estrelas: boolean;
  /** Deriva lenta da nebulosa com a ilha aberta. */
  movimento: boolean;
  /** Som curto no fim de turno, só com o Argus e a ilha sem foco. */
  som: boolean;
  /** Fica escondida (só uma faixa na borda) até o mouse passar por cima. */
  ocultar: boolean;
}

export const ILHA_KEY = "argus.ilha";

export const LIVRES_PADRAO: CoresLivres = { c1: "#22c1c3", c2: "#fd6a9b", fundo: "#0d1020" };

export const ILHA_PADRAO: IlhaConfig = {
  borda: "top",
  frac: 0.5,
  monitor: null,
  aparencia: "nebulosa",
  cores: "tema",
  livres: LIVRES_PADRAO,
  intensidade: "media",
  estrelas: true,
  movimento: true,
  som: true,
  ocultar: true,
};

const BORDAS: Borda[] = ["top", "bottom", "left", "right"];
const APARENCIAS: Aparencia[] = ["nebulosa", "spatial", "oled"];
const CORES: CoresNebulosa[] = ["tema", "vscode", "livre"];
const INTENSIDADES: Intensidade[] = ["suave", "media", "forte"];
const HEX = /^#[0-9a-f]{6}$/i;

function livresDe(raw: unknown): CoresLivres {
  const r = (raw && typeof raw === "object" ? raw : {}) as Partial<Record<keyof CoresLivres, unknown>>;
  const cor = (v: unknown, padrao: string) => (typeof v === "string" && HEX.test(v) ? v.toLowerCase() : padrao);
  return { c1: cor(r.c1, LIVRES_PADRAO.c1), c2: cor(r.c2, LIVRES_PADRAO.c2), fundo: cor(r.fundo, LIVRES_PADRAO.fundo) };
}

/** Chave do tema do Argus (store/theme.ts); a ilha só lê, sem importar a store. */
export const TEMA_KEY = "argus.tema";
const TEMAS = ["bento", "oceano", "ciano", "ambar", "violeta", "vidro", "vscode"];

/** Tema do Argus gravado pela janela principal; sem escolha válida, o padrão dela. */
export function temaDoArgus(): string {
  try {
    const v = localStorage.getItem(TEMA_KEY);
    return v && TEMAS.includes(v) ? v : "bento";
  } catch {
    return "bento";
  }
}

export function lerConfig(): IlhaConfig {
  try {
    const raw = JSON.parse(localStorage.getItem(ILHA_KEY) ?? "null") as Partial<IlhaConfig> | null;
    if (!raw || typeof raw !== "object") return { ...ILHA_PADRAO };
    return {
      borda: BORDAS.includes(raw.borda as Borda) ? (raw.borda as Borda) : ILHA_PADRAO.borda,
      frac: typeof raw.frac === "number" && raw.frac >= 0 && raw.frac <= 1 ? raw.frac : ILHA_PADRAO.frac,
      monitor: typeof raw.monitor === "string" ? raw.monitor : null,
      aparencia: APARENCIAS.includes(raw.aparencia as Aparencia) ? (raw.aparencia as Aparencia) : ILHA_PADRAO.aparencia,
      cores: CORES.includes(raw.cores as CoresNebulosa) ? (raw.cores as CoresNebulosa) : ILHA_PADRAO.cores,
      livres: livresDe(raw.livres),
      intensidade: INTENSIDADES.includes(raw.intensidade as Intensidade) ? (raw.intensidade as Intensidade) : "media",
      estrelas: raw.estrelas !== false,
      movimento: raw.movimento !== false,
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
