/**
 * Sugestão de modelo e esforço conforme o tipo do pedido.
 *
 * O plano pede os cinco tipos (explorar, corrigir, refatorar, revisar,
 * documentar) e mostra o modelo e o esforço correspondentes com o motivo.
 * É só sugestão: a escolha manual sempre vale, então nada aqui muda o modelo
 * nem o esforço da tarefa.
 */
import type { Effort } from "@/api/commands";

export type TipoSugestao = "explorar" | "corrigir" | "refatorar" | "revisar" | "documentar";

export interface Sugestao {
  tipo: TipoSugestao;
  modelo: string;
  esforço: Effort;
  motivo: string;
}

const TIPOS: TipoSugestao[] = ["corrigir", "refatorar", "revisar", "documentar", "explorar"];

/** Radicais de cada tipo: casam a palavra conjugada ("corrija", "revisão"). */
const RADICAIS: Record<TipoSugestao, RegExp> = {
  corrigir: /\b(corrij|corrig|corre[cç]|consert)/i,
  refatorar: /\b(refator)/i,
  revisar: /\b(revis)/i,
  documentar: /\b(document)/i,
  explorar: /\b(explor|expli[cq]|analis|investig)/i,
};

const MAP: Record<TipoSugestao, Omit<Sugestao, "tipo">> = {
  corrigir: { modelo: "opus", esforço: "high", motivo: "Corrigir quebra o que já existia." },
  refatorar: { modelo: "opus", esforço: "high", motivo: "Refatorar muda o comportamento de várias partes." },
  revisar: { modelo: "sonnet", esforço: "low", motivo: "Revisar é checar o que já existe." },
  documentar: { modelo: "haiku", esforço: "low", motivo: "Documentar descreve o que está." },
  explorar: { modelo: "sonnet", esforço: "low", motivo: "Explorar um novo assunto costuma pedir menos raciocínio." },
};

/** Primeiro tipo do pedido presente (ordem do plano); null se não houver. */
export function sugerirTipo(prompt: string): Sugestao | null {
  for (const t of TIPOS) {
    if (RADICAIS[t].test(prompt)) return { tipo: t, ...MAP[t] };
  }
  return null;
}
