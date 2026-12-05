---
name: estilos-ui
description: Use em briefing de projeto com interface, tela nova, redesign, troca de tema ou "mudar o visual". Pergunta ao usuário qual estilo de UI ele quer (catálogo de 67 estilos do uistyleguide.com), lê paleta, CSS e contraindicações do estilo escolhido e mostra mockups para ele validar antes de implementar. No Argus, os mockups aparecem na aba Prévia.
---
<!-- argus-estilos-ui v2: instalada e atualizada pelo Argus. Para editar sem perder a mudança, apague esta linha. -->

# Estilos de UI: escolher, mostrar, validar

Fonte de estilos: [catalogo.md](catalogo.md), resumo dos 67 estilos de
<https://www.uistyleguide.com/>. Cada estilo tem página em
`https://www.uistyleguide.com/style/<slug>` com paleta, CSS de referência,
quando usar, quando evitar e um prompt pronto para agente.

## Quando usar

- Briefing de um projeto que tem interface (a parte visual entra como uma das rodadas).
- Pedido de tela nova, redesign, "deixa mais bonito", tema novo, troca de paleta.

Não use para correção pontual de layout (um botão desalinhado não pede estilo novo).

## Passo a passo

1. **Entenda o produto antes de sugerir.** Leia o que já existe: tokens/tema,
   CSS, componentes, `BRIEFING.md`, `DESIGN.md`. Se o projeto já tem estilo
   definido e o pedido é só uma tela nova, siga o estilo existente e pule para
   o passo 4 com uma variação só.

2. **Pergunte o estilo.** Escolha no catálogo **3 estilos que combinem** com o
   produto (setor, densidade de dados, público) e ofereça-os numa pergunta com
   opções. No Argus, use o bloco `argus-ask` (o aviso de sistema descreve o
   formato); fora dele, a ferramenta de pergunta da CLI. Em cada opção, a
   `description` diz o efeito na tela, não repete o nome. Inclua sempre uma
   opção "Me mostre os três em mockup". Se o usuário citar um estilo pelo nome,
   ache o slug no catálogo.

3. **Leia a página do estilo escolhido** (`/style/<slug>`) e anote: paleta,
   efeitos e valores do CSS de referência, quando evitar e o prompt para agente.
   Se a leitura da página for negada (fora do modo Auto do Argus a busca na
   web pode pedir aprovação) ou falhar, não insista nem contorne: siga com o
   resumo do catálogo e diga ao usuário que paleta e valores são proposta sua,
   não os da página.
   Se o produto cai num "quando evitar" (por exemplo vidro em tela de muito
   texto, ou contraste baixo num app de acessibilidade crítica), **diga isso
   antes** e ofereça a alternativa mais próxima. Se o usuário pedir "o estilo X
   com outra paleta", mantenha forma, efeitos e ritmo do estilo e troque só as
   cores, conferindo contraste.

4. **Faça o mockup.** Um arquivo HTML por tela em `.argus/mockups/<tela>.html`,
   relativo à pasta em que você está trabalhando (no modo Isolado do Argus é a
   cópia do projeto, e a Prévia lê de lá também). Nome em minúsculas com hífen. Regras:
   - arquivo único: CSS e JS embutidos, **nada externo** (sem CDN, fonte web ou
     imagem remota; use pilha de fontes do sistema e SVG inline). Máximo 2 MB;
   - conteúdo real do projeto (nomes de tela, campos, números plausíveis), não lorem ipsum;
   - 2 ou 3 variações lado a lado ou em abas dentro do mesmo arquivo, rotuladas
     **A**, **B** e **C**, cada uma com uma linha dizendo o que muda;
   - contraste WCAG AA no texto, foco visível, `prefers-reduced-motion` e, em
     estilos translúcidos, `prefers-reduced-transparency` com fundo sólido;
   - não toque no código do projeto nesta etapa. `.argus/mockups/` não deve ir
     para o git: pergunte antes de mexer no `.gitignore`.

5. **Mostre ao usuário. Escolha pelo ambiente, nesta ordem:**
   - **Dentro do Argus** (o aviso de sistema fala da aba Prévia): basta gravar
     em `.argus/mockups/`. A aba Prévia do inspetor troca sozinha para
     "Mockups" e mostra o arquivo mais recente. Diga ao usuário onde olhar.
   - **Fora do Argus, com o superpowers instalado** (skill
     `superpowers:brainstorming` com o companheiro visual): use o companheiro
     visual dele para servir o mesmo HTML e acompanhar as escolhas.
   - **Sem nenhum dos dois:** diga o caminho absoluto do arquivo para abrir no navegador.

6. **Valide antes de implementar.** Pergunte com opções: "A", "B", "C",
   "Ajustar" (com texto livre). Itere no mesmo arquivo até a escolha. Só então
   implemente, seguindo as regras do projeto (tokens, nada de cor direta em
   componente, se o projeto exigir).

7. **Registre a decisão** em `DESIGN.md` na raiz (ou na seção "Estilo visual" do
   `BRIEFING.md`, se o pedido veio do briefing): estilo e slug, paleta final com
   hex, efeitos (raio, blur, sombra), tipografia, o que foi adaptado e por quê.

## Junto com a impeccable

Se a skill `impeccable` também estiver instalada e o usuário a citar, esta
skill escolhe o estilo e valida o mockup; a `impeccable` entra depois, para
crítica e acabamento da implementação. Não rode as duas sobre a mesma etapa.

## O que não fazer

- Não implementar antes da escolha do usuário.
- Não copiar paleta e CSS de outro estilo sem dizer: a escolha é do usuário.
- Não pôr credencial, token ou dado real de cliente no mockup.
