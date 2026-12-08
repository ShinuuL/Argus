// Configuração do Vite gerada pelo Argus para o modo "Apontar" da aba Prévia.
//
// Copiada para `.argus/vite.argus.config.mjs`. Quando a Prévia sobe o servidor
// de dev, o Argus passa `--config .argus/vite.argus.config.mjs`: este arquivo
// carrega o vite.config do projeto do jeito que o próprio Vite carregaria e só
// acrescenta o plugin `argus-apontar`. O vite.config fica intocado, e o build
// de produção não passa por aqui.
//
// Para desligar, apague este arquivo: o servidor volta a subir só com o
// vite.config do projeto.

import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { loadConfigFromFile, mergeConfig } from "vite";
import argusApontar from "./argus-apontar.mjs";

// A raiz do projeto é a pasta acima de `.argus/`. O Vite troca `import.meta.url`
// pelo endereço original do arquivo ao carregar a configuração.
const raiz = resolve(dirname(fileURLToPath(import.meta.url)), "..");

export default async (env) => {
  const carregado = await loadConfigFromFile(env, undefined, raiz);
  const base = carregado?.config ?? {};
  const plugins = (base.plugins ?? []).flat(Infinity);
  // O vite.config já liga o plugin: não liga duas vezes.
  if (plugins.some((p) => p && p.name === "argus-apontar")) return base;
  return mergeConfig(base, { plugins: [argusApontar()] });
};
