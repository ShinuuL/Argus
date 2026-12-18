#!/usr/bin/env node
// Lê a memória do Argus: o índice inteiro, só as notas que interessam a um
// projeto, ou uma nota específica. Também confere o formato (`--conferir`).
//
// A memória vive em `<raiz>/_Argus/`: `Memoria.md` é o índice (uma linha por
// nota) e `Memoria/*.md` são as notas, com frontmatter `tipo`, `projetos` e
// `atualizado` (AAAA-MM-DD). O agente deve ler o índice no início da sessão e
// abrir só as notas que o pedido exigir.
//
// Uso:
//   node scripts/memoria-indice.mjs
//   node scripts/memoria-indice.mjs --projeto Argus
//   node scripts/memoria-indice.mjs --nota estilos-ui-e-mockups-na-previa
//   node scripts/memoria-indice.mjs --conferir
//   node scripts/memoria-indice.mjs --conferir --json
//   node scripts/memoria-indice.mjs --corrigir
//
// `--raiz` aceita a raiz do workspace (onde está `_Argus`) ou a própria pasta
// `_Argus`; sem ela, procura `_Argus` a partir da pasta atual para cima.
// Sem dependência: só Node.

import fs from 'node:fs';
import path from 'node:path';

function argumento(nome, padrao) {
  const i = process.argv.indexOf(nome);
  return i >= 0 && process.argv[i + 1] ? process.argv[i + 1] : padrao;
}
const temFlag = (nome) => process.argv.includes(nome);

function acharVault(inicio) {
  let atual = path.resolve(inicio);
  for (;;) {
    if (path.basename(atual) === '_Argus') return path.dirname(atual);
    if (fs.existsSync(path.join(atual, '_Argus'))) return atual;
    const pai = path.dirname(atual);
    if (pai === atual) return null;
    atual = pai;
  }
}

function limpar(v) {
  return String(v)
    .trim()
    .replace(/^["']|["']$/g, '')
    .replace(/^\[\[|\]\]$/g, '')
    .trim();
}

// Uma nota: frontmatter mínimo (tipo, projetos, atualizado) e o começo do corpo.
function lerNota(vault, nome) {
  const arquivo = path.join(vault, '_Argus', 'Memoria', `${nome}.md`);
  if (!fs.existsSync(arquivo)) return null;
  let texto = fs.readFileSync(arquivo, 'utf8');
  const bom = texto.charCodeAt(0) === 0xfeff;
  if (bom) texto = texto.slice(1);
  texto = texto.replace(/\r\n/g, '\n');
  const nota = { nome, arquivo, bom, temFront: false, tipo: '', projetos: [], temProjetos: false, atualizado: '', resumo: '', corpo: texto };
  if (texto.startsWith('---\n')) {
    const fim = texto.indexOf('\n---', 4);
    if (fim >= 0) {
      nota.temFront = true;
      const fm = texto.slice(4, fim);
      nota.corpo = texto.slice(fim + 4).replace(/^[-\s]+/, '');
      let chave = '';
      for (const linha of fm.split('\n')) {
        const t = linha.trim();
        if (!t || t.startsWith('#')) continue;
        if (t.startsWith('- ') && chave) {
          if (chave === 'projetos') {
            nota.temProjetos = true;
            nota.projetos.push(limpar(t.slice(2)));
          }
          continue;
        }
        const corte = t.indexOf(':');
        if (corte < 0) continue;
        chave = t.slice(0, corte).trim();
        const valor = t.slice(corte + 1).trim();
        if (!valor) continue;
        if (chave === 'tipo') nota.tipo = limpar(valor);
        else if (chave === 'atualizado') nota.atualizado = limpar(valor);
        else if (chave === 'projetos') {
          nota.temProjetos = true;
          nota.projetos = valor
            .replace(/^\[|\]$/g, '')
            .split(',')
            .map(limpar)
            .filter(Boolean);
        }
      }
    }
  }
  nota.resumo =
    nota.corpo
      .split('\n')
      .map((l) => l.trim().replace(/^#+/, '').trim())
      .find(Boolean) || '';
  if (nota.resumo.length > 160) nota.resumo = `${nota.resumo.slice(0, 157)}...`;
  return nota;
}

function nomesDeNotas(vault) {
  const dir = path.join(vault, '_Argus', 'Memoria');
  if (!fs.existsSync(dir)) return [];
  return fs
    .readdirSync(dir)
    .filter((f) => f.toLowerCase().endsWith('.md'))
    .map((f) => f.slice(0, -3))
    .sort((a, b) => a.localeCompare(b));
}

// O índice: `- [[nome]]: resumo em uma frase`.
function lerIndice(vault) {
  const arquivo = path.join(vault, '_Argus', 'Memoria.md');
  const entradas = new Map();
  const problemas = [];
  if (!fs.existsSync(arquivo)) {
    return { arquivo, existe: false, entradas, problemas: [`falta o índice ${arquivo}`] };
  }
  const texto = fs.readFileSync(arquivo, 'utf8');
  texto.split(/\r?\n/).forEach((linha, i) => {
    const l = linha.trim();
    if (!l.startsWith('- [[')) return;
    const m = l.match(/^- \[\[([^\]]+)\]\](?::\s*(.*))?$/);
    if (!m) {
      problemas.push(`Memoria.md:${i + 1}: linha malformada: ${l.slice(0, 80)}`);
      return;
    }
    const nome = m[1].trim();
    const resumo = (m[2] || '').trim();
    if (entradas.has(nome)) problemas.push(`Memoria.md:${i + 1}: ${nome} aparece mais de uma vez`);
    else entradas.set(nome, { nome, resumo, linha: i + 1 });
    if (!resumo) problemas.push(`Memoria.md:${i + 1}: ${nome} sem descrição`);
  });
  return { arquivo, existe: true, entradas, problemas };
}

const TIPOS = ['projeto', 'decisao', 'referencia', 'preferencia', 'fato', 'aprendizado', 'conhecimento'];
const dataValida = (s) => /^\d{4}-\d{2}-\d{2}$/.test(s) && !Number.isNaN(Date.parse(`${s}T00:00:00`));

// `referência`/`decisão` viram `referencia`/`decisao`: o mesmo nome em toda nota.
function normalizarTipo(t) {
  return t
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .trim()
    .replace(/\s+/g, '-');
}

// Corrige o mecânico: BOM no começo, tipo com acento e índice fora de sincronia.
function corrigir(vault) {
  const mudancas = [];
  for (const nome of nomesDeNotas(vault)) {
    const arquivo = path.join(vault, '_Argus', 'Memoria', `${nome}.md`);
    const original = fs.readFileSync(arquivo, 'utf8');
    let texto = original;
    if (texto.charCodeAt(0) === 0xfeff) texto = texto.slice(1);
    texto = texto.replace(/^(---\n[\s\S]*?\n---)/, (fm) =>
      fm.replace(/^tipo:\s*(.+)$/m, (linha, valor) => {
        const tipo = normalizarTipo(limpar(valor));
        return TIPOS.includes(tipo) && tipo !== limpar(valor) ? `tipo: ${tipo}` : linha;
      })
    );
    if (texto !== original) {
      fs.writeFileSync(arquivo, texto);
      mudancas.push(`[[${nome}]]`);
    }
  }

  const arquivoIndice = path.join(vault, '_Argus', 'Memoria.md');
  const nomes = nomesDeNotas(vault);
  const linhas = fs.readFileSync(arquivoIndice, 'utf8').split(/\r?\n/);
  const vistos = new Set();
  const mantidas = [];
  const removidas = [];
  for (const linha of linhas) {
    const m = linha.trim().match(/^- \[\[([^\]]+)\]\]/);
    if (!m) {
      mantidas.push(linha);
      continue;
    }
    if (!nomes.includes(m[1]) || vistos.has(m[1])) {
      removidas.push(m[1]);
      continue;
    }
    vistos.add(m[1]);
    mantidas.push(linha);
  }
  const novas = nomes
    .filter((n) => !vistos.has(n))
    .map((n) => {
      const nota = lerNota(vault, n);
      return { nome: n, linha: `- [[${n}]]: ${nota.resumo || 'sem resumo'}` };
    });
  if (novas.length) {
    const ultimo = mantidas.reduce((achado, linha, i) => (linha.trim().startsWith('- [[') ? i : achado), 0);
    mantidas.splice(ultimo + 1, 0, ...novas.map((n) => n.linha));
  }
  if (novas.length || removidas.length) {
    const temporario = `${arquivoIndice}.tmp-${process.pid}`;
    fs.writeFileSync(temporario, mantidas.join('\n'));
    fs.renameSync(temporario, arquivoIndice);
  }
  return { notas: mudancas, novas, removidas };
}

// Confere o formato do índice e das notas: o que o parser do Argus não vê.
function conferir(vault) {
  const indice = lerIndice(vault);
  const problemas = [...indice.problemas];
  const nomes = nomesDeNotas(vault);
  for (const nome of nomes) {
    if (!indice.entradas.has(nome)) problemas.push(`[[${nome}]]: nota fora do índice`);
  }
  for (const nome of indice.entradas.keys()) {
    if (!nomes.includes(nome)) problemas.push(`[[${nome}]]: entrada do índice sem nota`);
  }
  for (const nome of nomes) {
    const n = lerNota(vault, nome);
    if (!n) continue;
    if (n.bom) problemas.push(`[[${nome}]]: arquivo começa com BOM (o parser do Argus perde o frontmatter)`);
    if (!n.temFront) {
      problemas.push(`[[${nome}]]: sem frontmatter`);
      continue;
    }
    if (!n.tipo) problemas.push(`[[${nome}]]: frontmatter sem tipo`);
    else if (!TIPOS.includes(n.tipo)) problemas.push(`[[${nome}]]: tipo "${n.tipo}" fora do vocabulário (${TIPOS.join(', ')})`);
    if (!n.temProjetos) problemas.push(`[[${nome}]]: frontmatter sem projetos (use [] se vale para todos)`);
    if (!n.atualizado) problemas.push(`[[${nome}]]: frontmatter sem atualizado`);
    else if (!dataValida(n.atualizado)) problemas.push(`[[${nome}]]: atualizado "${n.atualizado}" não é AAAA-MM-DD`);
    if (!n.resumo) problemas.push(`[[${nome}]]: sem título/resumo no corpo`);
  }
  const prefs = path.join(vault, '_Argus', 'Preferencias.md');
  if (!fs.existsSync(prefs)) problemas.push(`falta ${prefs}`);
  return { indice, notas: nomes.length, problemas };
}

function main() {
  const inicio = argumento('--raiz', process.cwd());
  const vault = acharVault(inicio);
  if (!vault) {
    console.error(`Não achei uma pasta _Argus a partir de ${path.resolve(inicio)}.`);
    return 2;
  }
  const projeto = argumento('--projeto', path.basename(process.cwd()));
  const json = temFlag('--json');

  if (temFlag('--corrigir')) {
    const r = corrigir(vault);
    console.log(`Corrigido em ${vault}:`);
    if (r.notas.length) console.log(`- ${r.notas.length} nota(s) com BOM/tipo normalizado: ${r.notas.join(', ')}`);
    if (r.novas.length) console.log(`- índice: + ${r.novas.map((n) => `[[${n.nome}]]`).join(', ')}`);
    if (r.removidas.length) console.log(`- índice: - ${r.removidas.map((n) => `[[${n}]]`).join(', ')}`);
    if (!r.notas.length && !r.novas.length && !r.removidas.length) console.log('- nada a corrigir.');
    console.log('');
  }

  if (temFlag('--conferir') || temFlag('--corrigir')) {
    const r = conferir(vault);
    if (json) {
      console.log(JSON.stringify({ vault, notas: r.notas, problemas: r.problemas }, null, 2));
    } else {
      console.log(`Memória em ${vault} · ${r.notas} nota(s) · ${r.indice.entradas.size} no índice`);
      for (const p of r.problemas) console.log(`- ${p}`);
      console.log(r.problemas.length ? `\n${r.problemas.length} problema(s).` : '\nTudo em ordem.');
    }
    return r.problemas.length ? 1 : 0;
  }

  const nomeDaNota = argumento('--nota', '');
  if (nomeDaNota) {
    const n = lerNota(vault, nomeDaNota);
    if (!n) {
      console.error(`Nota não encontrada: ${nomeDaNota}`);
      return 1;
    }
    process.stdout.write(fs.readFileSync(n.arquivo));
    return 0;
  }

  const indice = lerIndice(vault);
  const nomes = nomesDeNotas(vault);
  const notas = nomes.map((nome) => lerNota(vault, nome)).filter(Boolean);
  const doProjeto = notas.filter((n) => !n.projetos.length || n.projetos.some((p) => p.toLowerCase() === projeto.toLowerCase()));

  if (json) {
    console.log(JSON.stringify({ vault, projeto, total: notas.length, notas: doProjeto.map(({ corpo, ...resto }) => resto) }, null, 2));
    return 0;
  }

  const linhas = [];
  linhas.push(`# Memória do Argus — índice`);
  linhas.push('');
  linhas.push(`Memória em ${vault}/_Argus · projeto ${projeto} · ${doProjeto.length} de ${notas.length} nota(s).`);
  linhas.push('Leia só as notas que o pedido exigir. Para ver uma nota inteira:');
  linhas.push(`  node ${path.basename(process.argv[1] || 'memoria-indice.mjs')} --nota <nome>`);
  linhas.push(`As notas ficam em ${vault}/_Argus/Memoria/<nome>.md.`);
  linhas.push('');
  for (const n of doProjeto) {
    const quando = n.atualizado || 'sem data';
    const tipo = n.tipo || 'sem tipo';
    const entrada = indice.entradas.get(n.nome);
    const resumo = entrada?.resumo || n.resumo;
    linhas.push(`- [[${n.nome}]] (${tipo}, ${quando}) — ${resumo || 'sem resumo'}`);
  }
  const notaDoProjeto = path.join(vault, `${projeto}.md`);
  if (fs.existsSync(notaDoProjeto)) {
    linhas.push('');
    linhas.push(`A nota deste projeto fica em ${notaDoProjeto}.`);
  }
  console.log(linhas.join('\n'));
  return 0;
}

process.exitCode = main();
