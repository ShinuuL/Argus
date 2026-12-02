#!/usr/bin/env node
/**
 * Publica uma versão do Argus: compila, assina e sobe as duas releases.
 *
 *   node scripts/publicar.mjs            # confere e mostra o plano, sem subir
 *   node scripts/publicar.mjs --publicar # sobe de verdade
 *
 * Por que da sua máquina e não do CI: a chave privada do updater fica em
 * `~/.tauri/argus-updater.key` e não sobe para lugar nenhum — mesmo princípio
 * do deploy-base. Se um dia isso rodar no CI, a chave vira segredo do
 * repositório, que é exatamente o que este caminho evita.
 *
 * ## As duas releases, e por que são duas
 *
 * | Onde | Tag | Assets | Para quem |
 * |---|---|---|---|
 * | `ShinuuL/Releases` (privado) | `argus-vX.Y.Z` | `.exe`, `.exe.sig`, `latest.json` | o Argus instalado, pelo gateway |
 * | `ShinuuL/Argus` (público) | `vX.Y.Z` | `.exe` | quem vai instalar pela primeira vez |
 *
 * O app instalado nunca fala com o GitHub: ele pede
 * `/v1/apps/argus/updater.json` ao Worker, que lê o `latest.json` da release
 * privada e reescreve as URLs para a rota `/download` dele. O Worker não assina
 * nada — a assinatura minisign é feita aqui e conferida no app contra a
 * `pubkey` do `tauri.conf.json`.
 *
 * ## O detalhe que quebra se alguém mexer
 *
 * O gateway procura um asset chamado **exatamente** `latest.json`, e dentro
 * dele o nome do `.exe` tem que ser o nome do asset na release. Por isso este
 * script sobe os arquivos com o nome que o Tauri gerou, sem versionar o nome
 * como o `deploy-base publish` faz.
 *
 * ## Fora do Windows: o CI compila, a assinatura fica aqui
 *
 *   node scripts/publicar.mjs --ci              # força o caminho do CI no Windows também
 *   node scripts/publicar.mjs --pular-build     # reaproveita um fluxo já feito sobre o HEAD
 *
 * O instalador NSIS não compila de forma confiável fora do Windows. Em Linux
 * (ou com `--ci`), o script dispara o `release-windows.yml` sobre o `main`,
 * espera, baixa o `.exe` sem assinatura e assina aqui com
 * `tauri signer sign`. A chave continua sem sair da máquina. Por isso o
 * commit local tem que ser o `main` do GitHub, sem mudança pendente: o `.exe`
 * sai de lá, não desta pasta.
 */
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, existsSync, mkdtempSync } from "node:fs";
import { join, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { tmpdir, homedir } from "node:os";

const REPO_PRIVADO = "ShinuuL/Releases";
const REPO_PUBLICO = "ShinuuL/Argus";
const APP = "argus";
/** Alvo do Tauri para Windows x64 — a chave dentro de `platforms`. */
const PLATAFORMA = "windows-x86_64";

const publicar = process.argv.includes("--publicar");
/** Reaproveita o que já está em `target/release/bundle/nsis` (o build demora minutos). */
const pularBuild = process.argv.includes("--pular-build");
/** Compila no `release-windows.yml` e assina aqui. Padrão fora do Windows. */
const viaCi = process.argv.includes("--ci") || process.platform !== "win32";
const FLUXO = "release-windows.yml";
const ARTEFATO = "argus-windows";

/**
 * `execFileSync` não resolve `.cmd` no Windows: `npm` é `npm.cmd`, e sem isso
 * o spawn falha com ENOENT — que aqui aparecia como "o build falhou", apontando
 * para o lugar errado. `gh` é `.exe` e funcionaria sem o sufixo; vai junto por
 * consistência.
 */
function executavel(cmd) {
  return process.platform === "win32" && (cmd === "npm" || cmd === "npx") ? `${cmd}.cmd` : cmd;
}

function run(cmd, args, opts = {}) {
  const exe = executavel(cmd);
  /*
   * `shell: true` para `.cmd` e `.bat`.
   *
   * A partir do Node 18.20/20.12 (correção da CVE-2024-27980), `execFileSync`
   * **recusa** executar um `.cmd` sem shell e sai com `EINVAL`. Como no Windows
   * `npm` é `npm.cmd`, a chamada do build passou a morrer antes de compilar
   * qualquer coisa — e o `catch` logo abaixo traduzia isso para "o build
   * falhou", que manda procurar no lugar errado. Os argumentos passados aqui
   * são fixos (sem espaço nem caractere de shell), então ligar o shell só para
   * este caso não abre porta para nada.
   */
  const shell = exe.endsWith(".cmd") || exe.endsWith(".bat");
  return execFileSync(exe, args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], shell, ...opts });
}

function erro(msg) {
  console.error(`\nerro: ${msg}`);
  process.exit(1);
}

// ------------------------------------------------------------------ versões

const raiz = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const pkg = JSON.parse(readFileSync(join(raiz, "package.json"), "utf8"));
const conf = JSON.parse(readFileSync(join(raiz, "src-tauri/tauri.conf.json"), "utf8"));
const cargo = readFileSync(join(raiz, "Cargo.toml"), "utf8").match(/^version = "(.+)"/m)?.[1];

const versao = pkg.version;
// A versão vive em três arquivos e o updater compara a do `latest.json` com a
// do app instalado. Divergência vira "não há atualização" silencioso — barra
// aqui, porque depois da release já é tarde.
if (conf.version !== versao || cargo !== versao) {
  erro(`versões diferentes: package.json=${versao} tauri.conf.json=${conf.version} Cargo.toml=${cargo}`);
}

const tagPrivada = `${APP}-v${versao}`;
const tagPublica = `v${versao}`;
const nomeExe = `Argus_${versao}_x64-setup.exe`;
let bundle = join(raiz, "target/release/bundle/nsis");

console.log(`Argus ${versao}`);
console.log(`  privado : ${REPO_PRIVADO}  ${tagPrivada}`);
console.log(`  publico : ${REPO_PUBLICO}  ${tagPublica}`);

// --------------------------------------------------------- checagens prévias

try {
  run("gh", ["auth", "status"]);
} catch {
  erro("gh não autenticado: rode `gh auth login`");
}

for (const [repo, tag] of [[REPO_PRIVADO, tagPrivada], [REPO_PUBLICO, tagPublica]]) {
  try {
    run("gh", ["release", "view", tag, "--repo", repo]);
    erro(`a release ${tag} já existe em ${repo} — suba a versão antes de publicar`);
  } catch (e) {
    if (String(e.message || "").includes("já existe")) throw e;
  }
}

const chave = process.env.TAURI_SIGNING_PRIVATE_KEY || join(homedir(), ".tauri/argus-updater.key");
if (!existsSync(chave)) erro(`chave de assinatura não encontrada em ${chave}`);

// --------------------------------------------------------------------- build

/** Espera síncrona curta, para o laço que procura o fluxo recém-disparado. */
function dormir(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

/** Fluxos do `release-windows.yml` feitos sobre `sha`, do mais novo ao mais velho. */
function fluxosDoCommit(sha) {
  const lista = JSON.parse(run("gh", ["run", "list", "--repo", REPO_PUBLICO, "--workflow", FLUXO,
    "--limit", "20", "--json", "databaseId,headSha,createdAt,status,conclusion"]));
  return lista.filter((r) => r.headSha === sha);
}

/**
 * Compila no `release-windows.yml`, baixa o `.exe` e assina aqui. Devolve a
 * pasta com o `.exe` e o `.exe.sig`, no mesmo formato do build local.
 */
function compilarNoCi() {
  const head = run("git", ["rev-parse", "HEAD"], { cwd: raiz }).trim();
  const main = run("git", ["ls-remote", "origin", "refs/heads/main"], { cwd: raiz }).split(/\s/)[0];
  if (head !== main) {
    erro(`o commit local (${head.slice(0, 7)}) não é o main do GitHub (${(main || "?").slice(0, 7)}): o CI compila o main, faça o push antes`);
  }
  if (run("git", ["status", "--porcelain", "--untracked-files=no"], { cwd: raiz }).trim()) {
    erro("há mudanças sem commit: o instalador sai do main do GitHub, não desta pasta");
  }

  let id = pularBuild
    ? fluxosDoCommit(head).find((r) => r.conclusion === "success")?.databaseId
    : undefined;
  if (pularBuild && !id) console.log(`\n--pular-build: nenhum ${FLUXO} bem-sucedido sobre ${head.slice(0, 7)}, disparando um`);

  if (!id) {
    const antes = new Set(fluxosDoCommit(head).map((r) => r.databaseId));
    console.log(`\ndisparando ${FLUXO} sobre ${head.slice(0, 7)}…`);
    run("gh", ["workflow", "run", FLUXO, "--repo", REPO_PUBLICO, "--ref", "main"]);
    // O `gh workflow run` não devolve o id; o fluxo novo aparece na lista
    // alguns segundos depois.
    for (let i = 0; i < 24 && !id; i++) {
      dormir(5000);
      id = fluxosDoCommit(head).find((r) => !antes.has(r.databaseId))?.databaseId;
    }
    if (!id) erro(`o ${FLUXO} disparado não apareceu na lista em 2 minutos: confira em github.com/${REPO_PUBLICO}/actions`);
    console.log(`fluxo ${id}: compilando no Windows (uns 15 minutos)…`);
    try {
      run("gh", ["run", "watch", String(id), "--repo", REPO_PUBLICO, "--exit-status", "--interval", "30"], {
        stdio: ["ignore", "ignore", "inherit"],
      });
    } catch {
      erro(`o fluxo ${id} falhou: gh run view ${id} --repo ${REPO_PUBLICO} --log-failed`);
    }
  } else {
    console.log(`\n--pular-build: reaproveitando o fluxo ${id}`);
  }

  const pasta = mkdtempSync(join(tmpdir(), "argus-windows-"));
  run("gh", ["run", "download", String(id), "--repo", REPO_PUBLICO, "--name", ARTEFATO, "--dir", pasta]);
  const baixado = join(pasta, nomeExe);
  if (!existsSync(baixado)) erro(`o artefato do fluxo ${id} não tem ${nomeExe}: a versão do main é outra?`);

  console.log("assinando aqui com a chave local…");
  try {
    // A chave foi gerada sem senha; a variável vazia evita o pedido no terminal.
    // A saída do comando só repete a assinatura, que vai no latest.json.
    run("npx", ["tauri", "signer", "sign", "--private-key-path", chave, baixado], {
      cwd: raiz,
      env: { ...process.env, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? "" },
    });
  } catch (e) {
    erro(`a assinatura falhou: ${String(e?.stderr || e?.message || e).split(/\r?\n/)[0]}`);
  }
  return pasta;
}

if (viaCi) {
  bundle = compilarNoCi();
} else if (pularBuild) {
  console.log("\n--pular-build: usando o que já está em target/release/bundle/nsis");
} else {
  console.log("\ncompilando (release, demora alguns minutos)…");
  try {
    run("npm", ["run", "app:instalador"], {
      cwd: raiz,
      env: { ...process.env, TAURI_SIGNING_PRIVATE_KEY: chave },
      stdio: ["ignore", "inherit", "inherit"],
    });
  } catch (e) {
    // A mensagem de verdade importa: sem ela, um EINVAL de spawn e um erro de
    // compilação viram a mesma linha na tela.
    erro(`o build falhou: ${String(e?.message ?? e).split(/\r?\n/)[0]}`);
  }
}

const exe = join(bundle, nomeExe);
const sig = `${exe}.sig`;
if (!existsSync(exe)) erro(`instalador não encontrado: ${exe}`);
if (!existsSync(sig)) erro(`assinatura não encontrada: ${sig} (createUpdaterArtifacts está ligado?)`);

// ---------------------------------------------------------------- latest.json

// A URL aqui é só o nome do arquivo para o gateway achar o asset: ele descarta
// o resto e monta a própria rota `/download`. Fica a URL pública real porque,
// assim, o `latest.json` continua fazendo sentido se alguém abrir na mão.
const manifesto = {
  version: versao,
  notes: `Argus ${versao}`,
  pub_date: new Date().toISOString(),
  platforms: {
    [PLATAFORMA]: {
      signature: readFileSync(sig, "utf8").trim(),
      url: `https://github.com/${REPO_PUBLICO}/releases/download/${tagPublica}/${nomeExe}`,
    },
  },
};
const tmp = mkdtempSync(join(tmpdir(), "argus-publicar-"));
const manifestoPath = join(tmp, "latest.json");
writeFileSync(manifestoPath, JSON.stringify(manifesto, null, 2), "utf8");

console.log(`\ninstalador : ${nomeExe}`);
console.log(`assinatura : ${manifesto.platforms[PLATAFORMA].signature.slice(0, 40)}…`);
console.log(`manifesto  : ${manifestoPath}`);

if (!publicar) {
  console.log("\nsem --publicar: nada foi enviado. Reveja o plano acima e rode de novo com --publicar.");
  process.exit(0);
}

// ------------------------------------------------------------------ releases

// A privada primeiro, e como rascunho até os três assets subirem: o gateway lê
// `latest.json` assim que a release existe, e uma release com o manifesto
// apontando para um `.exe` que ainda não subiu derruba a atualização de todo
// mundo que checar nesse intervalo.
console.log(`\npublicando ${tagPrivada} em ${REPO_PRIVADO}…`);
run("gh", ["release", "create", tagPrivada,
  "--repo", REPO_PRIVADO, "--title", `Argus ${versao}`, "--notes", `Argus ${versao}`, "--draft"]);
run("gh", ["release", "upload", tagPrivada, exe, sig, manifestoPath, "--repo", REPO_PRIVADO]);
run("gh", ["release", "edit", tagPrivada, "--repo", REPO_PRIVADO, "--draft=false"]);

console.log(`publicando ${tagPublica} em ${REPO_PUBLICO}…`);
run("gh", ["release", "create", tagPublica,
  "--repo", REPO_PUBLICO, "--title", `Argus ${versao}`, "--notes", `Argus ${versao}`, "--draft"]);
run("gh", ["release", "upload", tagPublica, exe, "--repo", REPO_PUBLICO]);
run("gh", ["release", "edit", tagPublica, "--repo", REPO_PUBLICO, "--draft=false"]);

console.log("\npronto. Confira a atualização pelo gateway:");
console.log(`  curl https://updates-gateway.sofaltaumaletr.workers.dev/v1/apps/${APP}/updater.json`);
