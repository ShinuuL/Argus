// Junta alguns modelos do City Kit (Industrial) da Kenney num pacote compacto
// para o mapa de qualidade: posições em int16, UV em uint16, índices uint16 e
// uma só textura de cores (colormap.png). O pacote vira
// src/views/qualidade/modelos-kenney.js, injetado no visualizador.
//
// Uso (com o kit descompactado em qualquer pasta):
//   node scripts/kenney-cidade.mjs <pasta-do-kit> [saida.js]
//
// O kit é CC0: https://kenney.nl/assets/city-kit-industrial
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const kit = process.argv[2];
if (!kit) {
  console.error("uso: node scripts/kenney-cidade.mjs <pasta-do-kit> [saida.js]");
  process.exit(1);
}
const saida = process.argv[3] || fileURLToPath(new URL("../src/views/qualidade/modelos-kenney.js", import.meta.url));
const pastaGLB = `${kit.replace(/\/+$/, "")}/Models/GLB format`;
const textura = `${kit.replace(/\/+$/, "")}/Models/FBX format/Textures/colormap.png`;

// Os modelos usados pelo mapa: prédios por gravidade e detalhes industriais.
const escolhidos = [
  "building-a", "building-c", "building-e", "building-f",
  "building-h", "building-l", "building-n", "building-q",
  "chimney-large", "chimney-medium", "detail-tank",
  "water-tower", "shipping-container-a", "solar-panel-flat",
];

function ler(nome) {
  const b = readFileSync(`${pastaGLB}/${nome}.glb`);
  if (b.readUInt32LE(0) !== 0x46546c67) throw new Error(`${nome}: não é GLB`);
  let off = 12, json = null, bin = null;
  while (off < b.length) {
    const len = b.readUInt32LE(off), tipo = b.readUInt32LE(off + 4);
    const dados = b.subarray(off + 8, off + 8 + len);
    if (tipo === 0x4e4f534a) json = JSON.parse(dados.toString());
    else if (tipo === 0x004e4942) bin = dados;
    off += 8 + len + ((4 - (len % 4)) % 4);
  }
  return { json, bin };
}

function acesso(json, bin, i) {
  const a = json.accessors[i], v = json.bufferViews[a.bufferView];
  const n = { SCALAR: 1, VEC2: 2, VEC3: 3, VEC4: 4 }[a.type];
  const tam = { 5126: 4, 5123: 2, 5125: 4, 5121: 1, 5122: 2 }[a.componentType];
  return { a, n, tam, stride: v.byteStride || n * tam, base: (v.byteOffset || 0) + (a.byteOffset || 0), bin };
}
function lerVetor(acc, i) {
  const out = [];
  for (let k = 0; k < acc.n; k++) {
    const o = acc.base + i * acc.stride + k * acc.tam;
    const c = acc.a.componentType;
    out.push(c === 5126 ? acc.bin.readFloatLE(o) : c === 5123 ? acc.bin.readUInt16LE(o) : c === 5125 ? acc.bin.readUInt32LE(o) : acc.bin.readUInt8(o));
  }
  return out;
}

const modelos = {};
for (const nome of escolhidos) {
  const { json, bin } = ler(nome);
  const pos = [], uv = [], idx = [];
  const mapa = new Map();
  for (const prim of json.meshes.flatMap((m) => m.primitives)) {
    const ap = prim.attributes.POSITION, au = prim.attributes.TEXCOORD_0, ai = prim.indices;
    const accP = acesso(json, bin, ap), accU = acesso(json, bin, au), accI = acesso(json, bin, ai);
    for (let k = 0; k < accI.a.count; k++) {
      const v = lerVetor(accI, k)[0];
      // Os dois primitivos de um prédio repetem os mesmos vértices; a chave
      // evita duplicar posição/UV quando o accessor é o mesmo.
      const chave = `${ap}:${v}:${au}:${v}`;
      let g = mapa.get(chave);
      if (g == null) {
        g = pos.length / 3;
        mapa.set(chave, g);
        pos.push(...lerVetor(accP, v));
        uv.push(...lerVetor(accU, v));
      }
      idx.push(g);
    }
  }
  if (pos.length / 3 > 65535) throw new Error(`${nome}: vértices demais para uint16`);
  const xs = [], ys = [], zs = [];
  for (let i = 0; i < pos.length; i += 3) { xs.push(pos[i]); ys.push(pos[i + 1]); zs.push(pos[i + 2]); }
  const min = [Math.min(...xs), Math.min(...ys), Math.min(...zs)];
  const max = [Math.max(...xs), Math.max(...ys), Math.max(...zs)];
  const dim = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
  const cx = (min[0] + max[0]) / 2, cz = (min[2] + max[2]) / 2;
  let maior = 0;
  for (let i = 0; i < pos.length; i += 3) maior = Math.max(maior, Math.abs(pos[i] - cx), Math.abs(pos[i + 1] - min[1]), Math.abs(pos[i + 2] - cz));
  const escala = Math.max(maior, 1e-6) / 32767;
  const p16 = new Int16Array(pos.length);
  for (let i = 0, j = 0; i < pos.length; i += 3, j++) {
    p16[j * 3] = Math.round((pos[i] - cx) / escala);
    p16[j * 3 + 1] = Math.round((pos[i + 1] - min[1]) / escala);
    p16[j * 3 + 2] = Math.round((pos[i + 2] - cz) / escala);
  }
  const u16 = new Uint16Array(uv.length);
  for (let i = 0; i < uv.length; i++) u16[i] = Math.round(Math.min(1, Math.max(0, uv[i])) * 65535);
  const i16 = new Uint16Array(idx);
  const b64 = (t) => Buffer.from(t.buffer, t.byteOffset, t.byteLength).toString("base64");
  modelos[nome] = { d: dim.map((v) => +v.toFixed(4)), ps: escala, p: b64(p16), u: b64(u16), i: b64(i16) };
  console.log(`${nome.padEnd(24)} ${p16.length / 3} vértices · ${i16.length / 3} triângulos`);
}
const tex = readFileSync(textura).toString("base64");
const js = `/* Gerado por scripts/kenney-cidade.mjs a partir do City Kit (Industrial) da Kenney (CC0).\n   Não editar à mão. */\nwindow.KENNEY = ${JSON.stringify({ tex, modelos })};\n`;
writeFileSync(saida, js);
console.log(`pacote em ${saida} (${(js.length / 1024).toFixed(1)} KB)`);
