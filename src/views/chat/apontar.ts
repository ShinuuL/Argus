/**
 * Modo "Apontar na tela": o usuário clica num elemento da janela do Argus e ele
 * vira contexto do pedido, com o arquivo, a linha e o componente que o
 * desenhou.
 *
 * O endereço vem dos atributos `data-argus-src` e `data-argus-comp`, que o
 * plugin de Babel de `vite.config.ts` grava em cada elemento no build. É o
 * mesmo caminho em desenvolvimento e no app instalado.
 *
 * O resto do que vai junto é o que o agente precisaria adivinhar: o texto
 * visível, um seletor curto, o tamanho e os tokens de tema efetivos — já que
 * `tokens.css` manda em todas as cores, um hex no pedido levaria o agente a
 * escrever hex no código.
 *
 * Enquanto aponta, todo clique é engolido (fase de captura) para não acionar o
 * botão clicado. Enter ou Esc terminam; a faixa no topo tem o mesmo botão.
 */

export interface Apontado {
  /** `src/…/arquivo.tsx:linha:coluna`, ou null fora do código do Argus. */
  src: string | null;
  comp: string | null;
  tag: string;
  seletor: string;
  texto: string;
  largura: number;
  altura: number;
  /** "propriedade → --token", só do que bateu com um token do tema. */
  tokens: string[];
  /** Caixa do elemento na janela, em px CSS: é o recorte da foto. */
  caixa: { x: number; y: number; w: number; h: number };
  /** Rota da página, quando o elemento veio do app do projeto (aba Prévia). */
  endereco?: string;
}

const Z = "2147483646";

/** Seletor curto: o elemento e até dois ancestrais, por id ou duas classes. */
function seletorDe(el: Element): string {
  const parte = (e: Element) => {
    if (e.id) return `#${e.id}`;
    const cls = [...e.classList].filter((c) => !/^(on|sel|open|active|hover)$/.test(c)).slice(0, 2);
    return e.tagName.toLowerCase() + cls.map((c) => `.${c}`).join("");
  };
  const partes = [parte(el)];
  let p = el.parentElement;
  while (p && partes.length < 3 && p !== document.body) {
    partes.unshift(parte(p));
    if (p.id) break;
    p = p.parentElement;
  }
  return partes.join(" > ");
}

/** Nomes dos tokens do tema, lidos das regras de `:root` e de tema das folhas de estilo. */
function nomesDeTokens(): string[] {
  const nomes = new Set<string>();
  for (const folha of Array.from(document.styleSheets)) {
    let regras: CSSRuleList;
    try {
      regras = folha.cssRules;
    } catch {
      continue; // folha de outra origem
    }
    for (const r of Array.from(regras)) {
      if (!(r instanceof CSSStyleRule) || !/:root|\[data-theme/.test(r.selectorText)) continue;
      for (let i = 0; i < r.style.length; i++) {
        const n = r.style.item(i);
        if (n.startsWith("--")) nomes.add(n);
      }
    }
  }
  return [...nomes];
}

/**
 * Valor computado → tokens que o produzem no tema atual. Cores passam por um
 * elemento de prova para sair no mesmo formato `rgb(…)` do `getComputedStyle`.
 */
function mapaDeTokens(): Map<string, string[]> {
  const raiz = getComputedStyle(document.documentElement);
  const prova = document.createElement("span");
  prova.style.display = "none";
  document.body.appendChild(prova);
  const mapa = new Map<string, string[]>();
  const pôr = (valor: string, nome: string) => {
    const v = mapa.get(valor) ?? [];
    v.push(nome);
    mapa.set(valor, v);
  };
  for (const nome of nomesDeTokens()) {
    const bruto = raiz.getPropertyValue(nome).trim();
    if (!bruto) continue;
    if (/^(#|rgb|hsl|oklch|color-mix)/.test(bruto)) {
      prova.style.color = "";
      prova.style.color = bruto;
      const rgb = getComputedStyle(prova).color;
      if (rgb) pôr(`cor:${rgb}`, nome);
    } else if (/^\d+(\.\d+)?px$/.test(bruto)) {
      pôr(`px:${bruto}`, nome);
    }
  }
  prova.remove();
  return mapa;
}

const PROPS_COR: [string, string][] = [
  ["color", "texto"],
  ["background-color", "fundo"],
  ["border-top-color", "borda"],
];
const PROPS_PX: [string, string][] = [
  ["font-size", "fonte"],
  ["border-top-left-radius", "raio"],
];

function tokensDe(el: Element, mapa: Map<string, string[]>): string[] {
  const cs = getComputedStyle(el);
  const out: string[] = [];
  for (const [prop, rot] of PROPS_COR) {
    const v = cs.getPropertyValue(prop);
    if (!v || v === "rgba(0, 0, 0, 0)" || (prop === "border-top-color" && cs.borderTopWidth === "0px")) continue;
    const t = mapa.get(`cor:${v}`);
    out.push(`${rot}: ${t ? t.slice(0, 3).join(" / ") : `${v} (nenhum token)`}`);
  }
  for (const [prop, rot] of PROPS_PX) {
    const v = cs.getPropertyValue(prop);
    if (!v || v === "0px") continue;
    const t = mapa.get(`px:${v}`);
    if (t) out.push(`${rot}: ${t.slice(0, 3).join(" / ")} (${v})`);
  }
  return out;
}

/** O elemento com endereço mais próximo: o próprio ou o ancestral mais perto. */
function comEndereco(el: Element | null): Element | null {
  return el?.closest("[data-argus-src]") ?? null;
}

function descrever(el: Element, mapa: Map<string, string[]>): Apontado {
  const alvo = comEndereco(el) ?? el;
  const r = alvo.getBoundingClientRect();
  const texto = ((alvo as HTMLElement).innerText ?? alvo.textContent ?? "").replace(/\s+/g, " ").trim();
  return {
    src: alvo.getAttribute("data-argus-src"),
    comp: alvo.getAttribute("data-argus-comp"),
    tag: alvo.tagName.toLowerCase(),
    seletor: seletorDe(alvo),
    texto: texto.length > 80 ? `${texto.slice(0, 79)}…` : texto,
    largura: Math.round(r.width),
    altura: Math.round(r.height),
    tokens: tokensDe(alvo, mapa),
    caixa: { x: r.left, y: r.top, w: r.width, h: r.height },
  };
}

/** Texto que vai ao agente, um elemento por bloco. */
export function textoDoApontado(a: Apontado): string {
  const linhas = [
    a.comp || a.src ? `Componente: ${a.comp ?? "?"}${a.src ? ` (${a.src})` : ""}` : "Componente: sem endereço no código",
    `Elemento: <${a.tag}>${a.texto ? ` com o texto "${a.texto}"` : ""}`,
    `Seletor: ${a.seletor}`,
    `Tamanho na tela: ${a.largura}×${a.altura} px`,
  ];
  if (a.tokens.length) linhas.push(`Tokens do tema em uso: ${a.tokens.join("; ")}`);
  return linhas.join("\n");
}

/**
 * Liga o modo apontar. `onPick` recebe cada elemento clicado; `onEnd`, o fim
 * (Enter, Esc ou o botão da faixa). Devolve a função que desliga na hora.
 */
export function apontar(opts: { onPick(a: Apontado): void | Promise<void>; onEnd(): void }): () => void {
  const mapa = mapaDeTokens();
  let escolhidos = 0;

  const caixa = document.createElement("div");
  Object.assign(caixa.style, {
    position: "fixed",
    pointerEvents: "none",
    zIndex: Z,
    border: "2px solid var(--accent)",
    background: "var(--accent-soft)",
    borderRadius: "3px",
    display: "none",
  } satisfies Partial<CSSStyleDeclaration>);
  const rotulo = document.createElement("div");
  Object.assign(rotulo.style, {
    position: "fixed",
    pointerEvents: "none",
    zIndex: Z,
    padding: "2px 6px",
    font: "12px var(--font-mono)",
    color: "var(--on-accent)",
    background: "var(--accent)",
    borderRadius: "3px",
    whiteSpace: "nowrap",
    display: "none",
  } satisfies Partial<CSSStyleDeclaration>);
  const faixa = document.createElement("div");
  faixa.setAttribute("role", "status");
  Object.assign(faixa.style, {
    position: "fixed",
    top: "8px",
    left: "50%",
    transform: "translateX(-50%)",
    zIndex: Z,
    display: "flex",
    alignItems: "center",
    gap: "10px",
    padding: "6px 8px 6px 12px",
    font: "13px var(--font-ui)",
    color: "var(--text)",
    background: "var(--bg-raised)",
    border: "1px solid var(--accent)",
    borderRadius: "var(--radius-pill)",
    boxShadow: "var(--shadow)",
  } satisfies Partial<CSSStyleDeclaration>);
  const aviso = document.createElement("span");
  const pronto = document.createElement("button");
  pronto.type = "button";
  pronto.textContent = "Concluir";
  Object.assign(pronto.style, {
    font: "inherit",
    padding: "2px 10px",
    color: "var(--on-accent)",
    background: "var(--accent)",
    border: "0",
    borderRadius: "var(--radius-pill)",
    cursor: "pointer",
  } satisfies Partial<CSSStyleDeclaration>);
  faixa.append(aviso, pronto);
  const atualizarAviso = () => {
    aviso.textContent = `Apontando: clique nos elementos · Enter ou Esc conclui${escolhidos ? ` · ${escolhidos} escolhido${escolhidos > 1 ? "s" : ""}` : ""}`;
  };
  atualizarAviso();
  document.body.append(caixa, rotulo, faixa);

  const nosso = (n: EventTarget | null) => n instanceof Node && faixa.contains(n);

  const realcar = (x: number, y: number) => {
    const sob = document.elementFromPoint(x, y);
    const alvo = sob && !nosso(sob) ? (comEndereco(sob) ?? sob) : null;
    if (!alvo) {
      caixa.style.display = rotulo.style.display = "none";
      return;
    }
    const r = alvo.getBoundingClientRect();
    Object.assign(caixa.style, { display: "block", left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px` });
    const comp = alvo.getAttribute("data-argus-comp");
    const src = alvo.getAttribute("data-argus-src");
    rotulo.textContent = comp || src ? `${comp ?? alvo.tagName.toLowerCase()}${src ? ` · ${src.replace(/^src\//, "")}` : ""}` : alvo.tagName.toLowerCase();
    rotulo.style.display = "block";
    rotulo.style.left = `${Math.max(4, Math.min(r.left, innerWidth - rotulo.offsetWidth - 4))}px`;
    rotulo.style.top = `${r.top >= 24 ? r.top - 22 : r.bottom + 4}px`;
  };

  const mover = (e: MouseEvent) => realcar(e.clientX, e.clientY);
  const engolir = (e: Event) => {
    if (nosso(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
  };
  const clicar = (e: MouseEvent) => {
    if (nosso(e.target)) return;
    e.preventDefault();
    e.stopPropagation();
    const sob = document.elementFromPoint(e.clientX, e.clientY);
    if (!sob || nosso(sob) || ocupado) return;
    const a = descrever(sob, mapa);
    escolhidos += 1;
    // O realce e a faixa saem da frente enquanto `onPick` fotografa a janela:
    // senão o recorte do elemento sairia com a moldura do próprio apontar.
    ocupado = true;
    const vis = [caixa, rotulo, faixa].map((n) => [n, n.style.visibility] as const);
    for (const [n] of vis) n.style.visibility = "hidden";
    const quadro = () => new Promise<void>((ok) => requestAnimationFrame(() => requestAnimationFrame(() => ok())));
    void quadro()
      .then(() => opts.onPick(a))
      .finally(() => {
        ocupado = false;
        for (const [n, v] of vis) n.style.visibility = v;
        atualizarAviso();
      });
  };
  let ocupado = false;
  const tecla = (e: KeyboardEvent) => {
    if (e.key !== "Escape" && e.key !== "Enter") return;
    e.preventDefault();
    e.stopPropagation();
    fim();
  };

  let ativo = true;
  const desligar = () => {
    if (!ativo) return;
    ativo = false;
    removeEventListener("mousemove", mover, true);
    removeEventListener("pointerdown", engolir, true);
    removeEventListener("mousedown", engolir, true);
    removeEventListener("mouseup", engolir, true);
    removeEventListener("click", clicar, true);
    removeEventListener("keydown", tecla, true);
    caixa.remove();
    rotulo.remove();
    faixa.remove();
  };
  const fim = () => {
    if (!ativo) return;
    desligar();
    opts.onEnd();
  };
  pronto.addEventListener("click", fim);

  addEventListener("mousemove", mover, true);
  addEventListener("pointerdown", engolir, true);
  addEventListener("mousedown", engolir, true);
  addEventListener("mouseup", engolir, true);
  addEventListener("click", clicar, true);
  addEventListener("keydown", tecla, true);
  return desligar;
}

/**
 * Recorta da foto da janela (PNG em base64, `window_snapshot`) a caixa do
 * elemento. A escala sai da própria foto: largura da imagem ÷ largura da
 * janela em px CSS cobre o zoom do sistema sem perguntar a ninguém.
 */
export async function recortar(pngBase64: string, caixa: Apontado["caixa"]): Promise<Blob> {
  const img = new Image();
  img.src = `data:image/png;base64,${pngBase64}`;
  await img.decode();
  const k = img.naturalWidth / window.innerWidth;
  const margem = 6;
  const x = Math.max(0, Math.floor((caixa.x - margem) * k));
  const y = Math.max(0, Math.floor((caixa.y - margem) * k));
  const w = Math.min(img.naturalWidth - x, Math.ceil((caixa.w + margem * 2) * k));
  const h = Math.min(img.naturalHeight - y, Math.ceil((caixa.h + margem * 2) * k));
  if (w <= 0 || h <= 0) throw new Error("o elemento está fora da janela");
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  c.getContext("2d")!.drawImage(img, x, y, w, h, 0, 0, w, h);
  return new Promise((ok, falha) => c.toBlob((b) => (b ? ok(b) : falha(new Error("recorte vazio"))), "image/png"));
}
