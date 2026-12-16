---
name: caracterizar
description: Use antes de refatorar ou mexer em código sem testes (legado), ou quando o usuário pedir "caracterizar", "testes de caracterização", "congelar o comportamento" ou "guardas antes de mexer". Monta testes que registram o que o código faz hoje (não o que deveria fazer), congela a saída em testes/esperado.txt e registra o projeto em .argus/caracterizacao.json para o Argus conferir sozinho no fim de cada turno.
---
<!-- argus-caracterizar v1: instalada e atualizada pelo Argus. Para editar sem perder a mudança, apague esta linha. -->

# Caracterizar: congelar o comportamento antes de mexer

Teste de caracterização não julga se o código está certo. Ele fotografa o que
o código faz hoje, para que qualquer mudança de comportamento durante uma
refatoração apareça como diferença. Diferença não é falha do teste: é
comportamento que mudou, e quem decide se a mudança é desejada é o usuário.

## Quando usar

- Antes de refatorar, reorganizar ou trocar a implementação de uma área sem testes.
- Pedido de "caracterizar", "congelar o comportamento", "testes antes de mexer".

Não use para escrever testes de uma funcionalidade nova (aí o teste descreve o
que deve acontecer, não o que já acontece).

## Roteiro

1. **Área.** Se o pedido não diz qual área, pergunte. Liste os pontos de
   entrada dela, começando pelo que é cálculo puro (totais, impostos,
   descontos, formatação), que é o mais barato de fotografar e o mais caro de
   quebrar.
2. **Casos.** Para cada ponto de entrada, escolha entradas que passem pelos
   ramos do código: valores comuns, zero, negativos, limites, arredondamento,
   combinações que o código trata à parte (UF, tipo de cliente, regime). Leia
   os `if`/`case` para achar os ramos; não invente regra.
3. **Programa de teste.** Na linguagem do projeto, num diretório `testes/`,
   sem alterar o código de produção (no máximo tornar visível o que precisa
   ser chamado). Cada verificação imprime **uma linha estável**:

   ```
   área | caso | valor
   ```

   Nada de data, hora, caminho absoluto, número de processo, ordem de
   dicionário ou qualquer coisa que mude entre execuções. Valores com casas
   decimais saem sempre com o mesmo formato.
4. **Comando.** Um comando que compila (se precisar) e roda o programa,
   gravando a saída em `testes/atual.txt` (ou só imprimindo; o Argus pode
   comparar a saída do comando). Termina com código 0 mesmo quando há
   diferença (quem compara é o Argus) e em menos de 2 minutos. Se o
   programa abre janela, banco ou rede, isole isso; teste que trava é pior que
   teste nenhum.
5. **Determinismo.** Rode duas vezes. Se as duas saídas diferem, corrija a
   causa antes de seguir.
6. **Congelar.** Copie a saída para `testes/esperado.txt`. A partir daqui o
   `esperado.txt` **não se edita à mão**: só se atualiza quando o usuário
   aceitar uma diferença, rodando o comando e copiando o atual por cima.
7. **Registrar no Argus.** Crie `.argus/caracterizacao.json` na raiz do projeto:

   ```json
   {
     "comando": { "windows": "powershell -NoProfile -ExecutionPolicy Bypass -File testes/rodar.ps1", "unix": "sh testes/rodar.sh" },
     "esperado": "testes/esperado.txt",
     "atual": "testes/atual.txt",
     "tempo_s": 120
   }
   ```

   `comando` pode ser um texto só, quando serve aos dois sistemas. Sem
   `atual`, o Argus compara a saída do comando. Com esse arquivo, o Argus roda
   o comando sozinho no fim de cada turno que editou arquivo ou rodou comando,
   compara linha a linha e mostra o resultado no chat; quando há diferença, o
   resultado vai junto com o próximo pedido. **Não crie hook de `Stop` para
   rodar os testes**: no Argus isso rodaria duas vezes.
8. **Guardas.** Acrescente ao `AGENTS.md` (ou `CLAUDE.md`) do projeto:

   ```
   - Diferença em testes/esperado.txt é comportamento que mudou: pare, mostre a
     diferença e pergunte antes de seguir.
   - Nunca editar testes/esperado.txt à mão; só atualizar com pedido do usuário.
   - Antes de declarar uma mudança pronta, rodar a caracterização sem diferenças.
   ```

   O Argus também avisa quando o `esperado.txt` foi alterado durante um turno.
9. **Relato.** Diga quantas verificações e em quantos lugares, o comando, e o
   que ficou de fora (e por quê).

## Quando aparece diferença

- Mostre ao usuário as linhas que mudaram e a causa provável.
- Mudança esperada (era o objetivo do pedido): pergunte se pode atualizar o
  `esperado.txt`.
- Mudança não esperada: desfaça ou corrija antes de continuar.
