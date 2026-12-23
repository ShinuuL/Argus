# Skill: stitch-prompt

Transforma um pedido longo num prompt curto e limpo para o Stitch (MCP
`generate_screen_from_text`, `edit_screens`, `generate_variants`), reaproveitando
a decisão de estilo da skill `estilos-ui` sem despejar o briefing inteiro.

## Quando usar

- Antes de qualquer chamada ao Stitch que nasça de uma conversa, de um
  `BRIEFING.md`, de uma issue ou de um mockup existente.
- Também vale para `edit_screens`: o ajuste é uma frase objetiva, não um
  histórico de tentativas.

## Teto

**1.500 caracteres por chamada** (conte, não estime). Um pedido = uma tela.
O alvo confortável é 700 a 1.200. Se passou, corte região, exemplo ou
adjetivo — nunca o estilo escolhido nem a restrição de idioma.

## O que nunca entra

Caminho de arquivo, nome de componente ou de função, trecho de código, log,
saída de terminal, stack trace, histórico da conversa, lista de pendências,
número de issue ou PR, nome de cliente ou de pessoa, e-mail, token, chave,
senha, URL interna. O Stitch desenha a tela; nada disso muda o desenho, e o que
sai da máquina não volta.

## As seis partes (nesta ordem)

1. **Produto e público** — uma frase: o que é e para quem.
2. **Tela e tarefa** — qual tela e o que a pessoa faz nela.
3. **Estrutura** — de 3 a 6 regiões, na ordem em que aparecem (menu lateral,
   barra, cartões, tabela, formulário).
4. **Conteúdo real** — de 2 a 4 exemplos plausíveis (nomes, números, estados).
   Nada de lorem ipsum.
5. **Estilo** — o resultado da `estilos-ui`, não o catálogo: âncora em uma
   linha, 3 a 5 cores em hex, família tipográfica, raio e densidade.
6. **Restrições** — idioma (pt-BR), tamanho (desktop 1440×900 ou celular
   390×844), acessibilidade (contraste AA, foco visível) e "sem imagem
   externa" quando o mockup tiver de ser único.

## Como condensar

- Uma ideia por frase; sem adjetivo empilhado ("moderno, limpo e elegante" não
  diz nada que a paleta já não diga).
- Corte o que o Stitch adivinha: sombra padrão, cantos arredondados, "design
  bonito".
- Repita o bloco de estilo (parte 5) em cada tela de um mesmo sistema; ele tem
  2 a 3 linhas, o resto muda.
- Prefira instrução afirmativa: "tabela compacta com 4 colunas", não "não use
  tabela gigante".
- Se a escolha de estilo ainda não existe, rode primeiro o passo 2 da
  `estilos-ui` (pergunta ao usuário). O prompt do Stitch não escolhe estilo por
  você.

## Sanitização automática

Antes de mandar, passe o texto bruto pelo cortador (ele remove código, logs,
caminhos, URLs, e-mails e segredos, e mede):

```sh
node scripts/prompt-stitch.mjs --limite 1500 briefing.md
```

O resumo (`N → M caracteres`, o que foi cortado) vai para stderr. Ele não
resume: depois do corte, reescreva as seis partes acima a partir do que sobrou.

## Checklist antes da chamada

- [ ] Uma tela só, 1.500 caracteres no máximo.
- [ ] Sem caminho, código, log, nome de cliente, chave ou URL.
- [ ] Produto, tela, estrutura, conteúdo, estilo e restrições presentes.
- [ ] Estilo é o escolhido na `estilos-ui` (nome + paleta + tipo + raio), não a
      página inteira do catálogo.
- [ ] Dispositivo explícito (`DESKTOP`, `MOBILE` ou `TABLET`) e idioma.
- [ ] Se for edição, uma frase dizendo o que muda e o que fica.

## Exemplo enxuto

> IDE desktop de desenvolvimento em português, para engenheiros.
> Tela de configurações › Ferramentas MCP.
> Estrutura: menu lateral com busca e grupos; área principal com título,
> seletor de projeto, botões "Conferir de novo" e "Adicionar"; quatro cartões
> empilhados (Claude Code, OpenCode, Codex, Gemini), cada um com chip de estado
> e tabela (Servidor, Endereço ou comando, Escopo, Estado, Remover); formulário
> de adicionar aberto no cartão do OpenCode.
> Conteúdo: stitch em https://stitch.googleapis.com/mcp (conectado), argus em
> http://127.0.0.1:8788/mcp (falhou), sentry com npx -y @sentry/mcp (precisa
> entrar).
> Estilo: preciso e calmo, ferramenta de código; fundo #0d1b2a, cartões #1b263b,
> borda #2c3b52, destaque #778da9, texto #e0e1dd; Geist e JetBrains Mono; raio
> 8 px; densidade média.
> Desktop 1440×900, pt-BR, contraste AA, foco visível.

## Depois da geração

- Salve o HTML em `.argus/mockups/<tela>.html` e diga o nome da tela ao usuário.
- Para editar de verdade, abra pela Prévia › Mockups › **Navegador**: o editor do Argus
  deixa selecionar elemento, mudar texto, estilo, classes e estrutura, e devolve o
  resumo para a conversa. O navegador não grava o arquivo; aplique ao mockup o que
  foi aprovado.
- Export do Stitch costuma vir com Tailwind por CDN e fontes do Google: sem internet
  ele não renderiza igual. Se o mockup precisar ser offline, embuta o essencial e
  registre a fonte.
- Para refinar sem gerar de novo, use `edit_screens` com uma frase objetiva (o que
  muda e o que fica), não com o histórico da conversa.
