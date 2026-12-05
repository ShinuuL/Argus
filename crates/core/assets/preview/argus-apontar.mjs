// argus-apontar: plugin Vite do Argus para o modo "Apontar" na aba Prévia.
//
// Copiado para `.argus/argus-apontar.mjs` pelo Argus. Ligue no vite.config:
//
//   import argusApontar from "./.argus/argus-apontar.mjs";
//   export default defineConfig({ plugins: [react(), argusApontar()] });
//
// Só age em `vite dev` (apply: "serve"): o build de produção sai igual.
// Sem dependência: usa o parser que o próprio Vite expõe aos plugins.
//
// Faz duas coisas:
// 1. Marca cada elemento HTML do JSX com `data-argus-src="arquivo:linha:coluna"`,
//    lendo a posição que o `jsxDEV` de desenvolvimento já recebe (Babel, SWC
//    ou esbuild). Vale no React 19, que não guarda mais `_debugSource`.
// 2. Injeta na página um cliente que, só quando a aba Prévia do Argus pede,
//    realça o elemento sob o cursor, engole o clique e devolve a descrição
//    dele à janela-mãe por `postMessage`. Fora de um iframe ele não faz nada.

export const VERSAO = 1;

export default function argusApontar() {
  let raiz = process.cwd();
  return {
    name: "argus-apontar",
    apply: "serve",
    enforce: "post",
    configResolved(c) {
      raiz = c.root;
    },
    transform(code, id) {
      const arquivo = id.split("?")[0];
      if (arquivo.includes("/node_modules/") || !/\.[jt]sx$/.test(arquivo) || !code.includes("jsxDEV")) return null;
      let ast;
      try {
        ast = this.parse(code);
      } catch {
        return null;
      }
      const rel = relativo(raiz, arquivo);
      // A posição vem do sourcemap combinado: o `lineNumber` do jsxDEV conta as
      // linhas do código que o esbuild recebeu, e com HMR o react-refresh já pôs
      // um preâmbulo na frente. O mapa leva a chamada ao `<elemento>` original.
      const original = posicaoOriginal(this, code);
      const insercoes = [];
      andar(ast, (n) => {
        if (n.type !== "CallExpression" || !/jsxDEV$/.test(nomeDe(n.callee))) return;
        const [tipo, props, , , fonte] = n.arguments;
        if (!tipo || tipo.type !== "Literal" || typeof tipo.value !== "string" || !/^[a-z]/.test(tipo.value)) return;
        if (!props || props.type !== "ObjectExpression" || !fonte || fonte.type !== "ObjectExpression") return;
        if (props.properties.some((p) => p.type === "Property" && chave(p) === "data-argus-src")) return;
        const doMapa = original(n.start);
        const linha = doMapa ? doMapa.linha : valorNum(fonte, "lineNumber");
        if (linha == null) return;
        const coluna = doMapa ? doMapa.coluna : (valorNum(fonte, "columnNumber") ?? 0);
        insercoes.push([props.start + 1, `"data-argus-src": ${JSON.stringify(`${rel}:${linha}:${coluna}`)}, `]);
      });
      if (insercoes.length === 0) return null;
      insercoes.sort((a, b) => b[0] - a[0]);
      let out = code;
      for (const [pos, txt] of insercoes) out = out.slice(0, pos) + txt + out.slice(pos);
      return { code: out, map: null };
    },
    transformIndexHtml() {
      return [{ tag: "script", attrs: { type: "module" }, children: `(${cliente.toString()})(${VERSAO});`, injectTo: "body" }];
    },
  };
}

/**
 * Posição no arquivo original (linha e coluna a partir de 1) de um índice do
 * código atual, pelo sourcemap combinado. Devolve null sem mapa ou sem trecho
 * mapeado na linha; aí vale o `lineNumber` do próprio jsxDEV.
 */
function posicaoOriginal(ctx, code) {
  let mapa = null;
  try {
    mapa = typeof ctx.getCombinedSourcemap === "function" ? ctx.getCombinedSourcemap() : null;
  } catch {
    mapa = null;
  }
  if (!mapa || typeof mapa.mappings !== "string" || !mapa.mappings) return () => null;
  const linhas = decodificar(mapa.mappings);
  const inicios = [0];
  for (let i = 0; i < code.length; i++) if (code.charCodeAt(i) === 10) inicios.push(i + 1);
  return (indice) => {
    let l = 0;
    let hi = inicios.length - 1;
    while (l < hi) {
      const m = (l + hi + 1) >> 1;
      if (inicios[m] <= indice) l = m;
      else hi = m - 1;
    }
    const col = indice - inicios[l];
    const segs = linhas[l];
    if (!segs || segs.length === 0) return null;
    let achado = null;
    for (const s of segs) {
      if (s[0] <= col) achado = s;
      else break;
    }
    return achado && achado.length >= 4 ? { linha: achado[2] + 1, coluna: achado[3] + 1 } : null;
  };
}

/** Decodifica o campo `mappings` (VLQ base64) em segmentos absolutos por linha gerada. */
function decodificar(mappings) {
  const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const linhas = [];
  let fonte = 0;
  let linhaO = 0;
  let colO = 0;
  for (const linha of mappings.split(";")) {
    const segs = [];
    let colG = 0;
    for (const seg of linha.split(",")) {
      if (!seg) continue;
      const nums = [];
      let valor = 0;
      let desloc = 0;
      for (const ch of seg) {
        const d = B64.indexOf(ch);
        valor += (d & 31) << desloc;
        if (d & 32) desloc += 5;
        else {
          nums.push(valor & 1 ? -(valor >> 1) : valor >> 1);
          valor = 0;
          desloc = 0;
        }
      }
      colG += nums[0];
      if (nums.length >= 4) {
        fonte += nums[1];
        linhaO += nums[2];
        colO += nums[3];
        segs.push([colG, fonte, linhaO, colO]);
      } else segs.push([colG]);
    }
    segs.sort((a, b) => a[0] - b[0]);
    linhas.push(segs);
  }
  return linhas;
}

function relativo(raiz, arquivo) {
  const r = raiz.replace(/\\/g, "/").replace(/\/$/, "");
  const a = arquivo.replace(/\\/g, "/");
  return a.startsWith(`${r}/`) ? a.slice(r.length + 1) : a;
}

function nomeDe(callee) {
  if (!callee) return "";
  if (callee.type === "Identifier") return callee.name;
  if (callee.type === "MemberExpression" && callee.property?.type === "Identifier") return callee.property.name;
  // (0, _jsxDEV)(…), forma comum na saída do SWC e do esbuild.
  if (callee.type === "SequenceExpression") return nomeDe(callee.expressions[callee.expressions.length - 1]);
  return "";
}

function chave(p) {
  return p.key?.type === "Identifier" ? p.key.name : p.key?.value;
}

function valorNum(obj, nome) {
  const p = obj.properties.find((q) => q.type === "Property" && chave(q) === nome);
  return p && p.value.type === "Literal" && typeof p.value.value === "number" ? p.value.value : null;
}

function andar(no, visita) {
  if (!no || typeof no.type !== "string") return;
  visita(no);
  for (const k in no) {
    if (k === "start" || k === "end" || k === "loc" || k === "range") continue;
    const v = no[k];
    if (Array.isArray(v)) for (const f of v) andar(f, visita);
    else if (v && typeof v === "object" && typeof v.type === "string") andar(v, visita);
  }
}

/**
 * Roda dentro do app do usuário. É serializada com `toString()`, então não
 * pode usar nada de fora dela.
 */
function cliente(versao) {
  if (window.parent === window) return;
  let mae = null; // origem da aba Prévia, conhecida no primeiro "ola"
  let desligar = null;

  const enviar = (msg) => mae && window.parent.postMessage({ argus: "apontar", ...msg }, mae);

  addEventListener("message", (e) => {
    // Só a janela-mãe manda; qualquer outro remetente é ignorado.
    if (e.source !== window.parent || !e.data || e.data.argus !== "apontar") return;
    const m = e.data;
    if (m.tipo === "ola") {
      mae = e.origin;
      enviar({ tipo: "pronto", versao });
    } else if (m.tipo === "ligar" && e.origin === mae && !desligar) {
      desligar = ligar(m.cores || {});
    } else if (m.tipo === "desligar" && e.origin === mae && desligar) {
      desligar();
      desligar = null;
    }
  });

  function seletorDe(el) {
    const parte = (x) => {
      if (x.id) return `#${x.id}`;
      const cls = [...x.classList].filter((c) => !/^(on|sel|open|active|hover)$/.test(c)).slice(0, 2);
      return x.tagName.toLowerCase() + cls.map((c) => `.${c}`).join("");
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

  /** Componente e arquivo pelo que o framework deixa no elemento em desenvolvimento. */
  function origemDe(el) {
    let src = el.closest("[data-argus-src]")?.getAttribute("data-argus-src") ?? null;
    let comp = null;
    const chaveFiber = Object.keys(el).find((k) => k.startsWith("__reactFiber$"));
    if (chaveFiber) {
      let f = el[chaveFiber];
      if (!src && f?._debugSource) src = `${f._debugSource.fileName}:${f._debugSource.lineNumber}:${f._debugSource.columnNumber ?? 0}`;
      while (f && !comp) {
        if (typeof f.type === "function") comp = f.type.displayName || f.type.name || null;
        else if (f.type && typeof f.type === "object" && (f.type.render || f.type.type)) {
          const t = f.type.render || f.type.type;
          comp = f.type.displayName || t.displayName || t.name || null;
        }
        f = f.return;
      }
    }
    let x = el;
    while (x && !comp && !x.__vueParentComponent && !x.__svelte_meta) x = x.parentElement;
    if (x?.__vueParentComponent) {
      const t = x.__vueParentComponent.type || {};
      comp = comp || t.name || t.__name || null;
      src = src || t.__file || null;
    }
    if (x?.__svelte_meta?.loc) {
      const l = x.__svelte_meta.loc;
      src = src || `${l.file}:${l.line + 1}:${l.column + 1}`;
    }
    return { src, comp };
  }

  function tokensDe(el) {
    const nomes = new Set();
    for (const folha of Array.from(document.styleSheets)) {
      let regras;
      try {
        regras = folha.cssRules;
      } catch {
        continue;
      }
      for (const r of Array.from(regras)) {
        if (!(r instanceof CSSStyleRule) || !/:root|\[data-theme|^html|^body/.test(r.selectorText)) continue;
        for (let i = 0; i < r.style.length; i++) if (r.style.item(i).startsWith("--")) nomes.add(r.style.item(i));
      }
    }
    if (nomes.size === 0) return [];
    const raiz = getComputedStyle(document.documentElement);
    const prova = document.createElement("span");
    prova.style.display = "none";
    document.body.appendChild(prova);
    const mapa = new Map();
    for (const n of nomes) {
      const bruto = raiz.getPropertyValue(n).trim();
      if (!bruto) continue;
      let chaveV = null;
      if (/^(#|rgb|hsl|oklch|oklab|color-mix)/.test(bruto)) {
        prova.style.color = "";
        prova.style.color = bruto;
        chaveV = `cor:${getComputedStyle(prova).color}`;
      } else if (/^\d+(\.\d+)?px$/.test(bruto)) chaveV = `px:${bruto}`;
      if (chaveV) mapa.set(chaveV, [...(mapa.get(chaveV) || []), n]);
    }
    prova.remove();
    const cs = getComputedStyle(el);
    const out = [];
    for (const [prop, rot] of [["color", "texto"], ["background-color", "fundo"], ["border-top-color", "borda"]]) {
      const v = cs.getPropertyValue(prop);
      if (!v || v === "rgba(0, 0, 0, 0)" || (prop === "border-top-color" && cs.borderTopWidth === "0px")) continue;
      const t = mapa.get(`cor:${v}`);
      out.push(`${rot}: ${t ? t.slice(0, 3).join(" / ") : `${v} (nenhum token)`}`);
    }
    for (const [prop, rot] of [["font-size", "fonte"], ["border-top-left-radius", "raio"]]) {
      const v = cs.getPropertyValue(prop);
      const t = v && v !== "0px" ? mapa.get(`px:${v}`) : null;
      if (t) out.push(`${rot}: ${t.slice(0, 3).join(" / ")} (${v})`);
    }
    return out;
  }

  function descrever(sob) {
    const alvo = sob.closest("[data-argus-src]") || sob;
    const r = alvo.getBoundingClientRect();
    const texto = (alvo.innerText || alvo.textContent || "").replace(/\s+/g, " ").trim();
    const { src, comp } = origemDe(alvo);
    return {
      src,
      comp,
      tag: alvo.tagName.toLowerCase(),
      seletor: seletorDe(alvo),
      texto: texto.length > 80 ? `${texto.slice(0, 79)}…` : texto,
      largura: Math.round(r.width),
      altura: Math.round(r.height),
      tokens: tokensDe(alvo),
      caixa: { x: r.left, y: r.top, w: r.width, h: r.height },
      endereco: location.pathname + location.search,
    };
  }

  function ligar(cores) {
    const destaque = cores.destaque || "Highlight";
    const sobreDestaque = cores.sobreDestaque || "HighlightText";
    const Z = "2147483646";
    const caixa = document.createElement("div");
    Object.assign(caixa.style, { position: "fixed", pointerEvents: "none", zIndex: Z, border: `2px solid ${destaque}`, borderRadius: "3px", display: "none" });
    const fundo = document.createElement("div");
    Object.assign(fundo.style, { position: "absolute", inset: "0", background: destaque, opacity: "0.15" });
    caixa.appendChild(fundo);
    const rotulo = document.createElement("div");
    Object.assign(rotulo.style, {
      position: "fixed", pointerEvents: "none", zIndex: Z, padding: "2px 6px", font: "12px ui-monospace, monospace",
      color: sobreDestaque, background: destaque, borderRadius: "3px", whiteSpace: "nowrap", display: "none",
    });
    document.documentElement.append(caixa, rotulo);
    let ocupado = false;

    const realcar = (x, y) => {
      const sob = document.elementFromPoint(x, y);
      const alvo = sob ? sob.closest("[data-argus-src]") || sob : null;
      if (!alvo || alvo === document.documentElement || alvo === document.body) {
        caixa.style.display = rotulo.style.display = "none";
        return;
      }
      const r = alvo.getBoundingClientRect();
      Object.assign(caixa.style, { display: "block", left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px` });
      const { src, comp } = origemDe(alvo);
      rotulo.textContent = `${comp || alvo.tagName.toLowerCase()}${src ? ` · ${src.replace(/^src\//, "")}` : ""}`;
      rotulo.style.display = "block";
      rotulo.style.left = `${Math.max(4, Math.min(r.left, innerWidth - rotulo.offsetWidth - 4))}px`;
      rotulo.style.top = `${r.top >= 24 ? r.top - 22 : r.bottom + 4}px`;
    };
    const mover = (e) => realcar(e.clientX, e.clientY);
    const engolir = (e) => {
      e.preventDefault();
      e.stopPropagation();
    };
    const clicar = (e) => {
      engolir(e);
      const sob = document.elementFromPoint(e.clientX, e.clientY);
      if (!sob || ocupado) return;
      const dados = descrever(sob);
      // O realce sai da frente antes de a mãe fotografar a janela.
      ocupado = true;
      caixa.style.visibility = rotulo.style.visibility = "hidden";
      requestAnimationFrame(() =>
        requestAnimationFrame(() => {
          enviar({ tipo: "apontado", dados });
          setTimeout(() => {
            ocupado = false;
            caixa.style.visibility = rotulo.style.visibility = "";
          }, 400);
        }),
      );
    };
    const tecla = (e) => {
      if (e.key !== "Escape" && e.key !== "Enter") return;
      engolir(e);
      parar();
      enviar({ tipo: "fim" });
      desligar = null;
    };
    const EVENTOS = [["mousemove", mover], ["pointerdown", engolir], ["mousedown", engolir], ["mouseup", engolir], ["click", clicar], ["keydown", tecla]];
    for (const [n, f] of EVENTOS) addEventListener(n, f, true);
    const parar = () => {
      for (const [n, f] of EVENTOS) removeEventListener(n, f, true);
      caixa.remove();
      rotulo.remove();
    };
    return parar;
  }
}
