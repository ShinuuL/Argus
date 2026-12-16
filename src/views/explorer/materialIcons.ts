/**
 * Resolvedor de ícones do Material Icon Theme (PKief, MIT).
 * O manifesto vem de `material-icons-manifest.json` (derivado do
 * `dist/material-icons.json` da extensão v5.41.0). Os SVGs ficam em
 * `public/material-icons/icons/` e são servidos como ativos estáticos.
 */
import manifest from "./material-icons-manifest.json";

type Def = { iconPath: string };
type Manifest = {
  iconDefinitions: Record<string, Def>;
  fileExtensions: Record<string, string>;
  fileNames: Record<string, string>;
  folderNames: Record<string, string>;
  folderNamesExpanded: Record<string, string>;
  languageIds: Record<string, string>;
  file?: string;
  folder?: string;
  folderExpanded?: string;
  rootFolder?: string;
  rootFolderExpanded?: string;
  light?: Record<string, string>;
  highContrast?: Record<string, string>;
};

const m = manifest as unknown as Manifest;

// Índices em minúsculas para casar nomes como Dockerfile/README/Cargo.toml.
function lowerMap(obj: Record<string, string> | undefined): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(obj ?? {})) out[k.toLowerCase()] = v;
  return out;
}

const fileNames = lowerMap(m.fileNames);
const fileExts = lowerMap(m.fileExtensions);
const folderNames = lowerMap(m.folderNames);
const folderNamesOpen = lowerMap(m.folderNamesExpanded);

function iconUrl(defName: string | undefined): string | undefined {
  if (!defName) return undefined;
  const def = m.iconDefinitions[defName];
  if (!def?.iconPath) return undefined;
  // iconPath já foi normalizado para só o nome do arquivo.
  const file = def.iconPath.split("/").pop();
  if (!file) return undefined;
  return `/material-icons/icons/${file}`;
}

function resolveFileDef(name: string): string | undefined {
  const lower = name.toLowerCase();
  // Nome exato (ex.: package.json, .gitignore, tsconfig.json).
  const byName = fileNames[lower];
  if (byName) return byName;

  // Extensões compostas (ex.: routes.ts, spec.ts, schema.json) — tenta do
  // primeiro ponto em diante, depois encurta.
  const parts = lower.split(".");
  if (parts.length > 2) {
    for (let i = 1; i < parts.length - 1; i++) {
      const ext = parts.slice(i).join(".");
      const byExt = fileExts[ext];
      if (byExt) return byExt;
    }
  }
  const ext = parts.length > 1 ? parts[parts.length - 1] : "";
  if (ext) {
    const byExt = fileExts[ext];
    if (byExt) return byExt;
  }

  // Linguagem por nome conhecido (fallback leve).
  const byLang = lowerMap(m.languageIds)[ext];
  if (byLang) return byLang;

  return m.file;
}

function resolveFolderDef(name: string, open: boolean): string | undefined {
  const key = name.toLowerCase();
  const byName = (open ? folderNamesOpen : folderNames)[key];
  if (byName) return byName;
  return open ? m.folderExpanded : m.folder;
}

export function fileIconUrl(name: string): string | undefined {
  return iconUrl(resolveFileDef(name));
}

export function folderIconUrl(name: string, open: boolean): string | undefined {
  return iconUrl(resolveFolderDef(name, open));
}

export function defaultFileIconUrl(): string | undefined {
  return iconUrl(m.file);
}

export function defaultFolderIconUrl(open: boolean): string | undefined {
  return iconUrl(open ? m.folderExpanded : m.folder);
}
