---
name: estilos-ui
description: Use em briefing de projeto com interface, tela nova, redesign, troca de tema ou "mudar o visual", e sempre que precisar de elemento 3D, asset, SVG, animação, fundo ou textura. Pergunta ao usuário qual estilo de UI ele quer (catálogo de 67 estilos do uistyleguide.com), lê paleta, CSS e contraindicações do estilo escolhido e mostra até 5 mockups para ele validar antes de implementar; o índice de fontes de assets fica em catalogo.md. No Argus, os mockups aparecem na aba Prévia.
---
<!-- argus-estilos-ui v4: instalada e atualizada pelo Argus. Para editar sem perder a mudança, apague esta linha. -->

# Estilos de UI: escolher, mostrar, validar

Fonte de estilos: [catalogo.md](catalogo.md), resumo dos 67 estilos de
<https://www.uistyleguide.com/>. Cada estilo tem página em
`https://www.uistyleguide.com/style/<slug>` com paleta, CSS de referência,
quando usar, quando evitar e um prompt pronto para agente.

## Quando usar

- Briefing de um projeto que tem interface (a parte visual entra como uma das rodadas).
- Pedido de tela nova, redesign, "deixa mais bonito", tema novo, troca de paleta.
- No meio da tarefa, sempre que faltar um elemento que não é texto: 3D, asset,
  ícone, SVG, ilustração, animação, fundo, textura, foto. Consulte o índice de
  fontes em [catalogo.md](catalogo.md) › Fontes de elementos, escolha uma fonte
  e só então peça, baixe ou desenhe.

Não use para correção pontual de layout (um botão desalinhado não pede estilo novo).

## Passo a passo

1. **Entenda o produto antes de sugerir.** Leia o que já existe: tokens/tema,
   CSS, componentes, `DESIGN.md`, `BRIEFING.md`, telas. Diga em uma frase o que
   o produto é e para quem. Se o projeto já tem estilo definido e o pedido é só
   uma tela nova, siga o estilo existente e vá ao passo 5 com uma variação só.

2. **Pergunte o estilo.** Escolha no catálogo **3 estilos que combinem** com o
   produto (setor, densidade de dados, público) e ofereça-os numa pergunta com
   opções. No Argus, use o bloco `argus-ask` (o aviso de sistema descreve o
   formato); fora dele, a ferramenta de pergunta da CLI. Em cada opção, a
   `description` diz o efeito na tela, não repete o nome. Inclua sempre uma
   opção "Me mostre em mockup". Se o usuário citar um estilo pelo nome, ache o
   slug no catálogo.

3. **Leia a página do estilo escolhido** (`/style/<slug>`) e anote: paleta,
   efeitos e valores do CSS de referência, quando evitar e o prompt para agente.
   Se a leitura da página for negada (fora do modo Auto do Argus a busca na web
   pode pedir aprovação) ou falhar, não insista nem contorne: siga com o resumo
   do catálogo e diga ao usuário que paleta e valores são proposta sua, não os
   da página.
   Se o produto cai num "quando evitar" (por exemplo vidro em tela de muito
   texto, ou contraste baixo num app de acessibilidade crítica), **diga isso
   antes** e ofereça a alternativa mais próxima. Se o usuário pedir "o estilo X
   com outra paleta", mantenha forma, efeitos e ritmo do estilo e troque só as
   cores, conferindo contraste.

4. **Defina a direção antes de desenhar.** Uma direção clara é o padrão; só
   abra leque quando o usuário pedir para comparar.
   - Nomeie o produto e uma **âncora concreta** (material, lugar, objeto,
     sistema visual) em vez de adjetivo solto: "papelaria de bairro, papel
     creme e tinta de carimbo" orienta mais que "moderno e limpo".
   - A primeira tela mostra a **tarefa principal** do usuário com conteúdo
     real: painel abre em dado e controle, não em hero decorativo; página de
     marca pode abrir com uma abertura coreografada.
   - Escreva o título e a primeira frase **antes** do layout, e teste com as
     palavras reais do produto.

5. **Faça os mockups.** Um arquivo HTML por tela em `.argus/mockups/<tela>.html`,
   relativo à pasta em que você está trabalhando (no modo Isolado do Argus é a
   cópia do projeto, e a Prévia lê de lá também). Nome em minúsculas com hífen.
   Regras:
   - **De 2 a 5 variações**, rotuladas **A**, **B**, **C**, **D** e **E**, lado a
     lado ou em abas no mesmo arquivo, cada uma com uma linha dizendo o que muda;
   - **distinção de verdade:** cada par de variações compartilha no máximo
     **um** dos quatro eixos: layout, tipografia, paleta e âncora visual.
     Compartilhar dois é clone com cor trocada: refaça;
   - **desktop e celular:** um seletor de largura no topo (1280 e 390 px) que
     redimensiona o quadro; o CSS da variação responde de verdade (container
     queries, ou iframe com `srcdoc`), não só encolhe;
   - **arquivo único:** CSS e JS embutidos, **nada externo** (sem CDN, fonte web
     ou imagem remota; use pilha de fontes do sistema e SVG inline). Máximo 2 MB;
   - **conteúdo real do projeto** (nomes de tela, campos, números plausíveis),
     não lorem ipsum;
   - **acessibilidade:** contraste WCAG AA no texto, foco visível, alvo de toque
     de 44 px no celular, `prefers-reduced-motion` e, em estilos translúcidos,
     `prefers-reduced-transparency` com fundo sólido;
   - **elemento novo? consulte o índice:** para 3D, asset, SVG, animação,
     fundo, textura ou foto, volte a [catalogo.md](catalogo.md) › Fontes de
     elementos, escolha a fonte e confira a licença antes de usar; se o asset
     entrar no mockup, embuta (SVG inline ou data URI) para o arquivo continuar
     único e sem recurso externo;
   - **passe de subtração:** depois de montar, remova o enfeite que não carrega
     informação (pílula "eyebrow", barrinha de destaque, cartão dentro de
     cartão, sombra em tudo, métrica inventada) e fique com um ou dois momentos
     memoráveis;
   - cada variação tem um botão que copia a escolha (se o navegador bloquear a
     área de transferência, mostre a letra já selecionada para copiar);
   - não toque no código do projeto nesta etapa. `.argus/mockups/` não deve ir
     para o git: pergunte antes de mexer no `.gitignore`.

6. **Mostre ao usuário. Escolha pelo ambiente, nesta ordem:**
   - **Dentro do Argus** (o aviso de sistema fala da aba Prévia): basta gravar
     em `.argus/mockups/`. A aba Prévia do inspetor troca sozinha para
     "Mockups" e mostra o arquivo mais recente. Diga ao usuário onde olhar.
   - **Fora do Argus, com o superpowers instalado** (skill
     `superpowers:brainstorming` com o companheiro visual): use o companheiro
     visual dele para servir o mesmo HTML e acompanhar as escolhas.
   - **Sem nenhum dos dois:** diga o caminho absoluto do arquivo para abrir no
     navegador.

7. **Valide antes de implementar.** Pergunte com opções: "A", "B", "C"...,
   "Ajustar" (com texto livre). O cartão `argus-ask` aceita no máximo 4 opções:
   com 2 ou 3 mockups, ofereça cada letra + "Ajustar"; com 4 ou 5, ofereça as
   letras que cabem + "Ajustar" e diga que as demais estão no mockup (a letra
   pode voltar em texto). Itere no mesmo arquivo até a escolha.

8. **Implemente e confira no navegador real.** Só depois da escolha, implemente
   seguindo as regras do projeto (tokens, nada de cor direta em componente, se o
   projeto exigir). Abra a tela pronta em 1280 e 390 quando possível e confira
   hierarquia, legibilidade, quebra de linha, rolagem, foco de teclado e estado
   vazio. Corrija o que a leitura de código não mostra.

9. **Registre a decisão** em `DESIGN.md` na raiz (ou na seção "Estilo visual" do
   `BRIEFING.md`, se o pedido veio do briefing). Modelo mínimo:
   - direção: âncora e o que o produto deve parecer;
   - estilo e slug do catálogo;
   - paleta final com hex e contraste;
   - tipografia: família, pesos, escala;
   - espaço e forma: escala, raio, borda, sombra/elevação;
   - componentes: botão, campo, cartão, tabela, navegação e estados;
   - movimento: duração, easing, reduced-motion;
   - o que foi adaptado e por quê, e os anti-padrões evitados.

## Fontes de elementos (consultar sempre que precisar)

O índice completo, com licença e uso de cada fonte, fica em
[catalogo.md](catalogo.md) › Fontes de elementos. O roteiro é curto:

1. **Dá para fazer sem asset externo?** Prefira CSS e SVG inline: pesa menos,
   combina com o estilo e não tem licença a conferir.
2. **Precisa de asset?** Escolha a fonte pelo tipo: 3D, textura ou HDRI no Poly
   Haven; ícone e SVG no SVG Repo; UI, jogo e glifos de controle no Kenney; VFX
   no PVFX Foundry; foto no Unsplash ou Pexels; ferramenta ou inspiração no
   recursos.design e no Awesome Design Tools.
3. **Confira a licença antes de baixar.** CC0 dispensa crédito; as outras podem
   exigir atribuição ou proibir certo uso. Sem licença clara, não use.
4. **Peça só o que falta.** Não baixe o pacote inteiro: diga ao usuário o item,
   a fonte e o que será feito com ele, e embuta o resultado no mockup.
5. **Registre no `DESIGN.md`:** fonte, link, licença e o que foi adaptado.

## Skills que conversam com esta

Se estiverem instaladas e o usuário citar: `impeccable`,
`better-interface`/`better-accessibility`, `web-design-guidelines`,
`ui-animation`/`emil-design-eng`, `frontend-design`, `hallmark` ou `oil-ui`.
A ordem é esta skill escolhe e valida o mockup; a companheira entra depois, na
crítica, acessibilidade, movimento ou acabamento da implementação. Não rode
duas sobre a mesma etapa.

## Recursos de referência

- <https://styles.refero.design/>: sistemas de design reais de produtos, com
  cores, tipografia, espaço, componentes e `DESIGN.md`. Use um exemplo do mesmo
  setor para calibrar tokens; não copie marca nem layout.
- <https://github.com/Leonxlnx/taste-skill>: anti-slop, direção de arte e
  conferência no navegador.
- <https://github.com/oil-oil/oil-ui>: direções distintas, comparação lado a
  lado, revisão visual e governança de `DESIGN.md`.
- <https://github.com/finfin/awesome-frontend-skills>: para achar a skill
  companheira certa.

## O que não fazer

- Não implementar antes da escolha do usuário.
- Não copiar paleta e CSS de outro estilo sem dizer: a escolha é do usuário.
- Não pôr credencial, token ou dado real de cliente no mockup.
- Não entregar variações que são a mesma tela com a cor trocada.
- Não usar lorem ipsum, número inventado ou ícone de enfeite no lugar de conteúdo.
- Não usar emoji como ícone.
- Não usar asset externo sem licença conferida ou sem registrar a fonte.
- Não baixar o pacote inteiro quando um item resolve.
- Não deixar recurso externo no mockup: embuta o asset.
