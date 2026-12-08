# Briefing — Ilha do Argus, Vidro personalizável e revisão de design

_Registrado em 2026-12-08 a partir da entrevista com o desenvolvedor. Tudo aqui foi confirmado por ele, salvo o que estiver em **Decidido sem perguntar**. Nenhuma implementação foi feita ainda._

## Problema

O Argus não tem uma superfície de consulta rápida fora da janela principal. Quem trabalha com agentes precisa alternar para o Argus para saber o que está tocando, quanto já gastou, quais conversas estão abertas e se um turno terminou. A ilha resolve isso com uma pílula flutuante no estilo Coucou, sempre visível e arrastável para qualquer borda.

Hoje o tema Vidro tem paleta fixa de jade e ouro e o fundo não é configurável. Também falta um passo repetível de revisão de design usando a skill `apple-design`.

## Usuários

- Desenvolvedor único que usa o Argus no dia a dia com Claude Code, OpenCode, Codex e Gemini.
- Trabalha em Windows e Linux.
- Quer acompanhar música, uso, conversas e pedidos de agente sem sair do app em que está.
- Sem multiusuário, conta ou sincronização externa.

## Escopo da primeira entrega

### Ilha

- Janela Tauri separada, sem moldura, transparente, sempre no topo e fora da barra de tarefas; abre junto com o Argus e não rouba o foco.
- Sempre compacta; expande ao passar o mouse. Nas bordas superior e inferior fica horizontal; nas laterais, vertical.
- Arrastável para qualquer uma das quatro bordas, com encaixe e margem; lembra borda e posição e reabre no monitor da janela principal, com fallback para o monitor primário.
- Estado de aviso: expande sozinha quando um turno de agente termina, falha ou para.

### Conteúdo

- **Mídia:** capa, título, artista, progresso e play/pause/anterior/próxima. Windows pelo SMTC; Linux por MPRIS, com dependência direta `dbus` autorizada nesta entrevista. Sem sessão de sistema, cai no player local existente.
- **Uso:** tokens e custo de hoje e janela de 5h, com os mesmos números e o mesmo formato pt-BR da interface principal.
- **Conversas:** as cinco não arquivadas mais recentes, com provedor e estado; clique traz o Argus à frente e abre a conversa; "ver todas" abre a lista no Argus.
- **Avisos:** fim de turno com nome da conversa e resultado; som curto apenas quando o Argus, incluindo a ilha, não está em foco.

### Ações

- Player: play/pause, anterior e próxima.
- Conversas: abrir no Argus e dispensar aviso.
- Permissões: o card mostra comando e conversa; **Permitir** e **Negar** agem com um clique no pedido exato. **Sempre** não aparece na ilha e só existe na janela principal.
- Perguntas do agente: responder na ilha, com uma ou várias opções, até quatro, e "Responder no Argus" como saída.

### Vidro

- Seletor de cor ao vivo que gera um gradiente de duas paradas a partir da cor escolhida, harmonizado com a paleta do Vidro.
- O mesmo gradiente vale para o fundo do tema Vidro e para o tingimento do vidro da ilha.
- Prévia imediata, persistência e restauração do jade original. Contraste AA conferido nos dois lugares.

### Aparência da ilha

- Direção **B · Spatial UI (visionOS)** como padrão.
- **C · Notch OLED** disponível como aparência alternativa, escolhida nas configurações.
- A · Liquid Glass não entra na implementação; fica só no mockup.

### Revisão de design

- Skill própria `revisao-design` em `.claude/skills/`, baseada na `apple-design`.
- Roda sobre tela, mockup ou código, com checklist e relatório de achados; deve ser executada antes de declarar uma mudança de interface pronta.

### Plataformas

- Windows e Linux.
- Linux validado nesta máquina; Windows validado pelo usuário na máquina dele.

## Fora do escopo

- Ilha com o Argus fechado, bandeja do sistema, app do celular ou versão web.
- "Sempre" na ilha; aprovação de ferramenta para sempre só na janela principal.
- Notificação por toast do sistema; o aviso é a ilha mais o som.
- Substituir o player ou o pet da barra de status; ambos continuam.
- Personalizar outros temas além do Vidro; a escolha não vale para Bento, Oceano, Ardósia, Grafite ou Noite.
- Estilo A (Liquid Glass) implementado.
- Chat por texto, ditado, arrastar arquivo, relógio, correio, memória ou qualquer paridade ampla com o Coucou.
- Esconder a ilha quando ociosa, modo "só com aviso" ou auto-ocultar.
- Funcionar sobre jogo em fullscreen exclusivo ou aplicativo elevado.

## Restrições

- Tauri 2, React 18 com TypeScript e Rust; a ilha usa o mesmo bundle do frontend com uma flag de janela e sincroniza estado por eventos do Tauri.
- Nenhuma dependência nova além do `dbus` direto no crate do desktop, autorizado nesta entrevista para o MPRIS no Linux.
- Nada de recurso externo, CDN, fonte web ou imagem remota; a interface e a ilha são offline.
- Cores só pelos tokens; nenhum hex solto em componente. A ilha repete os tokens do Vidro.
- Sem segredo, token ou chave em código, log, mockup ou documentação.
- A janela da ilha não pode roubar foco nem aparecer na barra de tarefas; aprovação não pode ser aplicada a pedido vencido, usando o ID do pedido.
- Som só fora de foco, com interruptor nas configurações; nada de tocar em loop.
- Não quebrar sessões, permissões, rotinas, player local, temas existentes nem a web app do celular.
- Gates: `npm run typecheck`, `cargo test --workspace`, `cargo check -p argus-desktop`, `npm run teste:celular`, `npm run build` e `node --check crates/core/assets/remote/app.js`.
- Trabalho em cima da árvore atual, que tem mudanças não commitadas de outra tarefa; não sobrescrever.

## Estilo visual

- Base **B · Spatial UI (visionOS)**: camadas de vidro, desfoque de 18 px, raio de 30 px, módulos elevados, borda de luz e sombra longa; paleta jade e ouro do Vidro.
- Alternativa **C · Notch OLED**: pílula preta opaca, raio de 24 px, sem blur e alto contraste.
- Tipografia do app (Geist); números tabulares; texto de interface em pt-BR, sem emojis.
- Contraste AA, foco visível, `prefers-reduced-motion` e `prefers-reduced-transparency` com fundo sólido.
- Mockup aprovado para orientar a implementação: `/home/shinuu/Desenvolvimento/Projetos/Argus/.argus/mockups/ilha.html`, com abas A, B e C; B escolhida e C mantida como alternativa.

## Critério de pronto

- [ ] Ilha abre junto com o Argus, no monitor da janela principal, na última borda e posição, sempre compacta, acima das outras janelas, sem entrada na barra de tarefas e sem roubar foco.
- [ ] Arrastar para topo, base, esquerda e direita encaixa e persiste; laterais usam layout vertical.
- [ ] Mídia do sistema aparece com capa e controles no Windows (SMTC) e no Linux (MPRIS); sem sessão, o player local continua funcionando.
- [ ] Uso e janela de 5h batem com a interface principal, no formato pt-BR; modelos gratuitos custam zero.
- [ ] Exatamente as cinco conversas não arquivadas mais recentes aparecem, atualizam ao vivo e abrem a sessão certa no Argus; "ver todas" abre a lista.
- [ ] Fim de turno expande a ilha com conversa e resultado; o som toca só com Argus e ilha sem foco; o interruptor silencia e persiste.
- [ ] Permissão mostra comando e conversa; Permitir e Negar agem no pedido exato com um clique; Sempre não aparece; pedido vencido não pode ser aprovado.
- [ ] Perguntas de uma ou várias opções podem ser respondidas na ilha, com fallback para o Argus.
- [ ] Seletor do Vidro atualiza fundo do tema e vidro da ilha ao vivo, persiste, restaura o jade e mantém contraste AA.
- [ ] B é o padrão e C pode ser escolhido e persiste; todos os estados, compacta, expandida, aviso, permissão e pergunta, funcionam nas duas aparências e nas quatro bordas.
- [ ] Skill `revisao-design` existe, roda sobre a ilha e o Vidro e produz relatório; achados críticos foram corrigidos.
- [ ] Gates acima passam; Linux conferido na janela real; Windows conferido pelo usuário.

## Riscos

- Janela transparente e sempre no topo no Linux/Wayland pode variar por compositor; blur, foco e posição precisam de teste real e de um fundo sólido de fallback.
- MPRIS varia por player e navegador; a capa pode faltar ou vir grande; limitar tamanho e cachear.
- Duas janelas Tauri com estado duplicado podem divergir; manter uma fonte de verdade e um único listener de eventos.
- Aprovar permissão numa janela flutuante aumenta o risco de clique errado; comando visível, ID do pedido e ausência de "Sempre" reduzem, mas não eliminam.
- A ilha sempre visível pode cobrir conteúdo; encaixe nas bordas ajuda, mas ainda pode atrapalhar; aceitar mover e persistir.
- O seletor de cor pode gerar combinações ilegíveis; aplicar limite de contraste e restaurar o jade.
- Duas aparências, B e C, dobram a superfície de CSS e de teste.
- O som pode incomodar; só fora de foco e com interruptor.
- Windows não é validável nesta máquina; build verde não substitui rodar a janela.
- A árvore tem mudanças não commitadas de outra tarefa; a implementação precisa isolar o que é desta entrega.

## Em aberto

- [ ] Aparência final de B na janela real; o mockup é direção, não pixel final. Validar com a skill de design e com o usuário.
- [ ] Cobertura real do MPRIS nos players usados, como Spotify e navegador, e o comportamento quando há mais de uma sessão.
- [ ] Validação no Windows, a ser feita pelo usuário, com data e resultado registrados.
- [ ] Comportamento em Wayland/KDE com blur e always-on-top; se falhar, decidir entre fundo sólido e limitação de plataforma.
- [ ] Formato final do card de pergunta com três ou quatro opções na largura da ilha.

## Decidido sem perguntar

- Janela separada carregando o mesmo frontend com uma flag de janela; configuração e posição no `localStorage` já usado pelo tema.
- Monitor da janela principal, com fallback para o primário; posição e borda persistidas por monitor.
- Player e pet da barra de status continuam; a ilha é uma superfície adicional.
- Configurações em Aparência: aparência B/C, som, reposicionar a ilha e o seletor de fundo do Vidro.
- Som sintetizado de duas notas, sem arquivo novo, em volume baixo; silencia com Argus principal ou ilha em foco.
- Aviso só para tarefas de agente, não para builds ou servidores; vários avisos viram um selo com o mais recente.
- Expansão automática por 8 s; não recolhe enquanto o mouse estiver sobre a ilha ou houver pedido pendente.
- Conversas ordenadas pela atividade mais recente; "ver todas" abre a lista no Argus.
- Perguntas usam o mesmo componente e cartão do Argus; fallback "Responder no Argus".
- Sem toast do sistema e sem "Sempre" na ilha.
