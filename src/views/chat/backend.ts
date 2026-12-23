/**
 * Comandos Tauri próprios do chat (src-tauri/src/commands/extra_chat.rs).
 *
 * Eles ainda podem não estar registrados no backend: cada função aqui degrada
 * sem quebrar a tela (lista vazia, ou erro em português só onde o usuário pediu
 * a ação). Quando o integrador mover estas funções para `src/api`, este arquivo
 * vira um reexport.
 */
import { invoke } from "@tauri-apps/api/core";
import { errorMessage, isTauri, type Path, type TaskId } from "@/api";

export interface ChatAgent {
  name: string;
  description: string;
  /** "claude", "opencode", "codex" ou "gemini". */
  provider: string;
  /** "projeto" ou "usuario". */
  scope: string;
}

export interface SavedAttachment {
  path: Path;
  size: number;
}

export interface AttachmentData {
  mime: string;
  /** Conteúdo em base64. */
  data: string;
}

export interface AgentCapabilities {
  /** Comandos de barra da CLI, sem a "/". */
  slash_commands: string[];
  mcp_servers: string[];
  model: string | null;
}

/** Comandos que o backend disse não conhecer (não adianta chamar de novo). */
const missing = new Set<string>();

function isMissing(e: unknown): boolean {
  return /not found|não encontrado|not allowed/i.test(errorMessage(e)) && /command/i.test(errorMessage(e));
}

/** Chama o comando; `null` quando não há backend ou o comando ainda não existe. */
async function call<T>(command: string, args: Record<string, unknown>): Promise<T | null> {
  if (!isTauri() || missing.has(command)) return null;
  try {
    return await invoke<T>(command, args);
  } catch (e) {
    if (isMissing(e)) {
      missing.add(command);
      return null;
    }
    throw e;
  }
}

/** Arquivos de `workdir` que casam com a busca (caminhos relativos com "/"), já ranqueados. */
export async function chatProjectFiles(workdir: Path, query: string, limit = 30): Promise<string[]> {
  try {
    return (await call<string[]>("chat_project_files", { project: workdir, query, limit })) ?? [];
  } catch {
    return [];
  }
}

const agentsCache = new Map<string, Promise<ChatAgent[]>>();

/** Agentes definidos em arquivos do projeto e do usuário (uma consulta por pasta). */
export function chatAgents(project: Path | null): Promise<ChatAgent[]> {
  const key = project ?? "";
  let p = agentsCache.get(key);
  if (!p) {
    p = call<ChatAgent[]>("chat_agents", { project })
      .then((r) => r ?? [])
      .catch(() => []);
    agentsCache.set(key, p);
  }
  return p;
}

/** Grava um anexo na pasta de anexos do Argus. Rejeita com a mensagem do motivo. */
export async function chatAttachmentSave(
  task: TaskId | null,
  draft: string | null,
  name: string,
  base64: string,
): Promise<SavedAttachment> {
  const saved = await call<SavedAttachment>("chat_attachment_save", { task, draft, name, data: base64 });
  if (!saved) throw new Error("A gravação de anexos ainda não está disponível nesta versão.");
  return saved;
}

/**
 * Abre o seletor nativo de arquivos. Devolve os caminhos escolhidos, uma lista
 * vazia se cancelou e `null` se o comando não existir nesta versão.
 */
export async function chatPickFiles(): Promise<Path[] | null> {
  return await call<Path[]>("chat_pick_files", {}).catch(() => null);
}

/** Copia um arquivo do disco para a pasta de anexos, sem teto de 8 MB. */
export async function chatAttachmentFromPath(
  task: TaskId | null,
  draft: string | null,
  path: Path,
): Promise<SavedAttachment> {
  const saved = await call<SavedAttachment>("chat_attachment_from_path", { task, draft, path });
  if (!saved) throw new Error("A gravação de anexos ainda não está disponível nesta versão.");
  return saved;
}

/** Lê uma imagem da pasta de anexos como data URL; `null` se não der. */
export async function chatAttachmentRead(path: Path): Promise<string | null> {
  try {
    const d = await call<AttachmentData>("chat_attachment_read", { path });
    return d ? `data:${d.mime};base64,${d.data}` : null;
  } catch {
    return null;
  }
}

let cleaned = false;
/** Apaga anexos com mais de 1 dia (uma vez por execução do app). */
export function chatAttachmentsCleanup(): void {
  if (cleaned) return;
  cleaned = true;
  void call<number>("chat_attachments_cleanup", {}).catch(() => undefined);
}

/** Quando o "Melhorar pedido" entra em ação. */
export type PolishMode = "off" | "button" | "auto";

/** Contexto que acompanha a reescrita (nada daqui é caminho absoluto). */
export interface PolishContext {
  project?: string | null;
  provider?: string | null;
  work_mode?: string | null;
  files?: string[];
}

/**
 * Reescreve o rascunho da caixa. Roda um `claude -p` curto no modelo barato,
 * fora da pasta do projeto e sem nenhuma ferramenta; o texto volta para a caixa,
 * nunca direto para o agente.
 */
export async function chatPolishPrompt(draft: string, context: PolishContext): Promise<string> {
  const better = await call<string>("chat_polish_prompt", { draft, context, model: null });
  if (!better) throw new Error("Melhorar pedido ainda não está disponível nesta versão.");
  return better;
}

export async function polishModeGet(): Promise<PolishMode> {
  return (await call<PolishMode>("polish_mode_get", {}).catch(() => null)) ?? "button";
}

export async function polishModeSet(mode: PolishMode): Promise<void> {
  await call<void>("polish_mode_set", { mode });
}

/** Roteiro da entrevista de briefing para pôr na caixa. */
export async function chatBriefingPrompt(project: string | null): Promise<string> {
  const text = await call<string>("chat_briefing_prompt", { project });
  if (!text) throw new Error("A entrevista de briefing ainda não está disponível nesta versão.");
  return text;
}

/** O projeto ainda não tem `BRIEFING.md`. */
export async function chatBriefingMissing(project: Path): Promise<boolean> {
  return (await call<boolean>("chat_briefing_missing", { project }).catch(() => false)) ?? false;
}

/** Roteiro do `/teach`: curso sobre o projeto para pôr na caixa. */
export async function chatTeachPrompt(project: string | null, tema: string | null): Promise<string> {
  const text = await call<string>("chat_teach_prompt", { project, tema });
  if (!text) throw new Error("O curso guiado ainda não está disponível nesta versão.");
  return text;
}

const capsCache = new Map<string, Promise<AgentCapabilities | null>>();

/**
 * Comandos de barra que a CLI oferece em `workdir`. Só o claude informa; a
 * consulta sobe a CLI por alguns segundos e não gasta tokens. Uma vez por pasta.
 */
export function chatAgentCapabilities(workdir: Path, provider: string): Promise<AgentCapabilities | null> {
  if (provider !== "claude") return Promise.resolve(null);
  let p = capsCache.get(workdir);
  if (!p) {
    p = call<AgentCapabilities>("chat_agent_capabilities", { project: workdir, provider }).catch(() => {
      // falhou (CLI ausente, tempo esgotado): deixa tentar de novo depois
      capsCache.delete(workdir);
      return null;
    });
    capsCache.set(workdir, p);
  }
  return p;
}
