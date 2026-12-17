/** Utilitários puros para os tipos do contrato (sem chamadas ao backend). */
import type { AutoWorkStatus, CostLine, LoginStatus, Owner, Path, TaskState } from "./types";

/** Mensagem legível de um erro vindo de `invoke` (o backend rejeita com string). */
export function errorMessage(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  try {
    return JSON.stringify(e);
  } catch {
    return String(e);
  }
}

/**
 * Lê um enum do serde com tag externa: `"Running"` vira `{ kind: "Running", data: undefined }`
 * e `{ Failed: "x" }` vira `{ kind: "Failed", data: "x" }`. Serve para qualquer variante,
 * inclusive as que ainda não estão nos tipos.
 */
export function variantOf(value: unknown): { kind: string; data: unknown } {
  if (typeof value === "string") return { kind: value, data: undefined };
  if (value && typeof value === "object") {
    const keys = Object.keys(value);
    if (keys.length === 1) return { kind: keys[0], data: (value as Record<string, unknown>)[keys[0]] };
  }
  return { kind: "", data: value };
}

/** Decodifica base64 em bytes (saída de terminal). */
export function decodeBase64(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

/** Último trecho de um caminho (aceita `\` e `/`). */
export function baseName(path: Path): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : path;
}

/** Compara caminhos ignorando o tipo de barra e, no Windows, maiúsculas. */
export function samePath(a: Path | null | undefined, b: Path | null | undefined): boolean {
  if (a == null || b == null) return a == b;
  const norm = (p: string) => p.replace(/[\\/]+/g, "/").replace(/\/$/, "").toLowerCase();
  return norm(a) === norm(b);
}

/** Tarefa criada ou rodando (`Queued` é só o instante antes do turno começar). */
export function isTaskActive(state: TaskState): boolean {
  return state === "Queued" || state === "Running";
}

/** Turno terminado, mas a tarefa ainda aceita diff, aplicar, descartar e resposta. */
export function isTaskFinished(state: TaskState): boolean {
  return state === "Completed" || state === "Cancelled" || (typeof state === "object" && "Failed" in state);
}

export type Tone = "ok" | "warn" | "err" | "muted";

/** Rótulo e tom (classe CSS) do estado de uma tarefa. */
export function taskStateLabel(state: TaskState): { label: string; tone: Tone } {
  const { kind, data } = variantOf(state);
  switch (kind) {
    case "Queued":
      return { label: "Começando", tone: "muted" };
    case "Running":
      return { label: "Rodando", tone: "warn" };
    case "Completed":
      return { label: "Concluída", tone: "ok" };
    case "Failed":
      return { label: `Falhou: ${String(data ?? "")}`, tone: "err" };
    case "Cancelled":
      return { label: "Cancelada", tone: "muted" };
    case "Applied":
      return { label: "Aplicada", tone: "ok" };
    case "Discarded":
      return { label: "Descartada", tone: "muted" };
    default:
      return { label: kind || "Desconhecido", tone: "muted" };
  }
}

/** Rótulo e tom do status de login de um provedor. */
export function loginStatusLabel(status: LoginStatus | null | undefined): { label: string; tone: Tone } {
  switch (status) {
    case "NotInstalled":
      return { label: "não instalado", tone: "err" };
    case "LoggedOut":
      return { label: "sem login", tone: "warn" };
    case "LoggedIn":
      return { label: "conectado", tone: "ok" };
    case "Unknown":
      return { label: "desconhecido", tone: "muted" };
    default:
      return { label: "verificando…", tone: "muted" };
  }
}

/** Rótulo curto do status do auto-work. */
export function autoWorkStatusLabel(status: AutoWorkStatus): string {
  const { kind, data } = variantOf(status);
  switch (kind) {
    case "Running":
      return "rodando";
    case "Paused":
      return "pausado";
    case "Completed":
      return "concluído";
    case "Stopped":
      return `parado: ${String(data ?? "")}`;
    default:
      return kind;
  }
}

/** Rótulo do dono de um servidor. */
export function ownerLabel(owner: Owner): string {
  return owner.kind === "Session" ? `Sessão #${owner.id}` : `Terminal ${owner.id}`;
}

export function sameOwner(a: Owner, b: Owner): boolean {
  return a.kind === b.kind && a.id === b.id;
}

/** Soma de entrada, saída e cache de uma linha de custo. */
export function totalTokens(l: Pick<CostLine, "input_tokens" | "output_tokens" | "cache_read" | "cache_write">): number {
  return l.input_tokens + l.output_tokens + l.cache_read + l.cache_write;
}

/** Tokens no formato único do app (pt-BR): o mesmo que `formatTokensPt`. */
export function formatTokens(n: number): string {
  return formatTokensPt(n);
}

/** Custo equivalente em API no formato único do app (pt-BR): o mesmo que `formatUsdPt`. */
export function formatUsd(v: number): string {
  return formatUsdPt(v);
}

/** Tempo desde `startedAt` (segundos Unix): 42s, 5min, 2h07. */
export function formatUptime(startedAt: number, nowMs: number = Date.now()): string {
  const s = Math.max(0, Math.floor(nowMs / 1000) - startedAt);
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}min`;
  return `${Math.floor(s / 3600)}h${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}`;
}

/** Linguagem do Monaco a partir do nome do arquivo. */
export function languageFor(path: Path): string {
  const name = baseName(path);
  const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1).toLowerCase() : "";
  const map: Record<string, string> = {
    rs: "rust",
    js: "javascript",
    mjs: "javascript",
    cjs: "javascript",
    jsx: "javascript",
    ts: "typescript",
    mts: "typescript",
    cts: "typescript",
    tsx: "typescript",
    json: "json",
    toml: "ini",
    ini: "ini",
    py: "python",
    go: "go",
    java: "java",
    kt: "kotlin",
    kts: "kotlin",
    c: "c",
    h: "c",
    cpp: "cpp",
    hpp: "cpp",
    cc: "cpp",
    cs: "csharp",
    html: "html",
    htm: "html",
    css: "css",
    scss: "scss",
    md: "markdown",
    yml: "yaml",
    yaml: "yaml",
    xml: "xml",
    sql: "sql",
    sh: "shell",
    bash: "shell",
    ps1: "powershell",
    psm1: "powershell",
  };
  if (map[ext]) return map[ext];
  return name === "Dockerfile" ? "dockerfile" : "plaintext";
}

/* Formatação única em português (pt-BR). Use estas no lugar de formatTokens/formatUsd. */
const NF_INT = new Intl.NumberFormat("pt-BR", { maximumFractionDigits: 0 });
const NF_1 = new Intl.NumberFormat("pt-BR", { maximumFractionDigits: 1 });

/** Inteiro com separador de milhar: 73.869. */
export function formatIntPt(n: number): string {
  return NF_INT.format(n || 0);
}

/** 950 · 12,3 mil · 1,2 mi · 1,5 bi. */
export function formatTokensPt(n: number): string {
  if (n >= 1e9) return `${NF_1.format(n / 1e9)} bi`;
  if (n >= 1e6) return `${NF_1.format(n / 1e6)} mi`;
  if (n >= 1e3) return `${NF_1.format(n / 1e3)} mil`;
  return formatIntPt(Math.round(n));
}

/** Tamanho em disco: 512 B · 12,3 KB · 1,2 MB · 3,4 GB (base 1024). */
export function formatBytesPt(n: number): string {
  n = n || 0;
  if (n >= 1024 ** 3) return `${NF_1.format(n / 1024 ** 3)} GB`;
  if (n >= 1024 ** 2) return `${NF_1.format(n / 1024 ** 2)} MB`;
  if (n >= 1024) return `${NF_1.format(n / 1024)} KB`;
  return `${formatIntPt(n)} B`;
}

/** US$ 0,16; abaixo de um centavo, 4 casas (US$ 0,0042). */
export function formatUsdPt(v: number): string {
  v = v || 0; // -0 e NaN viram 0
  const d = v > 0 && v < 0.01 ? 4 : 2;
  return `US$ ${v.toLocaleString("pt-BR", { minimumFractionDigits: d, maximumFractionDigits: d })}`;
}

/** "1 dia" · "2 dias": evita o "dia(s)" na interface. */
export function plural(n: number, um: string, varios: string): string {
  return `${formatIntPt(n)} ${n === 1 ? um : varios}`;
}

/** A janela roda no Windows. Texto que só vale lá (Firewall do Windows,
 *  iniciar com o Windows) usa isto para não aparecer no Linux. */
export const NO_WINDOWS = typeof navigator !== "undefined" && /windows/i.test(navigator.userAgent);

/** Megabytes em gigabytes com uma casa, em pt-BR: 8601 → "8,4". */
export function gbPt(mb: number): string {
  return ((mb || 0) / 1024).toLocaleString("pt-BR", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
}
