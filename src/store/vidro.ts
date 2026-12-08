/**
 * Fundo do Vidro escolhido pelo usuário. Módulo sem efeitos colaterais: a ilha
 * importa daqui sem levar junto o tema e o zoom da janela principal.
 */
const HEX = /^#[0-9a-f]{6}$/i;

/*
 * Fundo do Vidro. A cor escolhida dá o matiz e a saturação; a luminosidade fica
 * travada em faixas escuras, então o texto (--text, quase branco) mantém
 * contraste AA sobre qualquer cor. A luz dourada do canto continua, que é a
 * assinatura do tema. A ilha lê a mesma chave e repinta pelo evento `storage`.
 */
export const VIDRO_KEY = "argus.vidro.cor";
/** Jade original: é o que "Restaurar" devolve (null = valores do tokens.css). */
export const VIDRO_PADRAO = "#10b981";
const VIDRO_VARS = ["--glass-canvas", "--glass-fill", "--glass-solid", "--bg", "--surface", "--surface-2", "--status-bg", "--vidro-tint"] as const;

export function storedVidro(): string | null {
  try {
    const v = localStorage.getItem(VIDRO_KEY);
    return v && HEX.test(v) ? v.toLowerCase() : null;
  } catch {
    return null;
  }
}

/** Matiz (0–360) e saturação (0–100) de uma cor #rrggbb. */
export function hueSat(hex: string): [number, number] {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  const d = max - min;
  if (d === 0) return [0, 0];
  const s = d / (1 - Math.abs(2 * l - 1));
  let h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  h *= 60;
  if (h < 0) h += 360;
  return [Math.round(h), Math.round(Math.min(1, s) * 100)];
}

/** Valores do Vidro derivados da cor; exportado para o teste de contraste. */
export function vidroVars(hex: string): Record<(typeof VIDRO_VARS)[number], string> {
  const [h, s0] = hueSat(hex);
  const s = Math.min(s0, 70);
  const h2 = (h + 18) % 360;
  const base = (sat: number, l: number) => `hsl(${h} ${Math.round(s * sat)}% ${l}%)`;
  return {
    "--glass-canvas": [
      `radial-gradient(circle at 14% 18%, hsl(${h} ${s}% 45% / 0.3), transparent 38%)`,
      "radial-gradient(circle at 86% 84%, rgba(232, 185, 49, 0.18), transparent 36%)",
      `radial-gradient(circle at 72% 8%, hsl(${h2} ${s}% 50% / 0.14), transparent 30%)`,
      `linear-gradient(135deg, hsl(${h} ${Math.round(s * 0.6)}% 4.5%) 0%, hsl(${h} ${Math.round(s * 0.5)}% 7.5%) 52%, hsl(${h2} ${Math.round(s * 0.45)}% 8.5%) 100%)`,
    ].join(", "),
    "--glass-fill": `hsl(${h} ${Math.round(s * 0.45)}% 10% / 0.52)`,
    "--glass-solid": `hsl(${h} ${Math.round(s * 0.5)}% 6.5% / 0.94)`,
    "--bg": base(0.5, 6.5),
    "--surface": base(0.45, 10),
    "--surface-2": base(0.4, 13.5),
    "--status-bg": `hsl(${h} ${Math.round(s * 0.5)}% 4.5% / 0.55)`,
    "--vidro-tint": `hsl(${h} ${s}% 45%)`,
  };
}

/** Aplica o fundo escolhido; fora do Vidro (ou sem cor) volta ao tokens.css. */
export function applyVidro(theme: string, hex: string | null): void {
  const style = document.documentElement.style;
  if (theme !== "vidro" || !hex) {
    for (const v of VIDRO_VARS) style.removeProperty(v);
    return;
  }
  for (const [k, v] of Object.entries(vidroVars(hex))) style.setProperty(k, v);
}
