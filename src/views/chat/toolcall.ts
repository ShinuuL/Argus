/**
 * A chamada de ferramenta "escrita" como texto na resposta, que nunca executa
 * (`toolCallAsText`), com o pedido fixo do botão "Executar de verdade".
 *
 * A detecção de repetição morava aqui também, e saiu: ela cancelava o turno a
 * partir de duas chamadas iguais, mais cedo que o core, e só funcionava com a
 * conversa aberta — a mesma sessão parava ou não conforme a aba estivesse à
 * vista. Hoje quem conta repetição é `crates/core/src/agents/loop_guard.rs`,
 * que avisa sem interromper.
 */

/** Mensagem do botão "Executar de verdade" quando o modelo só escreveu a chamada. */
export const RUN_FOR_REAL_PROMPT =
  "Você escreveu a chamada de ferramenta como texto na resposta, então nada foi executado. Use as ferramentas de verdade agora (sem reescrever o conteúdo no chat) e confirme o que foi feito.";

// Formatos de chamada de ferramenta que alguns modelos "imprimem" em vez de
// chamar: [tool_call tool=functions.write](...), <tool_call>, <function=...>,
// functions.edit({...}), {"name": "...", "arguments": ...}.
const CALL_AS_TEXT = [
  /\[tool_call\b/i,
  /<\/?tool_call>/i,
  /<function=\w+/i,
  /<\|tool_call/i,
  /\bfunctions\.\w+\s*\(\s*\{/,
  /\{\s*"name"\s*:\s*"[\w.-]+"\s*,\s*"(arguments|parameters|input)"\s*:/,
];

/**
 * A resposta tem uma chamada de ferramenta escrita como texto? Ignora blocos
 * de código (```), onde o agente pode estar só mostrando um exemplo.
 */
export function toolCallAsText(text: string): boolean {
  const withoutCode = text.replace(/```[\s\S]*?(```|$)/g, "");
  return CALL_AS_TEXT.some((r) => r.test(withoutCode));
}

