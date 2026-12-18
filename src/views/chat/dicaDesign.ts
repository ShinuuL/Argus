/**
 * Dica de skill de design na caixa da conversa, sem gastar token.
 *
 * Quando o rascunho fala de redesign, visual, tema ou mockup, ou cita um
 * elemento visual (3D, SVG, sprite, ícone, ilustração, animação, fundo,
 * textura, asset, imagem, foto), a caixa mostra
 * quais skills de design existem nesta máquina (`/estilos-ui`, `/impeccable`)
 * com um clique para usá-las. É só uma expressão regular sobre o texto e a
 * lista de skills que o compositor já carrega para o menu de barra: nada vai
 * ao agente até o usuário enviar.
 *
 * "melhoria" sozinha não conta (melhoria de desempenho não é pedido de
 * visual): precisa vir junto de visual, layout, tela, interface, design, UI ou UX.
 */

const VISUAL = "(visual|layout|design|interface|apar[eê]ncia|tela|telas|ui|ux|cores|paleta|tema)";
// Elementos visuais que também pedem a skill, mesmo sem a palavra "estilo":
// 3D, SVG, sprite, VFX, ícone, ilustração, animação, fundo, textura, mockup.
const ELEMENTOS = "(3d|svg|sprites?|vfx|ícones?|icones?|ilustra[çc][ãa]o|ilustra[çc][õo]es|anima(?:[çc][ãa]o|[çc][õo]es|r|d[oa])?|fundos?|texturas?|wallpapers?|mockups?)";
// Mídia genérica (asset, imagem, foto) só conta junto de um termo visual.
const MIDIA = "(assets?|imagens?|fotos?)";
// Borda por classe Unicode: `\b` não acerta palavra acentuada.
const BORDA = "(?:^|[^\\p{L}\\p{N}])";
const FIM = "(?:$|[^\\p{L}\\p{N}])";
const PADROES: RegExp[] = [
  // "redesign" e os erros comuns de digitação: redesing, redisign, redesin, redsign.
  /\bre-?d[ei]?s(ign|ing|ig|in|ng)\w*/i,
  /\bredesenh\w*/i,
  /\brepagin\w*/i,
  /\bmockups?\b/i,
  /\b(novo|nova|outro|outra)\s+(tema|visual|paleta|layout|identidade visual)\b/i,
  /\b(tema|visual|layout)\s+novo\b/i,
  /\bestilo\s+(de\s+)?(ui|interface|visual)\b/i,
  /\bdeixa\w*\s+(\w+\s+){0,3}(mais\s+)?(bonit\w*|modern\w*|elegante|profissional)\b/i,
  new RegExp(`\\b(melhor\\w*|ajust\\w*|arrum\\w*|refaz\\w*|refazer|mud\\w*|troc\\w*)\\s+(\\w+\\s+){0,3}${VISUAL}\\b`, "i"),
  /\b(ui|ux)\s*\/\s*(ux|ui)\b/i,
  new RegExp(`${BORDA}${ELEMENTOS}${FIM}`, "iu"),
  new RegExp(`${BORDA}${MIDIA}${FIM}[\\s\\S]{0,80}${BORDA}${VISUAL}${FIM}`, "iu"),
  new RegExp(`${BORDA}${VISUAL}${FIM}[\\s\\S]{0,80}${BORDA}${MIDIA}${FIM}`, "iu"),
];

/** O rascunho parece um pedido de visual? Comando de barra já escolhido não conta. */
export function pedeDesign(texto: string): boolean {
  const t = texto.trim();
  if (t.length < 8 || t.startsWith("/")) return false;
  return PADROES.some((p) => p.test(t));
}

/** Skills de design conhecidas, na ordem em que a dica as mostra. */
const CONHECIDAS = ["estilos-ui", "impeccable"];

/**
 * Das skills disponíveis (disco + CLI), as de design. Aceita o nome com
 * prefixo de plugin (`impeccable:impeccable`, `plugin:estilos-ui`).
 */
export function skillsDeDesign(nomes: string[]): string[] {
  const out: string[] = [];
  for (const alvo of CONHECIDAS) {
    const achado = nomes.find((n) => {
      const k = n.toLowerCase();
      return k === alvo || k.endsWith(`:${alvo}`);
    });
    if (achado && !out.includes(achado)) out.push(achado);
  }
  return out;
}
