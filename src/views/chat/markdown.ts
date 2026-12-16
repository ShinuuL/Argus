/**
 * Markdown das respostas dos agentes: parágrafos, títulos, listas (com níveis),
 * tabelas, citações, blocos de código, `código`, **negrito**, *itálico* e
 * [links](url). Tudo é escapado antes: nenhum HTML vindo do texto chega à página,
 * por isso o resultado pode ir em `dangerouslySetInnerHTML`.
 */

import { highlightCode } from "./highlight";

export function esc(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]!);
}

/**
 * Arquivos que um link da conversa abre no programa do sistema (página montada
 * no navegador, imagem no visualizador). A mesma lista está em
 * `src-tauri/src/commands/system.rs` (`ABRIVEIS`), que é quem decide de fato.
 */
const OPENABLE = /\.(?:html?|png|jpe?g|gif|webp|svg|pdf)$/i;
/** Caminho solto no texto: absoluto (/..., C:\...), ./ ou ../, ou pasta/arquivo. */
const BARE_PATH = /(^|[\s([])((?:\/|\.{1,2}\/|[A-Za-z]:[\\/]|[\w.-]+\/)[^\s<>()\u0000\u0001]*?\.(?:html?|png|jpe?g|gif|webp|svg|pdf))(?=$|[\s).,;:!?\]])/gi;

/**
 * Nome solto sem pasta (`pagina.html`): vira link "a confirmar" (`data-check`).
 * Prosa cita nomes que não existem ("um index.html qualquer"); quem decide é o
 * `Markdown`, que confere na pasta da conversa e desfaz o link se não achar.
 */
const BARE_NAME = /(^|[\s([])(\w[\w-]*(?:\.[\w-]+)*\.(?:html?|png|jpe?g|gif|webp|svg|pdf))(?=$|[\s).,;:!?\]])/gi;

function isOpenablePath(p: string): boolean {
  return OPENABLE.test(p) && !/^[a-z][a-z0-9+.-]*:\/\//i.test(p.replace(/^file:\/\//i, ""));
}

function fileLink(path: string, label: string, check = false): string {
  return `<a class="chat-file" data-file="${path}"${check ? " data-check" : ""} title="Abrir ${path}">${label}</a>`;
}

/** Marcações de dentro da linha (o texto já vem escapado). */
function inline(s: string): string {
  const codes: string[] = [];
  const files: string[] = [];
  const keep = (html: string) => {
    files.push(html);
    return `\u0001${files.length - 1}\u0001`;
  };
  // o código primeiro, para nada dentro dele virar negrito ou link
  let out = s.replace(/`([^`\n]+)`/g, (_, c: string) => {
    codes.push(c);
    return `\u0000${codes.length - 1}\u0000`;
  });
  // links para arquivo antes da ênfase: um "_" no caminho não pode virar itálico
  out = out
    .replace(/\[([^\]\n]+)\]\(([^)\s]+)\)/g, (all, label: string, target: string) =>
      isOpenablePath(target) ? keep(fileLink(target, label)) : all,
    )
    .replace(BARE_PATH, (_, pre: string, path: string) => pre + keep(fileLink(path, path)))
    .replace(BARE_NAME, (_, pre: string, name: string) => pre + keep(fileLink(name, name, true)));
  out = out
    .replace(/\*\*([^*\n]+)\*\*/g, "<b>$1</b>")
    .replace(/(^|[^\w*])\*([^*\n]+)\*(?=[^\w*]|$)/g, "$1<i>$2</i>")
    .replace(/(^|[^\w])_([^_\n]+)_(?=[^\w]|$)/g, "$1<i>$2</i>")
    .replace(/\[([^\]\n]+)\]\((https?:\/\/[^)\s]+)\)/g, '<a href="$2" title="$2">$1</a>');
  return out
    .replace(/\u0001(\d+)\u0001/g, (_, i: string) => files[Number(i)])
    .replace(/\u0000(\d+)\u0000/g, (_, i: string) => {
      const c = codes[Number(i)];
      const path = c.replace(/:\d+(?::\d+)?$/, "");
      return isOpenablePath(path) ? fileLink(path, `<code>${c}</code>`) : `<code>${c}</code>`;
    });
}

const TABLE_SEP = /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/;

function cells(line: string): string[] {
  return line
    .trim()
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((c) => inline(c.trim()));
}

/** Listas: "- ", "* " ou "1. ", com níveis pelo recuo (2 espaços). */
function list(lines: string[]): string {
  let html = "";
  const stack: { indent: number; tag: string }[] = [];
  for (const line of lines) {
    const m = /^(\s*)([-*+]|\d+[.)])\s+([\s\S]*)$/.exec(line)!;
    const indent = m[1].replace(/\t/g, "  ").length;
    const tag = /\d/.test(m[2]) ? "ol" : "ul";
    while (stack.length && indent < stack[stack.length - 1].indent) html += `</li></${stack.pop()!.tag}>`;
    const top = stack[stack.length - 1];
    if (!top || indent > top.indent) {
      html += `<${tag}>`;
      stack.push({ indent, tag });
    } else {
      html += "</li>";
    }
    // linhas que continuam o item: texto corrido, ou citação ("> …") dentro dele
    const [first, ...more] = m[3].split("\n");
    let body = inline(first);
    const quote: string[] = [];
    for (const extra of more) {
      if (/^&gt;\s?/.test(extra)) quote.push(inline(extra.replace(/^&gt;\s?/, "")));
      else body += " " + inline(extra);
    }
    if (quote.length) body += `<blockquote>${quote.join("<br>")}</blockquote>`;
    html += `<li>${body}`;
  }
  while (stack.length) html += `</li></${stack.pop()!.tag}>`;
  return html;
}

const IS_ITEM = /^\s*([-*+]|\d+[.)])\s+/;

/** Texto (sem os blocos de código) em HTML de blocos. */
function blocks(text: string): string {
  const lines = esc(text).split("\n");
  const out: string[] = [];
  let para: string[] = [];
  const flush = () => {
    if (para.length) out.push(`<p>${para.map(inline).join("<br>")}</p>`);
    para = [];
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (!line.trim()) {
      flush();
      continue;
    }
    const h = /^(#{1,6})\s+(.*)$/.exec(line);
    if (h) {
      flush();
      const level = Math.min(6, h[1].length + 2);
      out.push(`<h${level}>${inline(h[2])}</h${level}>`);
      continue;
    }
    if (/^\s*(-{3,}|\*{3,}|_{3,})\s*$/.test(line)) {
      flush();
      out.push("<hr>");
      continue;
    }
    // tabela: cabeçalho | separador | linhas
    if (line.includes("|") && i + 1 < lines.length && TABLE_SEP.test(lines[i + 1])) {
      flush();
      const head = cells(line);
      let j = i + 2;
      const rows: string[][] = [];
      while (j < lines.length && lines[j].includes("|") && lines[j].trim()) rows.push(cells(lines[j++]));
      out.push(
        `<div class="chat-md-table"><table><thead><tr>${head.map((c) => `<th>${c}</th>`).join("")}</tr></thead><tbody>${rows
          .map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join("")}</tr>`)
          .join("")}</tbody></table></div>`,
      );
      i = j - 1;
      continue;
    }
    if (/^&gt;\s?/.test(line)) {
      flush();
      const quote: string[] = [];
      while (i < lines.length && /^&gt;\s?/.test(lines[i])) quote.push(lines[i++].replace(/^&gt;\s?/, ""));
      i--;
      out.push(`<blockquote>${quote.map(inline).join("<br>")}</blockquote>`);
      continue;
    }
    if (IS_ITEM.test(line)) {
      flush();
      const items: string[] = [];
      // itens e as linhas recuadas que continuam um item
      while (i < lines.length && (IS_ITEM.test(lines[i]) || (items.length && /^\s{2,}\S/.test(lines[i])))) {
        if (IS_ITEM.test(lines[i])) items.push(lines[i]);
        else items[items.length - 1] += "\n" + lines[i].trim();
        i++;
      }
      i--;
      out.push(list(items));
      continue;
    }
    para.push(line);
  }
  flush();
  return out.join("");
}

/** Linguagem válida para o rótulo do bloco (o resto da linha depois de ```). */
const LANG = /^[\w+#.-]{1,24}$/;

/** Um bloco de código, com o rótulo da linguagem e o botão de copiar. */
function codeBlock(info: string, code: string): string {
  const lang = LANG.test(info) ? info : "";
  return (
    `<div class="chat-code"><div class="chat-code-head"><span class="chat-code-lang">${esc(lang)}</span>` +
    `<button type="button" class="chat-copy" data-copy="code" title="Copiar o código">Copiar</button></div>` +
    `<pre><code>${highlightCode(code.replace(/\n$/, ""), lang)}</code></pre></div>`
  );
}

/**
 * Cerca de bloco de código: três crases **no começo da linha** (até 3 espaços
 * de recuo, como no CommonMark).
 *
 * A exigência de começo de linha não é detalhe. Antes isto era
 * `src.split(/```/)`, que partia em qualquer crase tripla do texto — inclusive
 * numa escrita no meio de uma frase, ou dentro de um trecho em `código`. Bastava
 * o agente citar o nome de um bloco no meio de um parágrafo para todo o resto da
 * resposta virar um bloco de código com destaque de sintaxe, até a próxima crase
 * tripla.
 */
const ABRE = /^ {0,3}```(.*)$/;
/** Cerca de fechamento: só as crases, sem rótulo depois. */
const FECHA = /^ {0,3}```\s*$/;

/**
 * Markdown em HTML seguro. O clique nos botões `.chat-copy` e nos links é
 * tratado por quem renderiza (ver `Markdown` em MessageView.tsx).
 */
export function md(src: string): string {
  const linhas = src.split("\n");
  const out: string[] = [];
  let prosa: string[] = [];
  const despeja = () => {
    if (prosa.length) out.push(blocks(prosa.join("\n")));
    prosa = [];
  };
  for (let i = 0; i < linhas.length; ) {
    const abre = ABRE.exec(linhas[i]);
    if (!abre) {
      prosa.push(linhas[i++]);
      continue;
    }
    despeja();
    i++;
    const corpo: string[] = [];
    while (i < linhas.length && !FECHA.test(linhas[i])) corpo.push(linhas[i++]);
    // Cerca sem fechamento (resposta ainda sendo escrita): vai até o fim.
    i++;
    out.push(codeBlock(abre[1].trim(), corpo.join("\n")));
  }
  despeja();
  return out.join("");
}
