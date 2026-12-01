/**
 * A porta da ponte de validação, lida do mesmo jeito que o Rust lê.
 *
 * Existe porque os dois lados discordavam: `src-tauri/src/ponte.rs` entende
 * `ARGUS_PONTE=1` como "ligada, na porta padrão", enquanto os scripts tratavam
 * qualquer número como a porta — e `1` virava `http://127.0.0.1:1`, que nunca
 * responde. Como `=1` é a forma documentada no README e no AGENTS.md, era o
 * caminho anunciado que estava quebrado. A regra agora mora num lugar só.
 *
 * Os valores que desligam a ponte no Rust (`0`, `nao`) não têm sentido aqui:
 * o script não liga nada, só precisa saber para onde falar. Caem no padrão, e
 * a falha de conexão já diz que o Argus subiu sem a ponte.
 */
export const PORTA_PADRAO = 8787;

export function portaPonte(valor = process.env.ARGUS_PONTE) {
  const v = (valor ?? "").trim();
  if (v === "" || v === "0" || v === "nao" || v === "não") return PORTA_PADRAO;
  if (v === "1" || v === "sim") return PORTA_PADRAO;
  const n = Number(v);
  return Number.isInteger(n) && n > 0 && n <= 65535 ? n : PORTA_PADRAO;
}

export const BASE_PONTE = `http://127.0.0.1:${portaPonte()}`;
