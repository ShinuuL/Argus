// Monta o visualizador do mapa de qualidade com os dados de um JSON gerado
// pelo core (mesma regra do `htmlDoMapa` da tela):
//   ARGUS_QUALIDADE_DIR=<pasta> ARGUS_QUALIDADE_JSON=<mapa.json> \
//     cargo test -q -p argus-core --lib pasta_real -- --ignored
//   node scripts/mapa-html.mjs <mapa.json> <saida.html>
import { readFileSync, writeFileSync } from "node:fs";

const [entrada, saida] = process.argv.slice(2);
if (!entrada || !saida) {
  console.error("uso: node scripts/mapa-html.mjs <mapa.json> <saida.html>");
  process.exit(1);
}
const modelo = readFileSync(new URL("../src/views/qualidade/visualizador.html", import.meta.url), "utf8");
const modelos = readFileSync(new URL("../src/views/qualidade/modelos-kenney.js", import.meta.url), "utf8");
const json = JSON.stringify(JSON.parse(readFileSync(entrada, "utf8"))).replace(/</g, "\\u003c");
if (!modelo.includes("<!--ARGUS:DADOS-->") || !modelo.includes("<!--ARGUS:MODELOS-->")) {
  console.error("visualizador sem os marcadores ARGUS:MODELOS/ARGUS:DADOS");
  process.exit(1);
}
const html = modelo
  .replace("<!--ARGUS:MODELOS-->", () => `<script>${modelos}</script>`)
  .replace("<!--ARGUS:DADOS-->", () => `<script>window.MAPA = ${json};</script>`);
writeFileSync(saida, html);
console.log(`mapa salvo em ${saida}`);
