---
name: revisao-design
description: Revisão de design do Argus antes de declarar pronta uma mudança de interface (tela nova, tema, ilha flutuante, mockup). Segue a skill apple-design (HIG) traduzida para Tauri, confere as regras do Argus (tokens, temas, pt-BR, contraste) e produz um relatório de achados com severidade. Use ao terminar qualquer mudança visual, ou quando o usuário pedir revisão de design.
---

# Revisão de design do Argus

Esta skill é o passo obrigatório entre "o código compila" e "a interface está
pronta". Ela não desenha nada: olha o que existe e diz o que está errado, com
evidência.

## Base

A régua é a skill `apple-design` (em `~/.claude/skills/apple-design/`). Leia o
`SKILL.md` dela e siga o processo de lá: as cinco lentes (acessibilidade,
convenções da plataforma, acabamento visual, interação, texto), as referências
citadas por arquivo e seção, e o formato do relatório. O Argus é um app Tauri:
use `references/cross-platform.md` para traduzir o vocabulário. Quando a tela
tiver vidro, carregue também `references/hig/liquid-glass.md`.

Se a `apple-design` não estiver instalada, diga isso no relatório e faça só a
parte do Argus abaixo; não invente citação da HIG de memória.

## O que revisar

Receba o alvo: uma tela da janela (por foto), um mockup de `.argus/mockups/`
ou arquivos de código. Sempre que der, olhe a tela rodando:

- Janela principal: `ARGUS_PONTE=1 npm run app:dev` e `node scripts/ui.mjs`
  para navegar e fotografar (veja as armadilhas de foto no `AGENTS.md`).
- Ilha flutuante: fotografe a tela inteira e recorte a ilha; confira compacta,
  expandida, aviso, permissão e pergunta, nas aparências Vidro e OLED e numa
  borda horizontal e numa lateral.
- Temas: quando a mudança toca cor, confira pelo menos Bento, Vidro (com o
  jade e com uma cor de fundo escolhida) e um tema escuro.

Teste unitário e leitura de código não substituem a tela.

## Regras do Argus (achados de severidade Alta quando violadas)

1. **Cor só por token.** Nenhum hex, `rgb()` ou `hsl()` solto em componente ou
   CSS de área; tudo vem de `src/styles/tokens.css`. Procure com
   `grep -nE "#[0-9a-fA-F]{3,8}\b|rgba?\(|hsla?\(" <arquivos>` e descarte o que
   estiver dentro do `tokens.css`.
2. **Escala tipográfica.** Só `--fs-1` a `--fs-6`; nenhum `font-size` em px
   solto.
3. **Contraste AA.** Texto normal ≥ 4,5:1 e texto grande/ícone ≥ 3:1 sobre o
   fundo real (no Vidro, o pior ponto do gradiente). Calcule, não estime.
4. **Foco visível** em todo controle (`:focus-visible`), alvo de clique de pelo
   menos 24 px, e `aria-label` em botão só de ícone.
5. **Movimento e transparência:** `prefers-reduced-motion` desliga animação;
   `prefers-reduced-transparency` troca vidro por fundo sólido.
6. **Texto em pt-BR**, sem emoji, sem preâmbulo; números pelo
   `formatIntPt`/`formatTokensPt`/`formatUsdPt`.
7. **Estado por mais que cor:** concluída/falhou/parou têm ícone ou texto, não
   só a cor do ponto.
8. **Nada externo:** sem CDN, fonte web ou imagem remota.
9. **Ilha:** não rouba foco, "Sempre" não aparece nos pedidos de permissão, o
   comando aparece inteiro antes de Permitir, e a conversa de origem está
   nomeada.

## Relatório

Escreva no formato da `apple-design` (Resumo, Crítico, Melhorias, Acabamento,
O que funciona, Notas de plataforma), em pt-BR, e acrescente:

- **Alvo e evidência:** o que foi olhado e como (foto da janela, mockup,
  código), com caminhos absolutos das fotos.
- **Regras do Argus:** uma linha por regra acima, `ok` ou o achado com
  `arquivo:linha`.
- **Veredito:** `pronto` só sem achado Crítico nem Alto aberto. Achado que fica
  para depois vira item `- [ ]` em `PENDENCIAS.md`, nunca some.

Não corrija nada dentro desta skill sem o usuário pedir: ela relata. A correção
é outra tarefa.
