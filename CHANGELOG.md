# Changelog

O Argus segue versionamento semântico. Enquanto o app estiver na série 0.1.x, cada release
corrige ou reorganiza a interface sem mudar o formato dos dados salvos. A versão fica em cinco
lugares, que precisam andar juntos: `package.json`, `src-tauri/tauri.conf.json`,
`[workspace.package]` no `Cargo.toml` e, para o app do celular,
`src-mobile/tauri.conf.json` e `src-mobile/Cargo.toml`. Cada release tem uma tag `vX.Y.Z` e o instalador
`Argus_X.Y.Z_x64-setup.exe` anexado no GitHub.

## 0.1.21 — 2026-12-28

- **Sessões do Claude fora do Argus.** A lista de subagentes não mostra mais conversas como
  subagentes; sessões abertas no terminal aparecem no Início e em Segundo plano.
- **Interface.** Barra lateral agrupada, área Início, previsão de limite e Modo Foco.
- **Continuidade.** Agente reserva nas rotinas, aviso na web app do celular e busca no
  conteúdo das conversas (Ctrl+K).
- **Caracterização.** A conferência automática passa a rodar no máximo a cada 30 minutos por
  pasta (eram 10).
- **Economia e automação.** Sugestão de modelo por tipo de pedido, peso do contexto do
  projeto, ajuda no Ctrl+K e aba Git › Issues, que mostra os seus projetos com issue aberta
  (issue, conversa isolada e PR).

## 0.1.20 — 2026-12-23

MCP em todos os provedores, editor de mockup no navegador e configurações em janela
flutuante. Nenhuma mudança no formato dos dados salvos.

- **MCP de todos os provedores.** Ferramentas MCP lista e configura servidores do Claude
  Code, OpenCode, Codex e Gemini, no escopo global ou do projeto, com um formulário só
  (transporte, comando ou URL, variáveis e cabeçalhos).
- **Configurações em janela flutuante.** Saiu a área de tela cheia: a janela abre sobre o
  app, fecha com X, Esc ou clique no véu, e volta à área anterior. Mesmo desenho em todos
  os temas.
- **Editar mockup no navegador.** Prévia › Mockups › Navegador serve `.argus/mockups/` no
  loopback e injeta um editor com seleção, texto, estilo, classes, estrutura e desfazer.
  Nada é gravado no disco: o resumo volta para a caixa da conversa.
- **`/teach`.** Comando local que monta um curso sobre o projeto em `docs/curso/`,
  retomável pelo checklist, em vez de mandar um prompt gigante de uma vez.
- **Briefing mais curto.** O roteiro da entrevista encolheu e usa a ferramenta de pergunta
  nativa da CLI quando ela existe, com o bloco `argus-ask` como reserva.
- **Custo e contexto.** O seletor mostra o nome e a versão que a CLI resolve (Opus 5.6, e
  a variante 1M quando oferecida), a compactação vale também no meio do turno, subagentes
  usam Sonnet por padrão, há orçamento e fallback, e cada tarefa mostra custo acumulado e
  contexto médio por chamada, com aviso em 80% do gasto do dia.
- **Sessões de projetos removidos.** Pasta apagada deixa de ficar pendurada no app: as
  sessões ligadas a ela são encerradas, preservando worktrees isolados cuja pasta
  original sumiu.
- **Pequenos acertos.** Frases da interface começam com maiúscula; a faixa de abas não
  perde o clique quando transborda; o "Copiar" do cartão de sudo mostra quando falhou.

## 0.1.10 — 2026-12-02

Volta o instalador do Windows, agora assinado com a chave nova, e três correções
no trabalho com os agentes. Nenhuma mudança no formato dos dados salvos.

- **Windows de volta.** É a primeira versão para Windows com a chave nova do
  updater. **Quem tem a 0.1.8 ou anterior precisa instalar esta uma vez pelo
  instalador da release**; daí em diante a atualização automática volta a
  funcionar.
- **Comando liberado com a conversa aberta passa a valer.** A permissão nova
  ia só para conversas novas: a CLI já aberta seguia com a lista antiga e
  negava o mesmo comando. Agora a mudança reabre a CLI no turno seguinte,
  continuando a mesma sessão.
- **Menos espera antes de cada mensagem.** O ponto de retorno lia todo
  arquivo novo fora do `.gitignore`, e uma pasta de build solta chegava a
  segurar o pedido por minutos. Arquivo novo acima de 20 MB, ou o que passar
  de 5.000 arquivos ou 200 MB somados, fica fora do ponto de retorno, e o
  chat avisa quais pastas ficaram de fora. Desfazer o pedido não mexe nelas.
- **Modo Auto mais solto para consultas.** Comandos que só leem (processos,
  rede, discos, leitura de arquivo, versões das ferramentas, `gh` de consulta,
  pacotes instalados, Docker e git de leitura) passam sem esperar o
  classificador da CLI. O `find` que apaga ou executa continua negado.

## 0.1.9 — 2026-12-02

Correções para o Argus rodar no Linux, conferidas num CachyOS com NVIDIA, e uma
chave nova para o updater. Nenhuma mudança no formato dos dados salvos.

- **Chave nova do updater.** A chave privada anterior se perdeu, e a `pubkey` do
  `tauri.conf.json` foi trocada. **Quem tem a 0.1.8 ou anterior instalada no
  Windows não recebe esta versão pela atualização automática:** o app confere a
  assinatura contra a chave antiga. É preciso instalar a 0.1.9 uma vez pelo
  instalador da release; daí em diante a atualização volta a funcionar.
- **A conversa não congela mais no Linux com NVIDIA.** O renderizador DMA-BUF do
  WebKitGTK só apresentava um quadro novo depois de um evento de entrada, e o
  texto da resposta parava até o usuário mexer na janela. Com o driver da NVIDIA
  presente, o Argus liga `WEBKIT_DISABLE_DMABUF_RENDERER=1`, a menos que a
  variável já tenha sido definida. Conferido com uma resposta de cerca de 6.000
  palavras e a janela parada.
- **O que o agente faz sozinho aparece na hora.** Quando um comando em segundo
  plano terminava depois da resposta, a CLI acordava, trabalhava e respondia,
  mas a conversa só mostrava isso no pedido seguinte, horas depois. Agora a
  conversa volta a "trabalhando", mostra o turno ao vivo e pode ser cancelada.
- **Sai a página Auditoria das Configurações.** Ela dizia que o registro ainda
  não existia; a auditoria de verdade fica na área própria, na barra lateral.
- **Pasta de dados no lugar certo** (`argus_core::paths::data_dir()`):
  `%APPDATA%\argus` no Windows, `$XDG_CONFIG_HOME/argus` ou `~/.config/argus` no
  resto. O AppImage tentava gravar no diretório atual, que dentro da imagem é
  somente leitura.
- **Os agentes acham `cargo` e `python3`** quando o Argus é aberto pelo menu
  (`argus_core::login_path::apply()`): o PATH vem do shell de login, depois o
  herdado, e as pastas do AppImage por último. `PYTHONHOME`, `PYTHONPATH` e
  `PERLLIB` que apontam para dentro da imagem são removidos.
- **Pacote para Arch** (`scripts/empacotar-arch.sh`, pacote `argus-bin`), e
  `.gitattributes` com `text=auto` para a cópia vinda do Windows não aparecer
  inteira como alterada por fim de linha.

## 0.1.8 — 2026-12-01

Um campo `status` respondia por três coisas diferentes, e por isso a primeira a
terminar falava pelas outras: um turno acabando fazia um subagente ainda vivo
parecer interrompido — ou, pior, concluído. Esta versão separa os três ciclos de
vida, mostra o que está em segundo plano numa tela, e acrescenta um pacote para
Linux. Nenhuma mudança no formato dos dados salvos.

- **Três ciclos de vida, não um** (`crates/core/src/agents/segundo_plano.rs`). O
  turno, o trabalho em segundo plano e o processo da sessão passam a ter cada um
  a sua máquina de estados, com duas regras acima de qualquer evento: estado
  terminal **nunca regride**, e falta de evidência vira `unknown`, nunca
  `succeeded`. Afirmar que deu certo sem ninguém ter visto é o erro que não dá
  para desfazer depois, porque apaga o rastro de que houve dúvida.
- **O reinício deixa de apagar o que estava andando.** As tarefas são
  persistidas em SQLite; ao abrir, o que o banco dizia ativo volta como
  `unknown` **com a causa escrita** ("app fechado"), e a correção fica gravada —
  reabrir de novo não re-carimba. O que já tinha terminado volta exatamente como
  terminou.
- **Cinco origens alimentam o painel**, não só os subagentes: comando e build,
  servidor, rotina, sincronização e trabalho remoto. Servidor apenas *detectado*
  é rotulado **externo** em vez de ser atribuído ao Argus por semelhança de
  nome, e só é dado como encerrado depois de faltar em três varreduras — senão
  uma corrida entre varrer e lançar viraria um "terminou" falso.
- **A tela, dentro da área Agentes.** Mostra a árvore da conversa (o turno na
  raiz, os subagentes pendurados) e, à parte, o trabalho do próprio Argus
  agrupado por projeto. `unknown` aparece como **"Sem resposta"**, em tom de
  aviso e nunca de falha — é a mesma regra do núcleo sobrevivendo até a
  interface, que é onde ela costuma se perder. Junto vão o prazo do histórico em
  Configurações › Segundo plano e a lista dos subagentes da CLI.
- **"Iniciar registro" na Auditoria** (`crates/core/src/audit_rec.rs`). Copia a
  trilha para um arquivo de texto por um tempo escolhido, em
  `%APPDATA%/argus/auditoria`. Começa **do presente** — um arquivo que diz
  "gravado às 15h" com eventos das 9h dentro engana quem for ler; para o passado
  existe a exportação. E o prazo é obrigatório: gravação esquecida ligada vira
  arquivo crescendo sem ninguém olhando.
- **Pacote para Linux** (`.deb` e `.AppImage`), pelo fluxo `release-linux` no
  GitHub Actions. Tauri não compila para Linux a partir do Windows, de onde sai
  a release; então o pacote é construído num runner Ubuntu e anexado à release
  já publicada. Ele é **para instalar, não para se atualizar sozinho**: a chave
  do updater não vira segredo de repositório, que é a mesma decisão que mantém a
  publicação fora do CI.

## 0.1.7 — 2026-12-01

Dois agentes trabalhando na mesma pasta deixam de depender de sorte: um conta
ao outro o que está fazendo, e pode reservar o terreno antes de escrever a
primeira linha. O Argus também passa a servir o que sabe por MCP, e a janela
ganha a área Rotinas, o ícone novo e as duas animações. Nenhuma mudança no
formato dos dados salvos.

- **Recado de um agente para outro** (`crates/core/src/mural.rs`). O mural já
  anotava arquivos; agora leva mensagens na mesma linha do tempo, endereçadas a
  um agente, a um grupo ou a todos, com marca de leitura por destinatário. Um
  recado **não vence por tempo** como a anotação de arquivo — quem dormiu duas
  horas tem de acordar com o que lhe disseram —, então o freio é de tamanho. O
  aviso entra no começo do turno seguinte, e chega já no primeiro turno de uma
  sessão nova.
- **Terreno declarado antes, não depois.** A anotação conta o que já aconteceu;
  o `Brief` conta o que vai acontecer. `Mural::declarar` **recusa e não registra
  nada** quando os padrões colidem — o único caso em que o Argus se nega a
  dividir trabalho — e a recusa diz qual padrão invadiu qual, e de quem, senão o
  agente só sabe que falhou e repete o mesmo padrão. O casador de glob é
  próprio, sem dependência nova: `*` não atravessa barra, `**` atravessa, e com
  curinga dos dois lados a comparação erra para mais de propósito, porque
  colisão falsa custa uma recusa que se conserta estreitando o padrão, e colisão
  que passa batido custa trabalho sobrescrito.
- **O Argus serve MCP** em `POST /mcp`, com o mesmo token das outras rotas e no
  mesmo `127.0.0.1`: memória, projetos, mural e declaração de terreno por
  JSON-RPC. A recursão (um agente do Argus chamando o Argus) está resolvida por
  omissão de poder — nenhuma ferramenta daqui cria turno, tarefa ou subagente,
  então dá para ler e avisar, não para multiplicar.
- **Trabalho em segundo plano deixa de morrer calado.** O core passa a contar o
  que está vivo em cada conversa, de duas fontes que contam coisas diferentes: a
  lista corrente da CLI e os subagentes soltos, guardados por id e não por
  contagem — senão o fim de um subagente comum descontava um solto. Todo
  descarte do processo do agente avisa **no histórico** o que morreu junto, e
  não só na tela: o descarte costuma acontecer entre turnos, quando ninguém está
  olhando.
- **Rotinas.** "Tarefas agendadas" disputava o nome com a sessão de worktree,
  que no Argus também se chama tarefa. A grade repetia três controles por linha
  e só dizia ligado/desligado pelo cinza do texto; agora tem barra de estado,
  interruptor desenhado e ações no hover. O campo de hora nativo abria a lista
  do Windows por cima do formulário inteiro e saiu.
- **Ícone novo.** O anterior empilhava anel, seis olhos e íris, e em 32 px
  virava borrão: agora são três arcos girados 120 graus em volta de uma pupila,
  com variante de traço grosso para os tamanhos pequenos.
- **Duas animações.** Os três pontinhos pulando viraram a esteira — um traço se
  desenha, conclui e sai pela esquerda enquanto o próximo entra pela direita,
  que é o que o agente faz. E a janela não abre mais no seco: um obturador em
  tela cheia fecha e abre enquanto a interface se monta por baixo.
- **Aba Prévia** no inspetor, embutindo o servidor de desenvolvimento do
  projeto.
- **A ponte de validação diz qual lado caiu.** O "a janela não respondeu em 30s"
  servia para página morta, página ocupada e ação demorada; agora o `ui.mjs`
  consulta o `/saude`, que responde sem passar pela página, e separa os dois. A
  ação `tecla` passou a aceitar de verdade o `--seletor` que a ajuda anunciava:
  com a janela sem foco do Windows o alvo era o `body`, e a tecla nunca chegava
  ao campo.

## 0.1.6 — 2026-12-01

Quatro pendências pedidas para esta versão, mais o que apareceu no caminho: a
sessão ganha título próprio, a fila de sessões sai, a janela de uso do claude
passa a vir da conta e a atualização passa pelo gateway. Depois disso, uma
rodada em cima dos prints e dois defeitos achados nos logs de produção. Nenhuma
mudança no formato dos dados salvos.

- **Sem fila de sessões.** O semáforo de duas conversas simultâneas saiu: toda
  conversa começa o turno na hora. `Queued` virou só o instante entre criar a
  tarefa e o turno começar — e não se confunde mais com a fila do composer, que
  continua existindo.
- **Título próprio da sessão**, escrito pelo agente num modelo barato ao fim do
  primeiro turno, ou por você no menu da lista. Antes era a primeira frase do
  pedido, fixa para sempre.
- **Janela de uso vem da conta, de verdade.** A bolinha do compositor lê
  `GET /api/oauth/usage` — o mesmo endereço que o `/usage` da CLI interativa
  usa —, autenticado pelo token OAuth que a própria CLI guarda. O
  `rate_limit_event` do modo `-p` não dava conta sozinho: ele só informa
  `utilization` depois de passar de 90%, e nos turnos normais vinha sem
  percentual, apagando de quebra o último valor bom do ciclo. Agora o evento
  sem número não apaga mais nada dentro do mesmo ciclo, e segue como fonte de
  reserva. O endpoint é privado: qualquer falha cai na fonte antiga em silêncio,
  nunca em erro de tela, e o token nunca é gravado nem registrado em log.
- **A estimativa de uso por contagem de tokens saiu.** As janelas de 5 horas
  calculadas pelo plugin `usage-window` do OpenCode e pela reconstrução do
  histórico do Argus foram removidas, com os comandos de ajuste manual e limpeza
  de amostras. Nunca bateram com a cota real; agora a bolinha só mostra número
  que a conta confirmou.
- **Repetir não encerra mais o turno, só avisa.** A trava de três chamadas
  idênticas seguidas matava trabalho legítimo — reler um arquivo que outro
  agente está reescrevendo, ou repetir um comando esperando o estado mudar.
  Virou um aviso recolhido no histórico; quem decide parar é você, no
  "Interromper".
- **Duas conversas na mesma pasta não param mais nada.** O diálogo de
  confirmação saiu: o painel "Arquivos em uso" já conta quem está mexendo onde.
- **A compactação automática não corta mais trabalho vivo.** Ela descarta o
  processo da CLI e mata a árvore junto. Agora é adiada para o próximo turno
  quando há trabalho em segundo plano **ou** uma chamada de ferramenta do turno
  principal sem resultado — esta última não aparecia em contador nenhum e foi o
  que se perdeu no incidente de 01/12. Quando o descarte acontece mesmo assim, o
  aviso diz quantas tarefas e quantas chamadas foram junto, no histórico.
- **Atualização pelo gateway.** O app instalado pede o manifesto ao Worker do
  deploy-base, que só reescreve URLs — a chave de assinatura nunca sai da
  máquina. A release sai por `node scripts/publicar.mjs`; o CI só confere.
- **Subagente em segundo plano deixa de ser "interrompido".** Quando a CLI solta
  um subagente em segundo plano, o `tool_result` chega antes do fim dele. O
  Argus não emitia evento nenhum nessa virada, então a tela via um subagente sem
  fim — igual a um que tivesse morrido no meio — e o fim do turno rotulava os
  dois de interrompido, o que levava a relançar trabalho que estava andando.
- **A resposta de uma pergunta volta para o cartão.** A escolha ia ao agente
  como mensagem comum, e era o balão de fala que guardava o que fora escolhido;
  por isso o cartão dizia "já respondida" sem nada marcado. Agora o histórico
  grava as escolhas, e o cartão se remonta preenchido depois de recarregar.
- **A pergunta sem resposta continua clicável.** A regra era "está no último
  turno": bastava escrever qualquer coisa na caixa para a pergunta fechar calada.
  Quem fecha o cartão agora é a resposta.
- **Resumir a resposta**, por conversa (Opções → Resposta do agente): o agente
  termina o turno em até seis linhas, escrevendo para quem não acompanhou o
  passo a passo. É instrução no pedido, não reescrita do texto pronto — não
  custa chamada, não atrasa e não mexe em número nem em caminho de arquivo.
- **Citação em bolha.** O "Responder" despejava `> …` no rascunho e um trecho
  longo tomava a caixa inteira. Agora é uma bolha ao lado dos anexos, e só vira
  markdown no envio.
- **Barra única sobre o trecho marcado.** "Responder" e "Comprimir" se
  posicionavam cada um por conta própria e saíam desalinhados, um por cima do
  outro e por cima do texto marcado.
- **Crase tripla no meio da frase não vira mais bloco de código.** O parser
  partia em qualquer ocorrência de ` ``` `, inclusive dentro de um trecho em
  `código`: citar o nome de um bloco numa frase fazia todo o resto da resposta
  virar um bloco com destaque de sintaxe.
- **Log do turno não é mais escrito em dobro.** Num turno de 6,6 MB, metade era
  repetição: cada linha do stdout do host era gravada por quem lê o pipe e de
  novo por quem consome o canal. Medido: 5.977 linhas, 2.853 pares idênticos.
- **A saída das ferramentas do opencode volta para a conversa.** O `state.output`
  só era lido quando a ferramenta era `task` (subagente); para `shell`, `read`,
  `edit` e o resto era descartado. No banco: claude 1.993 chamadas para 1.896
  saídas (95%), opencode 8.558 para 1.286 (15%).
- **Dispositivos:** dá para recolher o painel da direita e deixar o espelho com
  a largura toda.
- **CPU/memória/GPU não estoura mais o cabeçalho** da conversa em tela estreita.

## 0.1.5 (2026-11-27)

Correções do que acontece entre um turno e o outro: a CLI que fica viva, o
ponto de retorno que demorava, a conversa ACP que travava e a janela de uso que
ignorava o claude. Nenhuma mudança no formato dos dados salvos.

- **Ponto de retorno 26× mais rápido.** O `snapshot` gravava o estado da pasta
  com um `git update-index` por arquivo alterado — um processo por arquivo. Agora
  é uma chamada só, com os caminhos pelo stdin. Medido numa pasta com 42
  arquivos alterados: 2,790 s para 0,106 s. O git em si levava 70 ms; o resto era
  custo de abrir processo. É o `snapshot_ms` no log do turno, que caiu da casa
  dos 3,4 s para a dos 600 ms em uso real.
- **A CLI não é mais encerrada entre turnos.** O processo que responde um turno
  atende o seguinte, e só morre quando o Argus manda. Isso já era a intenção, mas
  só tinha teste com provedor falso; agora há um teste que fala com a CLI `claude`
  instalada, em dois turnos da mesma conversa, e falha se o processo morrer depois
  de responder, se o segundo turno abrir outro processo ou se o host sobreviver ao
  descarte.
- **Conversa ACP não trava mais quando a sessão se perde.** Uma conversa
  `opencode-acp` cujo processo tivesse morrido (app reiniciado, por exemplo) ficava
  inutilizável: todo turno seguinte respondia em milissegundos com
  `session not found`. O `session_id` guardado pertencia a um processo morto — o
  `opencode acp` não compartilha sessão com o serviço — e o prompt ia direto para
  ele. Agora só o host reaproveitado pula a abertura da sessão; host novo sempre
  manda `session/load`, e se a sessão não existir mais, abre uma nova em vez de
  morrer. O histórico da conversa continua no banco do Argus; só o contexto da CLI
  recomeça.
- **Nenhum host sobrevive ao fim da conversa.** Todo pid de host aberto por uma
  conversa fica registrado, e o descarte varre essa lista: antes, um pid que
  saísse do mapa por outro caminho ficava vivo até o Argus fechar. Três saídas por
  erro no caminho ACP também deixavam o processo vivo e sem leitor, prendendo a
  conversa; as três agora encerram o host.
- **Janela de 5 horas também para o claude.** A bolinha de uso só conhecia o
  `state.json` do plugin `usage-window` do OpenCode, que não acompanha o claude.
  A segunda fonte calcula a janela do histórico do próprio Argus, pela mesma regra
  do plugin: a janela abre na primeira requisição depois que a anterior vence,
  `tokens = entrada + saída` (cache lido de fora) e uma requisição é um turno, não
  uma linha de uso. Sem amostra de rate limit não há o que calibrar, então o
  percentual só aparece depois de um limite manual — que é guardado no banco do
  Argus, não no arquivo do plugin.
- **Uso do OpenCode com o modelo que respondeu.** Metade das linhas de uso do
  OpenCode (3.633 de 6.164) estava sem modelo: o `run --format json` não imprime
  o modelo em lugar nenhum. O serviço sabe, e cada mensagem de assistente traz
  `model.providerID` e `model.id`. O turno cai nessa consulta quando a conversa não
  tem modelo escolhido nem padrão do provedor, e grava o que achou na tarefa — a
  consulta sai uma vez por conversa. Sessão sem resposta ou formato que mudar
  deixa a linha sem modelo, como antes: nenhum nome é inventado.
- **Mural de arquivos alinhado com o resto do painel.** "Arquivos em uso" era a
  única seção do painel Agentes fora da regra de espaçamento: encostava na borda
  esquerda e na seção de cima.
- **Log do turno diz a verdade sobre o processo.** A linha `cmd` saía antes de
  saber se haveria spawn, nos caminhos da CLI e do ACP, e registrava processo que
  o turno não abriu sempre que o host anterior era reaproveitado. Agora ela só sai
  no spawn, e o host reaproveitado se anuncia com o pid.

## 0.1.4 (2026-11-24)

Configurações em cartões e sessões mais fáceis de organizar. As duas colunas novas
em `tasks` (`archived` e `fork_of`) entram com migração e valores padrão: o
formato dos dados salvos continua o mesmo da série 0.1.x.

- **Configurações reorganizada (UI Bento).** Coluna centrada em 1080 px, texto de
  abertura mais curto e opções em cartões com rótulo e descrição. Aparência virou
  grade de temas, Contexto e Melhorar pedido mostram o que cada escolha faz, e
  Atalhos ficou em dois cartões de altura igual. Alvos de rádio de 32 px e banner
  de erro com mais destaque. A centralização vertical foi testada e descartada:
  o título pulava a cada troca de página.
- **Sessões: ramo e arquivamento em lote.** Forks do Claude Chat ganham o chip
  "ramo" na lista; sessões antigos não recebem marca retroativa. O rodapé da
  lista tem "Selecionar" e "Arquivadas": dá para marcar várias sessões e arquivar
  ou desarquivar todas de uma vez, além do item no menu de contexto. O estado
  fica no SQLite e a paleta Ctrl+K continua mostrando tudo, inclusive arquivadas.

- **Janelas de uso de 5 horas do OpenCode na bolinha do compositor.** O Argus lê o `state.json` do plugin `usage-window` e mostra cada `provider/modelo` ativo com tokens, requisições, limite estimado (manual ou mediana das amostras de rate limit), percentual e horário de reinício. Na própria linha dá para ajustar tokens e/ou requisições (`set_limit`) e apagar amostras e limite manual (`reset_samples`), com confirmação. A lista é relida ao abrir e a cada 30 segundos; janela vencida não aparece e sem calibração o percentual mostra "—". É a estimativa local do plugin, não a cota oficial do provider.
- **Comparação e validação das telas.** `scripts/comparar-telas.mjs` compara as nove fotos com um
  baseline congelado em `docs/telas/base/`, calcula SSIM e grava imagens de diferença; o relatório
  fica em `docs/telas/comparacao.md`. `scripts/validar-galeria.mjs` percorre os 27 cenários e exige
  área correta, galeria instalada, o conteúdo declarado em `esperar` e console sem erro — antes,
  a galeria só provava que a foto saiu. Rodado: 27/27 cenários passaram e nenhuma das nove telas
  mudou de verdade contra o baseline (SSIM médio 0,9980; o resto é ruído de relógio e player).
  Marcas `data-ponte` na barra de áreas e no estado vazio para o roteiro não depender de texto.
- **Pergunta com opções ilegível não vira JSON na tela.** O bloco `argus-ask` é lido com
  `JSON.parse`; quando o agente erra o JSON (uma chave faltando basta), o bloco voltava inteiro
  pelo caminho do markdown — mil caracteres de JSON cru, sem pergunta nenhuma e sem dizer que
  havia uma. Agora o bloco sai do texto de qualquer jeito e o lugar dele recebe uma linha:
  "o agente mandou uma pergunta com opções que não deu para ler".
- **Galeria de estados: Conversas e Dispositivos.** Eram as duas únicas áreas sem cenário, então
  só tinham sido vistas vazias. Entraram cinco: conversa com histórico (pedido, raciocínio,
  ferramenta que passou, ferramenta que falhou, aviso, resposta e a linha de uso), conversa sem
  pasta raiz, a pergunta com opções ilegível, três aparelhos conectados (um por Wi-Fi, um sem
  autorização) e o sidecar parado. Um cenário pode abrir uma aba de conversa (`sessao` em
  `cenarios.ts`): sem isso a área "chat" só sabia mostrar a conversa nova e vazia.
- **Nome do item não some mais atrás do recado**, nas listas laterais de 200 px. Um `meta` longo
  ("autorize a depuração no celular") quebrava em duas linhas e espremia o rótulo até zero: a
  linha ficava só com o aviso, sem dizer de qual aparelho era. O `meta` passou a ter corte com
  reticências, e na lista de aparelhos o estado vai curto ("não autorizado"), com o recado
  inteiro no `title`.
- **Melhorar pedido** (✨ ou Ctrl+I na caixa): reescreve o rascunho antes de ele ir ao agente —
  objetivo, o que muda, onde, o que não mexer e como saber que ficou pronto —, e o que estiver
  ambíguo vira uma lista "Em aberto" em vez de palpite. O texto volta para a **caixa**, com
  "Desfazer": nada é enviado sem você ver. Em Configurações › Agentes › Melhorar pedido dá para
  deixar desligado, só no botão (padrão) ou em todo envio. Roda um `claude -p` no modelo barato,
  fora da pasta do projeto e sem nenhuma ferramenta, então texto colado de fora não vira ação.
  As preferências do `Preferencias.md` entram na reescrita.
- **Briefing (entrevista) de projeto novo**: na primeira conversa de um projeto, a tela oferece a
  entrevista — o agente lê o que já existe, pergunta em blocos de quatro, não altera nada e no fim
  grava o `BRIEFING.md` com escopo, fora do escopo, restrições, critério de pronto e o que ficou em
  aberto. `/briefing` chama a qualquer momento.
- **Mural de arquivos**: o Argus anota sozinho em que arquivo cada agente e subagente está
  mexendo (ele já vê as ferramentas passarem) e conta isso aos outros no começo do turno
  seguinte — é assim que duas sessões na mesma pasta ficam sabendo uma da outra antes do
  diff, e não depois. Painel "Arquivos em uso" na aba Agentes, com destaque para o arquivo
  que tem mais de uma sessão dentro. É recado, não tranca: ninguém é impedido de escrever.
- **Ponte de validação** (`ARGUS_PONTE`): servidor de teste em `127.0.0.1` que deixa um
  script operar a janela de dentro, já que o WebView2 ignora clique e tecla sintéticos do
  Windows. `node scripts/ui.mjs clicar "Métricas"`, e `npm run teste:telas` passa pelas dez
  áreas conferindo que cada uma abre e que o console fica limpo. `node scripts/telas-print.mjs`
  navega e fotografa as nove áreas em `docs/telas/`, que é o que faltava para uma crítica de
  design ter evidência em vez de palpite.
- **Telas mais parecidas umas com as outras**, a partir da crítica dos nove prints: um só desenho de
  estado vazio (ícone, o que a tela faz e **o botão que resolve** — Git e Servidores diagnosticavam
  sem oferecer "Abrir pasta raiz"); tabela sem linha não desenha mais o cabeçalho de colunas sobre o
  nada; o texto secundário deixou de ter cor de link nos quatro temas; cabeçalho de área igual em
  todas, com o título pequeno porque a trilha do topo já diz onde você está; barra de estado com os
  acessórios numa bandeja à direita, sem número de processo; e botão desligado que ainda se lê.
  O texto do Terminal parou de mandar clicar num "+" que não existe.
- **Quatro telas, uma a uma.** *Conversas*: o cabeçalho da sessão não repete mais o nome da conversa
  (que já está na aba e na trilha) nem o "+" da barra de abas — o botão agora diz o que tem de
  próprio, "Conversas anteriores", com busca; e sem projeto nenhum a caixa deixou de mandar escolher
  um projeto enquanto o centro mandava abrir a pasta. *Dispositivos*: as abas Logcat, Apps, Arquivos
  e Rede existiam só para mandar você olhar a moldura ao lado — com isso "Logcat" e "Arquivos"
  apareciam duas vezes na mesma tela. Saíram; o painel mostra o aparelho e a configuração, e a
  moldura passou a dizer que é o painel do Screen-Mirror, com "abrir fora". *Métricas*: o cartão da
  janela do plano mostra o número de verdade (ele dizia que o Argus não sabia ler, o que deixou de
  ser verdade na 0.1.3), e o gráfico ocupa o cartão inteiro com uma escala que não desperdiça um
  terço da altura. *Configurações*: "Autowork" virou "Trabalho automático" e saiu de Extras — não é
  parente do mascote nem do tocador de música.
- **Responder a um trecho**: marcar um pedaço da conversa faz aparecer um "Responder" junto da
  seleção; clicar leva o trecho para a caixa como citação, com o cursor na linha de baixo. Perguntar
  sobre *aquele* parágrafo deixa de ser copiar, colar e marcar o `>` na mão.
- **Galeria de estados** (desenvolvimento): um cenário declara o que o backend responde a cada
  comando — valor, demora ou erro — e as telas de verdade aparecem vazias, carregando, com falha
  ou cheias, em quatro temas e em janela estreita. A interceptação é no `invoke` do Tauri, então
  nenhuma tela precisa saber que a galeria existe: o que é fotografado é o código que vai para o
  usuário. `node scripts/galeria.mjs`. Só entra pela ponte, só vive enquanto a janela estiver
  aberta e não grava nada. A troca passou do `__TAURI_INTERNALS__` (que o Tauri 2 injeta
  lacrado, e por isso a galeria caía calada) para o `invoke` de `src/api/commands.ts`.
- **Conversa do Claude mantém a CLI viva entre turnos.** Antes cada resposta encerrava o processo
  e levava junto os subagentes e os servidores que o agente tinha iniciado. O Argus agora abre um
  host por conversa e correlaciona o fim do turno pelo `command_lifecycle.command_uuid` ou por
  `user_message_uuids`, para um resultado de segundo plano não fechar a conversa. No cancelamento,
  interrompe só o comando do turno (`CTRL_BREAK_EVENT` no Windows, em grupo de processo próprio)
  e preserva o host quando a CLI confirma; sem confirmação, encerra a árvore como antes.
- **OpenCode mantém processos em segundo plano entre turnos** com o serviço compartilhado. A CLI
  2.3.0 não aceita vários prompts no mesmo `opencode run`; `opencode acp` existe, mas exige
  handshake e tratamento de permissões, e ficou registrado como opção futura.
- **Uso de CPU, memória e GPU no cabeçalho da sessão**, antes só no painel Servidores, e o cálculo
  do `diff` no modo isolado agora tolera um `index.lock` transitório em vez de mostrar o erro cru.

## 0.1.3 (2026-11-19)

Suporte às ferramentas da CLI do Claude, menos consumo e listas pessoais.

- Ferramentas MCP: servidores da CLI com estado, adicionar, remover e entrar (OAuth num
  terminal); plugins com ativar/desativar. "Atualizar CLI" em Provedores.
- Conversa: cartão de pergunta com abas e "Outra"; "Aprovar plano" no fim do Planejar;
  raciocínio ao vivo; avisos da CLI (nova tentativa na API, hook com falha); buscas na web com
  links; ramificar conversa; esforço, teto de custo por turno e modelo reserva no menu de opções.
- Painel Agentes: "Minhas tarefas" (o agente vê a lista e marca o que concluir), lembretes com
  notificação do Windows e andamento dos subagentes; "Parar" em processos em segundo plano.
  Aba Servidores no inspetor.
- Bolinha de uso do plano (janela de 5 horas e semanal, vindas da CLI).
- Ctrl+K funciona com o foco no espelhamento do celular; a paleta lista as abas abertas.
- Consumo: compactação automática a partir de 150 mil tokens e depois de pausa maior que a vida
  do cache; aviso de contexto grande na conversa; Métricas com acerto do cache, custo por tipo de
  token, conversas mais caras e turnos que regravaram o cache; preço de escrita do cache de 1 h.
- O agente é avisado de que o fim do turno encerra os comandos em segundo plano e sobe servidores
  duradouros como processo independente.
- Autocompletar sem os comandos de barra que só funcionam no terminal da CLI.

## 0.1.2 (2026-11-19)

Uso como o Claude Code no VS Code: ver [docs/USO_COMO_CLAUDE_CODE.md](docs/USO_COMO_CLAUDE_CODE.md).

- Planejar / Normal / Bypass por conversa, escolhidos já antes do primeiro envio. O Planejar do
  claude não usa mais o `--permission-mode plan` (a CLI trocava haiku por sonnet).
- "Voltar a este ponto" em cada pedido (`refs/argus/t<id>/<n>`, sem mexer em índice nem branch).
- Funções da extensão do VS Code: Alt+K, chips de arquivo em foco e de erros, rejeitar trecho,
  "Liberar e repetir"; Alt+K mostra uma conversa quando nenhuma está à vista.
- Tarefas agendadas e "Iniciar com o Windows"; preferências e memória em `_Argus/` no vault.
- Auto-work usa o mesmo arquivo de pendências do inspetor; configuração por projeto sem
  depender de `/` ou `\`.
- OpenCode com `--standalone`: a política do modo Restrito passa a valer.
- Compactação automática, texto ao vivo, uso estimado de turno cancelado.
- Aparência: tamanho da interface e fonte do código; paleta com ícones; aviso quando o servidor
  que o agente subiu cai, com "Iniciar pelo Argus".

- Builds: uma execução não é mais dada como encerrada quando um elo da corrente de processos
  termina. Um build é `npm run …` chamando `cargo`, que chama um `rustc` por alvo; cada processo
  que acaba fazia a tela dizer "encerrado" com o build ainda rodando (aconteceu com o APK, que
  compila um alvo do Android por vez). Agora a execução adota os descendentes e só termina
  quando a corrente inteira some.
- Servidores: a lista agora enxerga servidor que roda na pasta do projeto da sessão mesmo fora
  da árvore de processos dela — é o caso do opencode, que executa os comandos por um daemon
  próprio, anterior ao Argus (por isso o dev server do projeto não aparecia nem no computador
  nem no celular). Esses entram marcados como **"pela pasta"**, para não se confundirem com os
  que descendem do processo lançado pelo Argus.
- Túneis: `cloudflared`, `ngrok` e `tailscale funnel` são reconhecidos pela linha de comando e
  viram o selo **"exposto"** no servidor da porta publicada, com o endereço público lido da API
  local da própria ferramenta (nada sai da máquina). Dá para copiar o endereço, abrir e
  **fechar só o túnel**, sem derrubar o servidor. Vale no computador e no celular.
- Permissões: nível novo **"Compilar e testar"**, ligado por padrão — `npm run`, `pnpm build`,
  `cargo test`, `npx tsc`, `pytest`, `go test`, `dotnet build`, `make`, `node <script>` e
  companhia deixam de ser negados ao agente, inclusive no auto-work. Instalar dependência e
  publicar continuam de fora. Dá para desligar no geral ou por projeto (Configurações ›
  Permissões).
- Inspeção: `grep`, `rg`, `findstr`, `Select-String`, `sort`, `diff`, `file` e afins entram no
  conjunto padrão. Procurar texto no projeto era negado, e o agente parava no meio do trabalho
  (visto em tarefas reais). `find` do unix e `sed` ficam de fora: apagam e escrevem arquivo.
- Celular: comando negado agora tem o botão **"Liberar neste projeto"**, como no computador
  (`POST /api/permissions/allow`); antes só dizia para liberar no computador.
- Aplicativo do celular (APK) em Tauri 2, em `src-mobile/`: a casca nativa traz só a tela de
  pareamento e abre a interface servida pelo computador, então o aplicativo acompanha as
  atualizações do Argus sem gerar outro APK. Ajustes ganham "Trocar de servidor" quando o
  acesso vem do aplicativo. Como gerar: `src-mobile/README.md`.
- Celular: as linhas de ferramenta abrem como no computador — comando rodado, resultado,
  estado (rodando, concluída, falhou), lista de tarefas e o raciocínio do modelo. Antes só
  mostravam a entrada em JSON e nunca a saída.
- Celular: o app agora anexa imagens da galeria (ou da câmera) ao pedido, tanto numa conversa
  nova quanto na resposta a uma em andamento. A foto é reduzida no aparelho, gravada na pasta
  de anexos do Argus por `POST /api/uploads` e vai ao agente pelo caminho, como no computador.
- Conversa: enquanto o turno roda, só os últimos passos ficam à vista; os anteriores recolhem
  em "N passos antes". Caminhos compridos nas linhas de ferramenta são encurtados pelo meio
  (o caminho inteiro continua no tooltip).
- Animações: a linha "trabalhando" mostra o passo atual (ferramenta, raciocínio ou resposta)
  com pontos em onda; cada passo novo entra com um deslize curto e a bolinha de "rodando" ganha
  um halo. Tudo desligado com `prefers-reduced-motion`.

## 0.1.1 (2026-11-17)

- Interface reorganizada pelo mockup `docs/mockups/argus-telas.html`: barra de ícones com áreas
  em tela cheia, paleta de comandos (Ctrl+K) e inspetor da conversa (Ctrl+.).
- Telas novas ou refeitas: Início, Agentes (linha do tempo), Git (PRs e revisão de alterações),
  Servidores, Dispositivos, Métricas, Terminais e Configurações (permissões em tabela).
- Temas novos: Ardósia (ciano), Grafite (âmbar) e Noite (violeta).
- Uma barra de status só; "Ver alterações" abre a revisão na área Git.
- Erros de interface mostram uma tela com a mensagem em vez de deixar a janela em branco.

## 0.1.0

- Primeira versão em Tauri.
