#!/usr/bin/env node
/**
 * Sanitiza um texto longo antes de virar prompt do Stitch.
 *
 * O Stitch recebe o pedido inteiro, não o projeto: código, caminhos, logs,
 * histórico e credenciais só gastam contexto e podem vazar o que não deve
 * sair da máquina. Este script faz o corte determinístico e mede o tamanho
 * (o resumo vai para stderr, o texto limpo para stdout):
 *
 *   node scripts/prompt-stitch.mjs briefing.md > /tmp/prompt.txt
 *   node scripts/prompt-stitch.mjs --limite 1200 briefing.md
 *
 * Ele NÃO resume: tira o ruído e mostra quanto sobrou. A compressão para a
 * essência (produto, tela, regiões, estilo) é a parte do agente, guiada pela
 * skill `stitch-prompt`.
 */
import { readFileSync } from "node:fs";

const args = process.argv.slice(2);
let limite = 1500;
let arquivo = null;
for (let i = 0; i < args.length; i++) {
  const a = args[i];
  if (a === "--limite" || a === "-l") limite = Number(args[++i]) || limite;
  else if (a === "--help" || a === "-h") {
    console.log("uso: node scripts/prompt-stitch.mjs [--limite N] [arquivo]");
    process.exit(0);
  } else if (!a.startsWith("-")) arquivo = a;
}

const bruto = arquivo ? readFileSync(arquivo, "utf8") : readFileSync(0, "utf8");
const removidos = {};
const cortou = (nome, antes, depois) => {
  if (antes === depois) return depois;
  removidos[nome] = (removidos[nome] ?? 0) + 1;
  return depois;
};

let t = bruto;

// Cercas de código inteiras e `trechos inline`: o Stitch desenha tela, não lê código.
t = t.replace(/```[\s\S]*?```/g, (m) => cortou("blocos de código", m, "\n"));
t = t.replace(/~~~[\s\S]*?~~~/g, (m) => cortou("blocos de código", m, "\n"));
t = t.replace(/`[^`\n]+`/g, (m) => cortou("código inline", m, ""));

// Linhas de log, stack trace e saída de terminal.
t = t
  .split("\n")
  .filter((l) => {
    const s = l.trim();
    const ruido =
      /level=(INFO|WARN|WARNING|ERROR|DEBUG|TRACE)/.test(s) ||
      /^timestamp=/.test(s) ||
      /^\s*at\s+\S+.*\(/.test(s) ||
      /^\d{4}-\d\d-\d\dT\d\d:\d\d/.test(s) ||
      /^\[(?:\d+\/\d+)\]/.test(s);
    if (ruido) removidos["linhas de log"] = (removidos["linhas de log"] ?? 0) + 1;
    return !ruido;
  })
  .join("\n");

// Segredos e identificadores de contato.
t = t.replace(/\b(?:sk|pk|ghp|gho|ghs|xox[baprs])[-_][A-Za-z0-9_-]{12,}\b/g, (m) => cortou("chaves", m, "<chave>"));
t = t.replace(/\bAIza[0-9A-Za-z_-]{20,}\b/g, (m) => cortou("chaves", m, "<chave>"));
t = t.replace(/\b[Bb]earer\s+[A-Za-z0-9._~+/-]{12,}=*/g, (m) => cortou("tokens", m, "Bearer <token>"));
t = t.replace(/\b(?:api[_-]?key|token|senha|password|secret)\s*[:=]\s*["']?[^\s"']{6,}/gi, (m) => cortou("chave=valor", m, "<segredo>"));
t = t.replace(/\b[\w.+-]+@[\w-]+\.[\w.]+\b/g, (m) => cortou("e-mails", m, "<email>"));

// Caminhos e URLs: o Stitch não precisa saber onde o arquivo mora. Vêm antes
// do corte de strings longas, senão um caminho vira "<valor>" pela metade.
t = t.replace(/\b(?:https?|ws|wss|file):\/\/\S+/gi, (m) => cortou("URLs", m, "<url>"));
t = t.replace(/(?:[A-Za-z]:\\|\/home\/|\/tmp\/|\/usr\/|~\/)[^\s"')]+/g, (m) => cortou("caminhos", m, "<pasta>"));
t = t.replace(/\b[\w.-]+\/[\w./-]+\.(?:rs|ts|tsx|js|jsx|mjs|json|toml|md|css|html|py|qml)\b/g, (m) => cortou("caminhos", m, "<arquivo>"));
t = t.replace(/\b[A-Za-z0-9+/_-]{40,}={0,2}\b/g, (m) => cortou("strings longas", m, "<valor>"));

// Sobras de formatação.
t = t.replace(/[ \t]+/g, " ");
t = t.replace(/ ?\n ?/g, "\n");
t = t.replace(/\n{3,}/g, "\n\n").trim();

const antes = bruto.length;
const depois = t.length;
const resumo = Object.entries(removidos)
  .map(([k, n]) => `${k}: ${n}`)
  .join(" · ");
console.error(`prompt-stitch: ${antes} → ${depois} caracteres${resumo ? ` (${resumo})` : ""}; limite ${limite}${depois > limite ? " — PASSOU, encurte à mão" : " — ok"}`);
process.stdout.write(`${t}\n`);
