/**
 * Encaixe da ilha nas bordas, em pixels físicos. Funções puras: recebem o
 * monitor e devolvem onde a janela fica, para o Rust só aplicar.
 */
import type { Borda } from "./config";

export interface Monitor {
  name: string | null;
  scale: number;
  position: [number, number];
  size: [number, number];
  work_position: [number, number];
  work_size: [number, number];
}

export interface Geometria {
  x: number;
  y: number;
  largura: number;
  altura: number;
}

/** Tamanhos lógicos (px CSS) de cada estado. */
export const TAMANHOS = {
  horizontal: { oculta: [180, 6], compacta: [520, 58], expandida: [520, 468] },
  vertical: { oculta: [6, 180], compacta: [64, 264], expandida: [380, 560] },
} as const;

export const MARGEM = 12;

export function vertical(borda: Borda): boolean {
  return borda === "left" || borda === "right";
}

function limitar(v: number, min: number, max: number): number {
  return max < min ? min : Math.min(max, Math.max(min, v));
}

/**
 * Posição e tamanho da ilha encaixada em `borda`, centrada em `frac` da borda.
 * Expandida, `conteudo` (altura em px CSS) é a do conteúdo; o tamanho da tabela vira teto.
 */
export type Estado = "oculta" | "compacta" | "expandida";

export function posicionar(m: Monitor, borda: Borda, frac: number, estado: Estado, conteudo?: number): Geometria {
  const escala = m.scale > 0 ? m.scale : 1;
  const expandida = estado === "expandida";
  const [lw, teto] = TAMANHOS[vertical(borda) ? "vertical" : "horizontal"][estado];
  const lh = expandida && conteudo ? Math.min(teto, Math.max(120, Math.ceil(conteudo))) : teto;
  const [wx, wy] = m.work_position;
  const [ww, wh] = m.work_size;
  // Escondida, a faixa encosta na borda: é onde o mouse para quando é jogado até lá.
  const margem = estado === "oculta" ? 0 : Math.round(MARGEM * escala);
  const largura = Math.min(Math.round(lw * escala), ww - 2 * margem);
  const altura = Math.min(Math.round(lh * escala), wh - 2 * margem);
  let x: number;
  let y: number;
  if (vertical(borda)) {
    x = borda === "left" ? wx + margem : wx + ww - largura - margem;
    y = limitar(Math.round(wy + frac * wh - altura / 2), wy + margem, wy + wh - altura - margem);
  } else {
    y = borda === "top" ? wy + margem : wy + wh - altura - margem;
    x = limitar(Math.round(wx + frac * ww - largura / 2), wx + margem, wx + ww - largura - margem);
  }
  return { x, y, largura, altura };
}

/**
 * Moldura fixa (Linux): a janela do tamanho da ilha aberta, encostada na
 * borda, onde a ilha muda de estado só pelo CSS. Mudar o tamanho da janela a
 * cada estado deixava áreas sem pintar no WebKitGTK transparente.
 */
export function moldura(m: Monitor, borda: Borda, frac: number): Geometria {
  const escala = m.scale > 0 ? m.scale : 1;
  const vert = vertical(borda);
  const t = TAMANHOS[vert ? "vertical" : "horizontal"];
  const lw = Math.max(t.oculta[0], t.compacta[0], t.expandida[0]);
  const lh = Math.max(t.oculta[1], t.compacta[1], t.expandida[1]);
  const [wx, wy] = m.work_position;
  const [ww, wh] = m.work_size;
  const margem = Math.round(MARGEM * escala);
  // A margem da borda fica dentro da moldura (a faixa escondida encosta nela);
  // a do outro eixo fica fora, como na ilha solta.
  const largura = Math.min(Math.round(lw * escala) + (vert ? margem : 0), ww - (vert ? 0 : 2 * margem));
  const altura = Math.min(Math.round(lh * escala) + (vert ? 0 : margem), wh - (vert ? 2 * margem : 0));
  let x: number;
  let y: number;
  if (vert) {
    x = borda === "left" ? wx : wx + ww - largura;
    y = limitar(Math.round(wy + frac * wh - altura / 2), wy + margem, wy + wh - altura - margem);
  } else {
    y = borda === "top" ? wy : wy + wh - altura;
    x = limitar(Math.round(wx + frac * ww - largura / 2), wx + margem, wx + ww - largura - margem);
  }
  return { x, y, largura, altura };
}

/** Retângulo da ilha dentro da moldura, em px CSS, sem sair dela. */
export function dentroDaMoldura(m: Monitor, ilha: Geometria, mold: Geometria): Geometria {
  const escala = m.scale > 0 ? m.scale : 1;
  const largura = Math.min(ilha.largura, mold.largura);
  const altura = Math.min(ilha.altura, mold.altura);
  const x = limitar(ilha.x - mold.x, 0, mold.largura - largura);
  const y = limitar(ilha.y - mold.y, 0, mold.altura - altura);
  return { x: x / escala, y: y / escala, largura: largura / escala, altura: altura / escala };
}

/** Monitor que contém o ponto; fora de todos, o de centro mais próximo. */
export function monitorDoPonto(lista: Monitor[], px: number, py: number): Monitor | null {
  const dentro = lista.find(
    (m) => px >= m.position[0] && px < m.position[0] + m.size[0] && py >= m.position[1] && py < m.position[1] + m.size[1],
  );
  if (dentro) return dentro;
  let melhor: Monitor | null = null;
  let dist = Infinity;
  for (const m of lista) {
    const cx = m.position[0] + m.size[0] / 2;
    const cy = m.position[1] + m.size[1] / 2;
    const d = (cx - px) ** 2 + (cy - py) ** 2;
    if (d < dist) {
      dist = d;
      melhor = m;
    }
  }
  return melhor;
}

/** Borda mais próxima do centro da janela solta e onde ela fica ao longo da borda. */
export function encaixar(m: Monitor, g: Geometria): { borda: Borda; frac: number } {
  const cx = g.x + g.largura / 2;
  const cy = g.y + g.altura / 2;
  const [wx, wy] = m.work_position;
  const [ww, wh] = m.work_size;
  const dist: [Borda, number][] = [
    ["top", cy - wy],
    ["bottom", wy + wh - cy],
    ["left", cx - wx],
    ["right", wx + ww - cx],
  ];
  dist.sort((a, b) => a[1] - b[1]);
  const borda = dist[0][0];
  const frac = vertical(borda) ? (cy - wy) / wh : (cx - wx) / ww;
  return { borda, frac: limitar(frac, 0, 1) };
}
