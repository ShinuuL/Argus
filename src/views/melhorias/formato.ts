/**
 * Documento de melhorias: o que o usuário escreve no editor, o texto
 * formatado para a IA e o HTML que exporta e reabre.
 *
 * O HTML exportado leva o documento inteiro num `<script type="application/json"
 * id="argus-melhorias">`: importar esse arquivo devolve o editor exatamente
 * como estava (textos, ordem e prints).
 */

export type Tipo = "bug" | "melhoria" | "funcao" | "paridade" | "outro";

export const TIPOS: { id: Tipo; rotulo: string; secao: string }[] = [
  { id: "bug", rotulo: "Bug", secao: "Bugs" },
  { id: "paridade", rotulo: "Paridade com a CLI", secao: "Paridade com a CLI" },
  { id: "melhoria", rotulo: "Melhoria", secao: "Melhorias" },
  { id: "funcao", rotulo: "Função nova", secao: "Funções novas" },
  { id: "outro", rotulo: "Outro", secao: "Outros pedidos" },
];

export interface Print {
  id: string;
  nome: string;
  /** `data:image/...;base64,...` */
  dataUrl: string;
  legenda: string;
}

export interface Item {
  id: string;
  tipo: Tipo;
  titulo: string;
  /** Problema (bug) ou objetivo (melhoria, função nova). */
  problema: string;
  esperado: string;
  prints: Print[];
}

export interface Doc {
  titulo: string;
  contexto: string;
  itens: Item[];
}

export const novoId = () => Math.random().toString(36).slice(2, 10);

export function itemVazio(tipo: Tipo = "bug"): Item {
  return { id: novoId(), tipo, titulo: "", problema: "", esperado: "", prints: [] };
}

export function docVazio(): Doc {
  return { titulo: "", contexto: "", itens: [itemVazio()] };
}

/**
 * Arruma o texto para a IA ler sem ambiguidade: tira espaço sobrando, junta
 * linhas em branco repetidas e padroniza marcadores de lista ("•", "*", "–")
 * como "- ".
 */
export function arrumar(texto: string): string {
  return texto
    .replace(/\r\n?/g, "\n")
    .split("\n")
    .map((l) => l.replace(/\s+$/, "").replace(/^(\s*)(?:[•●▪◦*–—]|-(?=\S))\s*/, "$1- "))
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

const rotulo = (t: Tipo) => TIPOS.find((x) => x.id === t)?.rotulo ?? "Outro";

/** Nome do arquivo de um print no pedido: `print-<seção>.<item>-<n>.<ext>`. */
export function nomeDoPrint(numero: string, n: number, p: Print): string {
  const ext = /^data:image\/(png|jpe?g|gif|webp|bmp)/i.exec(p.dataUrl)?.[1]?.toLowerCase().replace("jpeg", "jpg") ?? "png";
  return `print-${numero}-${n}.${ext}`;
}

/** Itens agrupados por tipo, na ordem das seções, com a numeração "seção.item". */
export function numerar(doc: Doc): { secao: string; n: number; itens: { numero: string; item: Item }[] }[] {
  const out: { secao: string; n: number; itens: { numero: string; item: Item }[] }[] = [];
  for (const t of TIPOS) {
    const itens = doc.itens.filter((i) => i.tipo === t.id && !itemEmBranco(i));
    if (!itens.length) continue;
    const n = out.length + 1;
    out.push({ secao: t.secao, n, itens: itens.map((item, k) => ({ numero: `${n}.${k + 1}`, item })) });
  }
  return out;
}

export function itemEmBranco(i: Item): boolean {
  return !i.titulo.trim() && !i.problema.trim() && !i.esperado.trim() && i.prints.length === 0;
}

/**
 * Texto para a IA: título, contexto e os itens por seção, cada um com tipo,
 * problema/objetivo, resultado esperado e os prints pelo nome do anexo.
 */
export function paraIA(doc: Doc): string {
  const partes: string[] = [];
  const titulo = doc.titulo.trim() || "Pedido de melhorias";
  partes.push(`# ${titulo}`);
  if (doc.contexto.trim()) partes.push(arrumar(doc.contexto));
  partes.push(
    "Cada item traz tipo, problema ou objetivo e resultado esperado. Os prints vão anexados com o nome indicado no item; use-os como evidência ao corrigir.",
  );
  for (const s of numerar(doc)) {
    partes.push(`## ${s.n}. ${s.secao}`);
    for (const { numero, item } of s.itens) {
      const linhas = [`### ${numero} ${item.titulo.trim() || "(sem título)"}`, `- Tipo: ${rotulo(item.tipo)}`];
      const prob = arrumar(item.problema);
      const esp = arrumar(item.esperado);
      const rotProb = item.tipo === "bug" ? "Problema" : "Objetivo";
      if (prob) linhas.push(prob.includes("\n") ? `- ${rotProb}:\n${recuar(prob)}` : `- ${rotProb}: ${prob}`);
      if (esp) linhas.push(esp.includes("\n") ? `- Esperado:\n${recuar(esp)}` : `- Esperado: ${esp}`);
      if (item.prints.length) {
        linhas.push("- Prints:");
        item.prints.forEach((p, k) => linhas.push(`  - ${nomeDoPrint(numero, k + 1, p)}${p.legenda.trim() ? `: ${p.legenda.trim()}` : ""}`));
      }
      partes.push(linhas.join("\n"));
    }
  }
  return partes.join("\n\n") + "\n";
}

const recuar = (t: string) =>
  t
    .split("\n")
    .map((l) => (l ? `  ${l}` : l))
    .join("\n");

/** Prints na ordem do texto, com o nome que o texto cita. */
export function printsNumerados(doc: Doc): { nome: string; print: Print }[] {
  return numerar(doc).flatMap((s) => s.itens.flatMap(({ numero, item }) => item.prints.map((p, k) => ({ nome: nomeDoPrint(numero, k + 1, p), print: p }))));
}

// ------------------------------------------------------------------ HTML

const esc = (s: string) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

/** Parágrafos e listas simples ("- ") de um texto já arrumado. */
function blocos(texto: string): string {
  const out: string[] = [];
  for (const bloco of arrumar(texto).split(/\n{2,}/)) {
    const linhas = bloco.split("\n");
    if (linhas.every((l) => /^\s*- /.test(l))) out.push(`<ul>${linhas.map((l) => `<li>${esc(l.replace(/^\s*- /, ""))}</li>`).join("")}</ul>`);
    else out.push(`<p>${linhas.map(esc).join("<br>")}</p>`);
  }
  return out.join("");
}

const CSS = `
:root{color-scheme:light dark;--fundo:#f7f8fa;--papel:#fff;--texto:#1d2330;--fraco:#5b6475;--linha:#dfe3ea;--destaque:#2b6cb0}
@media (prefers-color-scheme:dark){:root{--fundo:#0f141b;--papel:#161d27;--texto:#e6ebf2;--fraco:#9aa6b8;--linha:#283244;--destaque:#6fb1ff}}
*{box-sizing:border-box}body{margin:0;background:var(--fundo);color:var(--texto);font:15px/1.55 system-ui,-apple-system,"Segoe UI",sans-serif}
main{max-width:880px;margin:0 auto;padding:40px 24px 64px}h1{font-size:28px;margin:0 0 12px}h2{font-size:20px;margin:36px 0 12px;padding-bottom:6px;border-bottom:1px solid var(--linha)}
article{background:var(--papel);border:1px solid var(--linha);border-radius:12px;padding:18px 20px;margin:14px 0}h3{font-size:16px;margin:0 0 10px}
dl{margin:0;display:grid;grid-template-columns:max-content 1fr;gap:6px 14px}dt{color:var(--fraco);font-weight:600}dd{margin:0}dd p{margin:0 0 6px}dd ul{margin:0;padding-left:18px}
figure{margin:14px 0 0}figure img{max-width:100%;border:1px solid var(--linha);border-radius:8px}figcaption{color:var(--fraco);font-size:13px;margin-top:4px}
.contexto{color:var(--fraco)}.nota{color:var(--fraco);font-size:13px;margin-top:40px}code{font-family:ui-monospace,monospace;font-size:13px}
`;

/** HTML que abre sozinho no navegador e que o editor sabe reabrir. */
export function paraHtml(doc: Doc): string {
  const titulo = doc.titulo.trim() || "Pedido de melhorias";
  const corpo: string[] = [`<h1>${esc(titulo)}</h1>`];
  if (doc.contexto.trim()) corpo.push(`<div class="contexto">${blocos(doc.contexto)}</div>`);
  for (const s of numerar(doc)) {
    corpo.push(`<h2>${s.n}. ${esc(s.secao)}</h2>`);
    for (const { numero, item } of s.itens) {
      const rotProb = item.tipo === "bug" ? "Problema" : "Objetivo";
      const dl = [`<dt>Tipo</dt><dd>${esc(rotulo(item.tipo))}</dd>`];
      if (item.problema.trim()) dl.push(`<dt>${rotProb}</dt><dd>${blocos(item.problema)}</dd>`);
      if (item.esperado.trim()) dl.push(`<dt>Esperado</dt><dd>${blocos(item.esperado)}</dd>`);
      const figs = item.prints
        .map(
          (p, k) =>
            `<figure><img src="${esc(p.dataUrl)}" alt="${esc(p.legenda || p.nome)}"><figcaption><code>${esc(nomeDoPrint(numero, k + 1, p))}</code>${p.legenda.trim() ? ` · ${esc(p.legenda.trim())}` : ""}</figcaption></figure>`,
        )
        .join("");
      corpo.push(`<article><h3>${numero} ${esc(item.titulo.trim() || "(sem título)")}</h3><dl>${dl.join("")}</dl>${figs}</article>`);
    }
  }
  corpo.push(`<p class="nota">Gerado pelo Argus. Para continuar editando, importe este arquivo no módulo Melhorias.</p>`);
  // `<` escapado: o JSON não pode fechar o script antes da hora.
  const dados = JSON.stringify({ versao: 1, doc }).replace(/</g, "\\u003c");
  return `<!doctype html>
<html lang="pt-BR">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${esc(titulo)}</title>
<style>${CSS}</style>
</head>
<body>
<main>${corpo.join("\n")}</main>
<script type="application/json" id="argus-melhorias">${dados}</script>
</body>
</html>
`;
}

/** Lê o documento de um HTML exportado pelo editor. Erro com o motivo se não for um. */
export function deHtml(html: string): Doc {
  const m = /<script type="application\/json" id="argus-melhorias">([\s\S]*?)<\/script>/.exec(html);
  if (!m) throw new Error("Este HTML não foi exportado pelo módulo Melhorias (falta o bloco de dados).");
  let bruto: unknown;
  try {
    bruto = JSON.parse(m[1]);
  } catch {
    throw new Error("O bloco de dados do HTML está corrompido.");
  }
  const doc = (bruto as { doc?: unknown })?.doc as Partial<Doc> | undefined;
  if (!doc || !Array.isArray(doc.itens)) throw new Error("O bloco de dados do HTML não tem itens.");
  const texto = (v: unknown) => (typeof v === "string" ? v : "");
  const tipos = new Set(TIPOS.map((t) => t.id));
  return {
    titulo: texto(doc.titulo),
    contexto: texto(doc.contexto),
    itens: doc.itens.map((i: Partial<Item>) => ({
      id: novoId(),
      tipo: tipos.has(i?.tipo as Tipo) ? (i.tipo as Tipo) : "outro",
      titulo: texto(i?.titulo),
      problema: texto(i?.problema),
      esperado: texto(i?.esperado),
      prints: (Array.isArray(i?.prints) ? i.prints : [])
        .filter((p: Partial<Print>) => typeof p?.dataUrl === "string" && PRINT_VALIDO.test(p.dataUrl))
        .map((p: Partial<Print>) => ({ id: novoId(), nome: texto(p.nome) || "print.png", dataUrl: p.dataUrl as string, legenda: texto(p.legenda) })),
    })),
  };
}

/**
 * Print que o módulo aceita na importação: imagem raster em base64, como o
 * editor gera. SVG e `data:` sem base64 ficam de fora: o SVG pode levar script
 * e o `atob` falharia ao mandar para a conversa.
 */
const PRINT_VALIDO = /^data:image\/(png|jpe?g|gif|webp|bmp);base64,[A-Za-z0-9+/]+={0,2}$/i;

/** `data:` URL vira `File` para anexar na conversa. */
export function arquivoDoPrint(nome: string, dataUrl: string): File {
  const [cab, b64] = dataUrl.split(",", 2);
  const mime = /data:([^;]+)/.exec(cab)?.[1] ?? "image/png";
  const bin = atob(b64 ?? "");
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
  return new File([bytes], nome, { type: mime });
}
