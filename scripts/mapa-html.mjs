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
const json = JSON.stringify(JSON.parse(readFileSync(entrada, "utf8"))).replace(/</g, "\\u003c");
if (!modelo.includes("<!--ARGUS:DADOS-->")) {
  console.error("visualizador sem o marcador <!--ARGUS:DADOS-->");
  process.exit(1);
}
writeFileSync(saida, modelo.replace("<!--ARGUS:DADOS-->", () => `<script>window.MAPA = ${json};</script>`));
console.log(`mapa salvo em ${saida}`);
