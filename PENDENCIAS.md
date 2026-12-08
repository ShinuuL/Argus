# Argus: integração de outros projetos

_Criado em 2026-11-16. Complementa o [PROXIMOS_PASSOS.md](PROXIMOS_PASSOS.md)._

A meta é que o Argus seja o hub único das ferramentas de desenvolvimento. Três projetos separados entram nele como módulos:

| Projeto | O que é hoje | Stack | Como entra no Argus |
|---|---|---|---|
| **Screen-Mirror** | espelha e controla celulares Android por ADB e scrcpy; tem MCP para agentes e API HTTP | Node 22 + TS, web sem framework | **sidecar** primeiro; porte gradual para Rust depois |
| **Gerenciador de Portas** | portas TCP/UDP, processos, conflitos, firewall, faixas reservadas | C# .NET 8 WPF + WebView2 | **porte para Rust** (`argus-core::ports`); a UI web é reaproveitada |
| **AllSeenEye** | captura de tráfego no próprio celular (VPN local), proxy MITM, scan Wi-Fi, conteúdo didático | Kotlin + Compose (Android) | **continua como app Android**; o Argus o instala, controla e lê os dados pelo módulo do Screen-Mirror |

---

## 0. Base comum (fazer antes dos módulos)

- [ ] **Registro de módulos.** Cada ferramenta vira uma aba ou tela de apoio aberta pelo rodapé da barra esquerda (como `servers/`, `metrics/`), com comandos Tauri em `src-tauri/src/commands/<modulo>.rs` e a lógica em `crates/core/src/<modulo>/`.
- [ ] **Gerenciador de sidecars** no core: inicia, faz health-check, reinicia e encerra processos auxiliares junto com a janela. Reaproveita `procs` e `servers`. Serve para o Screen-Mirror (Node) e para futuros auxiliares.
- [ ] **Helper elevado.** Matar processos de outros usuários, parar serviços e mexer no firewall exigem administrador. O Argus **não** deve rodar inteiro elevado. Proposta: um executável pequeno `argus-elevated.exe`, iniciado sob demanda via UAC, que fala com o app por named pipe e só aceita uma lista fechada de comandos. Toda ação vai para o log de auditoria.
- [ ] **Política e auditoria unificadas.** Juntar `permissions` (comandos liberados ao agente) com o `policy.ts` do Screen-Mirror (modos leitura/interativo/total, apps bloqueados, limite de taxa, `audit.log`) numa política única em `%APPDATA%\argus\`, com tela de edição em Configurações.
- [ ] **Ferramentas para os agentes.** Expor os módulos novos aos agentes do orquestrador (portas, celular, captura) como ferramentas MCP servidas pelo próprio Argus, sempre passando pela política.
- [ ] **Componentes de UI.** Tabela filtrável, selo de status e painel de detalhes compartilhados, seguindo `tokens.css` e os ícones Lucide. **05/12/2026:** `DataTable`, `Chip`, `StatusDot` e `AreaHeader` existem em `src/ui/components.tsx`; falta o filtro dentro da tabela. **08/12/2026:** `DataTable` ganhou `filterText`/`filterLabel`: campo acima da tabela (mesmo desenho da busca de Servidores), sem diferenciar maiúsculas nem acentos, contagem "N de M", Esc limpa, e filtro sem resultado mostra "Nada com …" com "Limpar filtro" sem esconder o campo. Ligado no Git (Repositórios, PRs, Inatividade) e em Rotinas; Servidores segue com a busca própria. Typecheck e build passaram; falta ver na janela.

---

## 1. Gerenciador de Portas → módulo `ports`

O backend é pequeno e cada serviço tem interface própria, então portar é mais barato do que manter .NET junto do app. O Argus já lista servidores e processos (`procs`, aba Servidores), e o módulo de portas fica ao lado deles.

### Reaproveitamento

| Origem (C#) | Destino (Rust) | Observação |
|---|---|---|
| `NativeMethods.cs` + `PortService.cs` | `core/ports/scan.rs` | crate `windows` (`GetExtendedTcpTable`/`UdpTable`, IPv4 e IPv6) ou `netstat2` |
| detecção de conflito (`PortService`, `MainViewModel`) | `core/ports/conflict.rs` | mesma regra: mesma porta e protocolo com mais de um listener |
| `ProcessService.cs` (WMI) | `core/ports/process.rs` | `sysinfo`; `wmi` só para linha de comando quando faltar |
| `ServiceService.cs` | `core/ports/service.rs` | crate `windows-service`; parar serviço vai pelo helper elevado |
| `FirewallService.cs` | `core/ports/firewall.rs` | `netsh advfirewall` com os mesmos argumentos; regra renomeada para `Argus Block :{porta}`; vai pelo helper elevado |
| `ReservedPortService.cs` | `core/ports/reserved.rs` | portar as regex dos dois formatos de saída; nunca falha |
| `ExportService.cs` | `core/ports/export.rs` | CSV/JSON |
| `PortEntry` / `Settings` | structs serde + tipos em `src/api/` | manter os contratos JSON para reaproveitar o `app.js` |
| `Assets/Web/app.js` + `styles.css` | `src/views/ports/` | reescrever em React usando a lógica de filtros e busca; trocar `hostObjects.backend.*Json()` por `invoke` |
| `GerenciadorDePortas.Tests` | testes em `core/ports` | usar os casos como checklist do porte |

**Descartar:** Views XAML, ViewModels, ponte COM do WebView2 e ícone de bandeja do WPF.

### Etapas

- [ ] P1. `scan` + `conflict` + `reserved` em Rust, com testes copiados dos casos do xUnit.
- [ ] P2. Aba **Portas** no painel direito: tabela, busca (inclusive na linha de comando), filtros TCP/UDP e estado, selo de conflito, atualização a cada 2 s só com a aba visível.
- [ ] P3. Ações: encerrar processo ou árvore (com confirmação nativa), parar serviço, bloquear porta. As que precisam de admin vão pelo helper elevado.
- [ ] P4. Integração com o resto do Argus:
  - antes de subir um servidor de projeto, avisar se a porta já está ocupada e por quem;
  - selo de porta reservada (Hyper-V/WSL) ao lado dos servidores;
  - ação "liberar porta" no menu de contexto de um servidor.
- [ ] P5. Exportar CSV/JSON. Itens da v2 da spec (histórico, bloqueio por IP, cards) entram depois.
- [ ] P6. Arquivar o repositório antigo, apontando para o Argus no README.

---

## 2. Screen-Mirror → módulo `devices` (celulares Android)

O Screen-Mirror funciona e tem MCP pronto. Reescrever o protocolo do scrcpy de cara é caro, então entra primeiro como sidecar e é portado aos poucos.

### Fase A: sidecar (sem mudar o projeto)

> **Feito em 2026-11-16 (branch `integracao-screen-mirror`):** `argus-core::devices` inicia, confere e encerra o Screen-Mirror; a aba **Dispositivos** embute o painel completo num iframe (sem mudar o Screen-Mirror) e lista os aparelhos. Conferido na janela em 2026-11-19 (SM-M556B por USB, Android 16): o auxiliar sobe em 127.0.0.1 com porta livre, a lista mostra o aparelho, o espelho roda ao vivo (~11 fps) com logcat, controles e Info; a aba **Celular** (espelhamento como aba do editor) abre ao lado das conversas. Falta empacotar.

- [ ] A1. Empacotar o Screen-Mirror como recurso do Argus e iniciá-lo com `node src/cli.ts serve` pelo gerenciador de sidecars, em `127.0.0.1` com porta livre escolhida pelo Argus (`SM_PORT`). Requisito: Node 22.18 ou mais novo; avisar na aba Provedores/Dependências se faltar.
- [ ] A2. Aba **Dispositivos**: lista de aparelhos (`/api/devices`), info, apps, logcat e arquivos usando a API HTTP.
- [ ] A3. Espelhamento dentro do Argus: portar `web/mirror.js` (WebCodecs + canvas + mapeamento de mouse e teclado) para um componente React que fala o protocolo WebSocket do `MirrorHub`. O WebView2 suporta WebCodecs.
- [x] A4. Registrar o MCP do Screen-Mirror automaticamente nas conversas de agente, com a política aplicada. Feito para **claude** (`--mcp-config` + `--allowedTools mcp__screen-mirror`) e **codex** (`-c mcp_servers.screen-mirror.*`), com liga/desliga na aba Dispositivos. Nada é injetado se a CLI já tiver o Screen-Mirror configurado. **opencode** e **gemini** ficam de fora: o gemini não tem opção de linha de comando para MCP, e o opencode 2.3.0 não somou servidores por `OPENCODE_CONFIG_CONTENT` nem `OPENCODE_CONFIG` nos testes. Pendente: conferir um turno do codex de verdade (não instalado na máquina dos testes).
- [x] Som do celular no PC: feito no Screen-Mirror (branch `audio-no-pc`). O scrcpy manda PCM cru (48 kHz, estéreo) por um terceiro socket e o painel toca pela Web Audio API. Tem botão de liga/desliga, e o celular fica mudo enquanto o som vai para o PC. Precisa de Android 11 ou mais novo. Testado com um tom de 440 Hz no SM-M556B.
- [x] A5. Instalar APK do projeto ativo (faixa na aba Dispositivos; `adb install -r` com confirmação; só APKs das pastas de build do Gradle e do Flutter). Testado até o adb; ainda não instalei nada de verdade no celular.
- [x] ~~A5 original:~~ Instalar APK do projeto ativo: detectar o APK gerado (Gradle/Flutter) e oferecer "instalar no aparelho", mantendo a confirmação de usuário que já existe.

**Cuidado:** a API HTTP do Screen-Mirror não tem autenticação. Manter em `127.0.0.1` e, se possível, passar um token aleatório gerado pelo Argus (exige um ajuste pequeno no `http.ts`).

### Fase B: porte para Rust (quando o sidecar estiver estável)

| Origem (TS) | Destino (Rust) |
|---|---|
| `core/adb.ts`, `DeviceTracker` | `core/devices/adb.rs` (processo `adb` ou crate `adb_client`) |
| `core/device.ts` (input, screenshot, uiautomator, apps, arquivos) | `core/devices/device.rs` |
| `core/logcat.ts` | `core/devices/logcat.rs` com eventos Tauri |
| `core/scrcpy.ts` (protocolo v5, demux de vídeo, controle) | `core/devices/scrcpy.rs`: a parte mais valiosa e a mais trabalhosa |
| `core/policy.ts` | já absorvido pela política unificada (seção 0) |
| `mcp/server.ts` | ferramentas MCP servidas pelo Argus |
| `config.ts` (localizar adb, SHA-256 do scrcpy-server) | mesma lógica no Rust |

- [ ] B1. adb + device + logcat em Rust; desligar as rotas HTTP equivalentes.
- [ ] B2. scrcpy em Rust; vídeo enviado à interface por canal binário em vez de WebSocket.
- [ ] B3. Remover a dependência de Node; aposentar o sidecar.
- [ ] Pendências que já existiam: pareamento Wi-Fi (`adb pair`/`adb connect`) pela interface, áudio e gravação.

---

## 3. AllSeenEye → app companheiro Android

É um app Android (VPN local, proxy MITM, scan Wi-Fi), e o código só existe para o celular. Não se porta para o desktop. A integração acontece por meio do módulo `devices`:

- [ ] E1. O Argus reconhece o projeto como Android (Gradle) e compila, instala e abre o app pelo módulo de dispositivos.
- [ ] E2. **Ponte de dados:** o AllSeenEye expõe o que capturou (pacotes do `CaptureBus`, trocas HTTP do `ProxyBus`, scan Wi-Fi) num socket local ou num arquivo `.pcap`/JSON. O Argus lê por `adb forward` ou `adb pull` e mostra numa aba **Rede do aparelho**. Junto vem o item do roadmap do próprio app: salvar sessões (Room) e exportar `.pcap`.
- [ ] E3. Tipos compartilhados: `CapturedPacket`, `HttpExchange` e `WifiModels` viram structs Rust e tipos TS, com o mesmo JSON do Kotlin.
- [ ] E4. Depuração de apps em teste: durante uma conversa de agente, o tráfego HTTP do app em teste aparece junto ao logcat, o que ajuda a depurar integrações (APIs de ERP/PDV).
- [ ] E5 (opcional, desktop): capturar o tráfego do próprio PC no Argus, com Npcap e a crate `pcap` e a lógica do `PacketParser` (ou `etherparse`). Só depois de E2 e só para o tráfego da própria máquina.
- [ ] E6. `EducationContent.kt` pode virar JSON para cards de ajuda nas abas Rede e Portas.

**Conformidade e segurança:**
- Captura só do próprio aparelho e da própria máquina, como diz o README do app (Lei 12.737/2012). Nada de spoofing nem captura de terceiros.
- A chave privada da CA do MITM nunca sai do aparelho e nunca vai para o repositório ou para logs. **Pendente:** conferir onde o app guarda essa chave hoje.
- Capturas podem conter dados de clientes (LGPD): mascarar `Authorization`, cookies e tokens antes de exibir ou mandar a um agente. Apagar sessões antigas, como já é feito com os anexos.

---

## Conversa (interface)

- [x] C1. Links clicáveis no chat: URLs na resposta do agente (ex.: link de PR) não abrem. Tornar links do markdown e URLs soltas clicáveis, abrindo no navegador padrão pelo opener do Tauri (nunca dentro do WebView); caminhos de arquivo (`arquivo:linha`) abrindo no editor do Argus.
- [x] C2. Rascunho por sessão: o texto digitado e não enviado (e os anexos) fica salvo por sessão/aba e volta ao trocar de aba, de sessão ou de janela e ao reabrir o app. Some só ao enviar ou apagar.

## 4. Ordem sugerida

1. Base comum: registro de módulos, gerenciador de sidecars e política unificada.
2. **Portas** P1 a P4: valor imediato, porte pequeno e se conecta aos servidores que o Argus já gerencia.
3. **Dispositivos** fase A (sidecar + espelhamento + MCP).
4. Helper elevado (destrava as ações de admin das Portas).
5. **AllSeenEye** E1 a E3.
6. Dispositivos fase B (porte para Rust) e E5, conforme a necessidade.

## 5. Dúvidas em aberto

- Os repositórios antigos continuam vivos (versão standalone) ou são arquivados depois da integração?
- O Screen-Mirror continua utilizável sozinho (CLI/MCP fora do Argus)? Se sim, a fase B precisa manter uma CLI Rust equivalente.
- Distribuição: incluir `adb`/platform-tools e o scrcpy-server no instalador do Argus ou baixar sob demanda, verificando o SHA-256 como o Screen-Mirror já faz?

---

## 6. Redesign Bento (interface)

_2026-11-23. Plano completo em [docs/PLANO_UI_BENTO.md](docs/PLANO_UI_BENTO.md); referência visual e spec em `docs/referencia-bento/`._

- [x] Fase A: tema Bento nos tokens (hexes da spec, `--radius-panel` 16px, tema padrão novo)
- [x] Fase B: shell bento — canvas `--page`, painéis arredondados com gap de 8px, busca em pílula
- [x] Fase C: composer em pílula — popover `+`, sub-barra de metadados (modelo/esforço, modo, anel), badge de fila só quando ocupado, some o `.chat-hint`
- [x] Fase D: Conversas — lista de sessões arredondada, blocos de código `rounded-xl` com Copiar, telemetria por mensagem no hover
- [x] Fase E: as nove áreas em painel arredondado (Início, Git, Servidores, Dispositivos, Métricas, Terminal, Tarefas, Configurações, Agentes)
- [x] Fase F: componentes de sistema (ui-card, menus, popovers, paleta Ctrl+K, holds)
- [x] (05/12/2026) Abas do inspetor cortadas depois de "Prévia": a faixa já rolava, mas sem barra e sem a roda do mouse. `Tabs` (`src/ui/components.tsx`) passou a converter a roda vertical em rolagem lateral e marca `data-mais-esq`/`data-mais-dir` para esmaecer a borda com aba escondida; barra fina no hover. Conferido pela ponte: 400 px em 338 px, roda leva até "Pendências" visível.
- [x] (08/12/2026) Revisão de fontes e textos das Configurações, medida pela ponte página a página (20 páginas, sem foto):
  - Título da página saiu de `calc(--fs-5 + 4px)` (20 px fora da escala) para `--fs-6`; negrito em um peso só (600), porque o `<b>` do navegador dava 700 ao lado de 600 na mesma tela.
  - As 16 dicas das opções de Contexto, Segundo plano, Auditoria e Melhorar pedido começavam por um "— " solto na linha de baixo; o traço saiu.
  - "dia(s)" virou plural de verdade (`plural` em `util.ts`), o "Atual: N tokens" passou pelo `formatIntPt` e a memória do Pet saiu de "8.4 GB" para "8,4 GB" (`gbPt`).
  - Leads longos de Contexto e Auditoria encurtados; o detalhe foi para uma nota abaixo da escolha. A opção "Só no botão de melhorar pedido (ou Ctrl+I)" virou "Só no botão (padrão)".
  - Texto de Windows no Linux: Inicialização diz "sistema" e só mostra a nota do usuário do Windows no Windows (`NO_WINDOWS`); Player e Acesso remoto ficaram neutros, e o aviso do Firewall do Windows tem a versão ufw/firewalld fora dele. As mensagens do autostart no Rust (`schedules.rs`) também.
  - Aparência ganhou o título "Tamanho e fonte" no último grupo, que vinha sem cabeçalho depois da Ilha.
- [ ] Ver na janela, com dados, o filtro da DataTable, o alerta da barra de status e a faixa da Auditoria. Na revisão de 08/12/2026 a instância de teste não tinha pasta raiz nem alerta: só o CSS foi conferido (tokens, escala, `aria-label` e foco).
- [x] Dicas das opções e `.small` das Configurações subiram para 13 px (`--fs-3`), como manda o `tokens.css`; a hierarquia sob o rótulo fica pela cor. Medido pela ponte em 08/12/2026: nenhum texto de 12 px sobrou em Aparência, Contexto, Permissões e Inicialização.
- [ ] "Iniciar com o sistema" no Linux: hoje a opção aparece desligada ("só existe no Windows"). Falta o autostart por `~/.config/autostart/*.desktop`.
- [x] (05/12/2026) Segunda passada Bento:
  - **Comando negado** no chat virou cartão arredondado, com as ações no cabeçalho. O comando fica num bloco que recolhe depois de 3 linhas, com o botão "Ver tudo (N linhas)".
  - **Configurações:** um só desenho de botão (30 px, 13 px, raio 8) para os `<button>` antigos, o `.primary` e o `.ui-btn`; título da página em 20 px; dicas `.small` de 11 para 12 px; campos com 32 px. Em Permissões, a tabela foi para dentro de um cartão, os modos prontos viraram três escolhas com a descrição, o seletor de regra subiu para 28 px e "Últimas decisões" virou um painel arredondado.
  - **Elenco:** cada papel virou um cartão numerado com a menção `@nome`, e "Adicionar papel" passou a ser tracejado.
  - **Prévia:** a configuração do Apontar virou três passos numerados (copiar, ligar, recarregar), com o trecho do vite.config num bloco que tem Copiar.
  - **Git, Servidores e Métricas:** tabelas em cartão, painéis laterais flutuando com raio de 16 px e número de destaque maior.
  - **Conferido pela ponte, sem foto:** medidas do DOM e console limpo.
  - A galeria passou a abrir a sessão antes de ir à área, porque senão o `agentes-elenco` caía no chat. A conversa da galeria ganhou duas negações.
- [ ] Prévia: conferir na tela os três passos da configuração do Apontar. Nesta passada, só passaram tipos e build.
- [ ] Galeria com dado que envelhece:
  - `git-cheio` espera "2 parados" e hoje mostra 3, porque as datas da fixture são absolutas;
  - `metricas-cheio` espera "66%" e mostrou 68%;
  - `dispositivos-vazio` não acha "Nenhum celular conectado por ADB";
  - `servidores-estreito` não muda a largura da janela no Linux (`innerWidth` ficou em 1400).
- [x] (05/12/2026) **Tema Vidro.** Glassmorphism com Spatial UI (visionOS), em jade e ouro, fora do azul, violeta e rosa das referências.
  - Os tokens ficam no fim de `tokens.css` e as regras em `src/styles/vidro.css`.
  - As ilhas do shell ganham vidro: preenchimento translúcido, `blur(28px) saturate(160%)` e raio de 20 px. Num painel grande, o foco acende a borda.
  - Menus e campos continuam opacos.
  - Os fundos `prefers-reduced-transparency` sólidos foram mantidos.
  - Conferido pela ponte, sem foto: o vidro foi medido em Configurações e Conversas, sem nenhum fundo opaco grande sobre ele.
- [ ] Vidro: conferir na tela o contraste do texto e o desempenho do `backdrop-filter` no Linux com NVIDIA (WebKit sem DMA-BUF).
- [ ] Vidro: as telas de áreas menores (Dispositivos, Rotinas, Terminal em tela cheia) não foram medidas.
- [ ] Vidro: a web app do celular tem os próprios temas (Oceano, Nebulosa e Brasa) e não ganhou o Vidro.
- [x] (05/12/2026) **Skill `estilos-ui`.**
  - Fica em `crates/core/assets/skills/estilos-ui/`, com o catálogo dos 67 estilos de uistyleguide.com.
  - O Argus instala ou atualiza a skill no boot em `~/.claude/skills` e `~/.agents/skills`, só onde a pasta da CLI já existe. Não mexe numa versão que não tenha a marca do Argus.
  - O aviso de sistema (`DESIGN_NOTE`) aponta a skill para todos os provedores.
  - O briefing ganhou o passo "Estilo visual".
  - Conferido: a skill foi instalada em `~/.claude/skills/estilos-ui` no boot e a CLI do claude passou a listá-la.
- [x] (05/12/2026) **Mockups na Prévia.**
  - A aba mostra `.argus/mockups/*.html` num `iframe` com `srcdoc` e `sandbox="allow-scripts"`, que é uma origem opaca sem servidor.
  - Alterna entre App e Mockups, e um mockup novo traz a aba para ele.
  - Conferido pela ponte: a troca automática, o arquivo mais novo selecionado e o DOM do mockup inacessível.
- [ ] Skill `estilos-ui`: ainda não foi exercitada por um agente de verdade num briefing ou redesign.
- [ ] O superpowers não está instalado neste Linux; a skill só o usa quando existe.
- [ ] Codex e Gemini: a skill não vai para a pasta deles. Eles recebem só o `DESIGN_NOTE`, que aponta o arquivo em `~/.claude/skills`.
- [x] (05/12/2026) **`cd` negado no modo Auto.**
  - Na trilha, os 3 casos eram o classificador da CLI do claude negando o que vinha depois do `cd` (`pkill -f`, heredoc gravando fora da pasta). O `cd` já está liberado em `INSPECT`.
  - O `AUTO_NOTE` agora orienta o agente: não começar com `cd` para a pasta do projeto e rodar sozinha a ação que encerra processo ou grava fora dela.
- [ ] O cartão de negação diz "Não está entre os comandos liberados ao agente" também quando quem negou foi o classificador do modo Auto. O motivo vem no `tool_result` ("denied by the Claude Code auto mode classifier. Reason: …") e poderia aparecer no cartão. **08/12/2026:** o motivo vem antes, no `system/permission_denied` (`decision_reason_type` `classifier`/`rule`/`other`, conferido nos logs reais). O `StreamParser` guarda o motivo por `tool_use_id` e o `Denied` ganhou `reason` opcional (eventos antigos seguem sem ele). Classificador vira "Negado pelo classificador do modo Auto: [categoria]"; `other` mostra o texto da CLI; `rule` continua com o texto da lista liberada. Cartão do chat, web app do celular e trilha (`motivo` nos detalhes) usam o campo. Teste `denied_carries_reason_from_permission_denied`. Falta ver na janela com uma negação real do Auto.
- [x] (05/12/2026) **Prévia como aba e tela de celular.**
  - A Prévia agora abre como aba pelo Ctrl+K (Abrir como aba › Prévia). Ela segue o projeto ativo e entrega o elemento apontado à conversa desse projeto.
  - O seletor Livre · Celular (390×844) · Tablet (820×1180) vale para o app e para os mockups. A moldura encolhe por escala, e o recorte do Apontar considera o fator.
  - O pedido diz "em tela de celular 390×844".
  - Conferido pela ponte: o `iframe` tem 390×844 e a página vê `innerWidth` 390, com `(max-width: 767px)` verdadeiro. No Control, a interface de celular sai só da largura (classes `md:` do Tailwind, `BottomNav`), então os formulários de celular aparecem nesse modo.
  - Não emula user agent, toque nem `pointer: coarse`, e as APIs do Tauri continuam ausentes na Prévia.
- [ ] Apontar no Control em modo celular: conferir na tela, com o plugin `argus-apontar` ligado no `vite.config` do Control.
  - **08/12/2026:** o usuário não conseguiu apontar: o Control nunca teve o plugin, porque o caminho exigia colar duas linhas no `vite.config`. Agora há um botão só, "Ligar o Apontar": grava em `.argus/` o plugin e a `vite.argus.config.mjs` (carrega o `vite.config` do projeto com `loadConfigFromFile` e acrescenta o plugin) e reinicia o servidor. O `runs_prepare` passa `--config .argus/vite.argus.config.mjs` a todo script de dev que roda o `vite` direto (`previa::config_do_servidor`); `tauri dev` e script com `--config` próprio ficam de fora e seguem com os três passos manuais. Conferido com o `vite.config` do próprio Argus: o cliente entrou na página e as marcas saíram certas (`index.tsx:66:5`). Falta clicar no botão no Control e apontar com o mouse.
  - **08/12/2026, segunda tentativa:** o apontado não chegou à conversa com o Argus em `tauri dev`. Causa reproduzida numa instância de teste: o Control fixa `server.port: 1420` com `strictPort` no `vite.config`, a mesma porta do Argus em dev, e a detecção só lia a porta do script (`vite` → 5173). A Prévia esperava a 5173 para sempre, e o Vite do Control subia em `[::1]:1420` ao lado do Argus em `127.0.0.1:1420`. Agora `runs::vite_config_port` lê o `server.port` do `vite.config`; com a porta ocupada, o servidor sobe na próxima livre (`--port 1421`). Conferido pela ponte com um app que imita o Control: subiu na 1431, "Ligar o Apontar" gravou o plugin e o elemento apontado chegou como anexo na conversa, com a Prévia aberta como aba. O aviso "Sem a imagem do elemento" não é mais apagado logo depois. Falta repetir no Control com o mouse.
  - **08/12/2026, terceira tentativa:** a causa de fundo é o `node_modules` do Control, instalado no Windows: só tem `@esbuild/win32-x64`, `@rollup/rollup-win32-*` e o oxide `win32`, então o Vite não sobe no Linux. A Prévia agora mostra quando o servidor de dev para com erro (antes voltava calada ao "Iniciar"). Conferido numa cópia do Control com `npm ci` no Linux: subiu na 1421, "Ligar o Apontar" gravou o plugin e o elemento (`DatabaseRecoveryScreen`) chegou à conversa. Falta rodar `npm install` no Control de verdade e apontar com o mouse.
  - **08/12/2026, patricia-nail-design:** o teste do usuário foi neste projeto, não no Control. O `dev` dele é `vite build && wrangler pages dev dist --port 8788` (serve o build, sem plugin) e o Vite em modo dev fica no `dev:web`. O "Ligar o Apontar" reiniciava o mesmo `dev` e caía em "Reiniciar o servidor" sem fim; além disso, `dev:web` nem era detectado como servidor. Agora `runs` detecta `dev:*`, `start:*` e `serve:*` como servidor, o `EstadoPlugin` lista `scripts_vite`, e a Prévia oferece "Ligar o Apontar com dev:web" (grava o plugin, para o servidor atual e sobe o script Vite). Conferido pela ponte numa cópia: subiu na 5173 com o Apontar ativo e o elemento (`App`) chegou à conversa. Falta apontar com o mouse no projeto real.
  - **08/12/2026, mockup na "Nova conversa":** o teste do usuário era na aba Mockups, com só uma "Nova conversa" aberta (sem tarefa). A Prévia só entregava a conversas com tarefa e o elemento não tinha destino. O canal (`apontarBus`) agora usa a `chatKey` do Composer, que existe também para rascunho, e `useDestino` na Prévia escolhe a conversa do projeto (a ativa do grupo em foco primeiro). Conferido pela ponte na janela do usuário com uma mensagem `apontado` simulada vinda do iframe do mockup: o anexo chegou na "Nova conversa". Clique real com o mouse conferido pelo usuário em 08/12.
  - **08/12/2026, 502 no app:** o `dev:web` da Patricia repassa `/api` para o wrangler (8788); a Prévia parava o `dev` para subir o `dev:web` e a API caía. Agora o script Vite sobe ao lado (o `runs_prepare` só barra o mesmo comando repetido; outro servidor do projeto no ar vira aviso) e a Prévia mostra o servidor de script Vite, senão o mais novo. Conferido numa cópia: os dois no ar, `/api` pelo Vite respondendo pelo wrangler, elemento `App` na conversa e servidores vivos depois do apontar. Falta o usuário apontar no app real.
  - **08/12/2026, subir os dois juntos:** `EstadoPlugin.portas_proxy` lê as portas locais do `server.proxy` do vite.config; ao subir um script Vite, a Prévia sobe antes o comando detectado com cada porta que não está no ar (o `dev` do wrangler, 8788). Vale no Iniciar, no Reiniciar e no Ligar o Apontar. Conferido numa cópia: com o `dev:web` lembrado, o Iniciar subiu wrangler e Vite, e `/api/admin/config` pelo Vite respondeu 401 da própria API (antes, 502).
- [ ] Apontar nos mockups da Prévia (08/12/2026): o Argus põe o cliente do plugin no `srcdoc` do mockup (`previa::mockup_apontavel`, o arquivo no disco não muda), e o botão Apontar aparece também na aba Mockups. O elemento chega à conversa com o arquivo `.argus/mockups/<nome>.html`. Conferido pela ponte: o aperto de mão com a origem opaca funciona e o botão aparece. Falta apontar com o mouse de verdade, porque a ponte não alcança dentro do iframe com sandbox.
- [x] (05/12/2026) **Dica de skill de design na caixa, sem token.**
  - Quando o rascunho fala de redesign, visual, tema ou mockup, a caixa mostra `/estilos-ui` (e `/impeccable`, se estiver instalada) com um clique para usar.
  - É uma regex em `src/views/chat/dicaDesign.ts`. Conferida com 15 frases e na janela pela ponte.
- [ ] A `impeccable` não está instalada neste Linux (só há pastas `.impeccable` nos projetos), então a dica mostra só `/estilos-ui` aqui.
- [x] (05/12/2026) **Skill `estilos-ui` em uso real.**
  - Teste com a CLI do claude 2.1.335 (haiku), com as notas de sistema do Argus.
  - Turno 1: carregou a skill, leu o projeto e perguntou o estilo num bloco `argus-ask`, com 3 estilos e a opção de mockup.
  - Turno 2: gravou `.argus/mockups/tela-inicial-v2.html` com as variações A/B/C, sem recurso externo e com `prefers-reduced-motion`, e a Prévia trocou sozinha para ele.
  - Custo total de US$ 0,044.
  - Ajustes que saíram do teste:
    - a Prévia também lê os mockups da cópia isolada (worktree) da conversa;
    - a skill (v2) tem saída para o WebFetch negado, que fora do modo Auto pede aprovação;
    - a skill diz como convive com a `impeccable`.
- [ ] Fase G: validação — `npm run typecheck`, `npm run build`, `node scripts/telas-print.mjs`, `npm run teste:telas`
- [x] Ctrl+K: abrir qualquer tela como aba no workbench (pedido separado, aguardando definição) **05/12/2026:** feito, grupo "Abrir como aba" em `src/shell/CommandPalette.tsx`.
- [x] Confirmar as premissas do plano: tema Bento como 5º tema padrão · microfone só visual — as duas confirmadas em 2026-11-23

---

## 7. Próximo release

_Levantado em 2026-11-27 a partir dos prints em `C:\Users\kinga\AppData\Roaming\argus\anexos\novo\arkusmkr-1\` e do `relatorio-bloqueios-modo-auto-2026-11-27.md`._

### 7.1 Título automático das sessões

Hoje o nome é só `sessionTitle()` em `src/views/session/events.ts:19`: pega a primeira linha do primeiro pedido, corta em 80 caracteres e nunca mais muda. Não existe coluna de título em `tasks` (`crates/core/src/db.rs:15`).

- [x] Coluna `title` em `tasks` (migração em `crates/core/src/db.rs`), `Task.title`, `Orchestrator::set_title` (corta em `TITLE_MAX` = 80 por caracteres) e comando `task_set_title`. `sessionTitle()` virou o fallback: quem mostra nome agora chama `taskTitle(task)` (`src/views/session/events.ts`), em todas as 17 chamadas.
- [x] Renomear à mão: clique direito na lista de conversas → **Renomear…** (edição na própria linha, Enter grava, Esc cancela) e **Voltar ao nome automático**. Texto vazio apaga o título.
- [x] Gerar o título com o próprio agente depois do primeiro turno, a partir do pedido **e** da primeira resposta. Módulo novo `crates/core/src/agents/titler.rs`: chamada curta por fora da conversa (não grava ponto de retorno, mural, consumo nem eventos), tempo limite de 45 s, trechos cortados em 1200 caracteres, e `clean()` tirando aspas, `Título:`, markdown e ponto final. `AgentProvider::cheap_model()` novo — `None` por padrão (sem modelo barato garantido, não titula), `"haiku"` no claude. Roda só em turno que completou e só em sessão sem título próprio; qualquer falha deixa a sessão com o nome de antes. Permissão `Restricted` na chamada: titular não precisa rodar ferramenta.
- [ ] Reavaliar o título quando o assunto da conversa mudar. Hoje titula uma vez, no fim do primeiro turno. Título posto à mão nunca é sobrescrito (coberto por teste), então o gatilho de reavaliação pode entrar depois sem risco. **08/12/2026:** coluna `title_auto` em `tasks` separa o título do titler do posto à mão (títulos de antes da coluna ficam como manuais). No 4º, 8º, 16º… turno completo, `reavaliar_titulo` manda ao modelo barato o nome atual e a troca mais recente; ele responde `MANTER` ou um nome novo (`titler::prompt_reavaliar`). Título renomeado à mão durante a chamada não é trocado, e o primeiro título também passou a respeitar isso. "Gerar nome curto" marca o resultado como automático. Testes `titulo_automatico_acompanha_o_assunto` e `reavaliacao_respeita_titulo_manual`; falta ver numa conversa real.

### 7.2 Remover a fila de sessões (limite de concorrência)

Não é a fila de mensagens do composer: é o semáforo do orquestrador. `src-tauri/src/state.rs:95` cria o `Orchestrator` com `max_concurrent = 2`, e `acquire()` (`crates/core/src/agents/orchestrator.rs:1143`) segura a terceira sessão em `TaskState::Queued` até uma das duas terminar.

- [x] Tirar o semáforo: `sem`, `acquire()`, o parâmetro `max_concurrent` de `new`/`with_db` e as duas chamadas em `submit`/`reply`. A tarefa vai direto para `Running`.
- [x] Manter a variante `TaskState::Queued` como estado só de transição (documentada no enum); o rótulo na interface virou "Começando" e a linha "na fila: esperando outra conversa terminar" saiu.
- [x] Ajustar o teste `cancel_kills`: agora afirma que a segunda tarefa roda junto, em vez de ficar na fila.

### 7.3 Modo auto do Claude (relatório de 27/11)

Base: 9 dos 12 bloqueios estavam certos; o problema é o agente tentar antes do "sim". Código em `crates/core/src/permissions.rs:449-488` (`apply()` → `--permission-mode auto` + `--disallowedTools`) e `crates/core/src/harmful.rs`.

- [x] Bloquear remoção com alvo que não dá para conferir — variável de ambiente ou curinga — em `crates/core/src/harmful.rs`, com teste. Cobre os casos 1 e 7 pelo lado do Argus, não só pelo classificador da CLI.
- [x] `AUTO_NOTE` novo em `crates/core/src/agents/orchestrator.rs`, somado ao aviso de sistema de todo turno (texto fixo, não quebra o cache): temporário na pasta de rascunho e nunca em raiz de disco; apagar só por caminho absoluto literal; esperar com execução em segundo plano, nunca `sleep`; juntar numa pergunta só tudo que depende de autorização e citar o "sim" no turno que executa; dizer na mensagem quando a ação (sessão nova, fork) foi pedida pelo usuário no turno — é o que derruba o falso positivo do caso 9.
- [ ] Caso 11 (backup em raiz de disco) ficou só na instrução: uma regra sintática em `harmful.rs` que distinga `D:\tmp-bak` de `D:\Dev\projeto` precisa de análise de caminho, não de prefixo, e um prefixo largo bloquearia trabalho legítimo.
- [ ] Manter bloqueado, sem exceção: NFS-e real, texto ao cliente sem "sim", `--forcar`, `servers.info` do avaliador, script remoto executado direto.

### 7.4 Janela de uso do Claude sem o plugin

Fechado em 2026-12-01, em duas partes.

**A estimativa saiu.** `crates/core/src/usage_window.rs`,
`src-tauri/src/commands/usage_window.rs`, os três comandos Tauri,
`UsageWindowInfo` e os ajustes manuais foram removidos, junto com
`docs/LIMITES_JANELA_USO_OPENCODE.md`. Contar tokens por fora nunca bateu com a
cota real.

**A cota real entrou.** O `rate_limit_event` do modo `-p` não dava conta: a CLI
só manda `utilization` depois de passar de 90% (`surpassedThreshold: 0.9`), e
nos turnos normais o evento vem sem percentual. O endereço que a interface
interativa usa no `/usage` é `GET /api/oauth/usage` (achado nas rotas do binário
2.1.220), autenticado pelo token OAuth que a CLI guarda. Agora:

- [x] `crates/core/src/account_usage.rs`: lê o token só em memória, busca as janelas e converte as duas unidades que divergem (`utilization` vem de 0 a 100, `resets_at` vem em texto ISO). Cache de 20 s. Endpoint privado e não documentado: toda falha devolve lista vazia e cai na fonte antiga, nunca em erro de tela.
- [x] O comando `rate_limits` junta as duas fontes, a da conta substituindo a janela de mesmo nome.
- [x] `manter_utilization()` no orquestrador: evento sem percentual não apaga mais o último valor bom **do mesmo ciclo**. Ciclo novo começa do zero.
- [x] `UsageRing.tsx` mostra só cota real, sem selo de estimativa e sem ajuste de limite.

O token nunca é gravado, registrado em log nem incluído em mensagem de erro
(`without_url()` nos erros do cliente). Renovar token é trabalho da CLI: token
vencido é descartado e a bolinha cai na fonte antiga.

### 7.5 Vindos dos prints (confirmar escopo antes de fazer)

- [ ] **print-4 — "enquanto tá rodando não consigo responder":** com o turno em andamento, Enter põe a mensagem na fila do composer em vez de chegar ao agente (`src/views/chat/Composer.tsx:584`). Nada a ver com a 7.2. Decidir se Enter manda direto para o turno vivo (steering) e o que fica no Ctrl+Enter. **2026-12-03:** Enter agora entrega ao turno vivo (`Orchestrator::steer`, comando `task_steer`) e só cai na fila se o provedor não aceitar ou o turno tiver acabado; Ctrl+Enter segue parando o turno e enviando. Conferido na CLI do claude 2.1.335: a mensagem escrita no stdin do host fica `queued`, entra depois do resultado da ferramenta em curso e o `result` lista os dois uuids em `user_message_uuids`, então o turno fecha sem mudança na correlação. Só o claude declara `host_steer`; OpenCode, Codex, Gemini e ACP continuam na fila. Teste `steer_entrega_mensagem_ao_turno_em_andamento` com host falso. Falta ver na janela com uma conversa real.
- [x] **Lateral de sessões (2026-12-04):** a sessão trabalhando mostra a esteira de "trabalhando" em miniatura no lugar do ponto (`.pj-belt`, mesmas keyframes `cv-belt`, movimento reduzido respeitado) e o título um tom acima; a barra do topo ganhou o botão que recolhe e expande a lateral (o mesmo `toggleLeft` do Ctrl+B). Conferido pela ponte com o cenário `conversas-ramos`: 2 sessões em andamento animadas, `animation-name: cv-belt`, e o botão recolheu e expandiu a lateral.
- [x] **Chat geral com consultas negadas (2026-12-04).** O chat geral roda sempre em Planejar, e o Planejar só liberava git de leitura e a inspeção básica: `lsblk`, `flatpak list` e `grep /proc/mounts` foram negados 5 vezes numa conversa real (tarefa 10). Agora `plan_args` inclui `system_read_tools` (as consultas de `AUTO_READ` sem o `find`, mais as do Linux fora do Windows; nada de instalação nem web). O modo Restrito não mudou. Com teste. Compostos com `awk`, `for` e `command -v` continuam negados, de propósito.
- [x] **Limite gratuito do OpenCode (2026-12-04).** O 429 `provider.free-limit` chegava em inglês e sem horário. Agora vira "Limite gratuito do OpenCode atingido" com o horário que o `retryAfterMs` sugere. Nos logs de 03 e 04/12 a sugestão variou de 6 a 12 h e sempre apontou para ~00:42 UTC (21:42 em Brasília): não é janela de 5 h. E não é promessa: o bloqueio de 09:08 de 04/12 já tinha liberado às 10:00 (conferido rodando o big-pickle).
- [x] **Testes gravam log na pasta real do usuário.** `~/.config/argus/logs/` tem centenas de `fake-1-*`, `um-1-*`, `hostfake-1-*`, `replay-1-*` dos testes do `cargo test`. Os testes deviam apontar a pasta de logs para um temporário.
- [x] **Título repetido na lista de sessões.** As tarefas 7 e 5 gravaram o título duas vezes emendado no banco ("Limpeza de TODOs falsos…Limpeza de TODOs falsos…"). A tela esconde com `semRepeticao`, mas a origem é o titulador.
- [ ] **A conversa parava de acompanhar a saída do agente (2026-12-04).** O evento de rolagem gerado pela própria rolagem automática chega um quadro depois, quando a saída nova já aumentou a altura; a distância até o fim passava de 40 px e o `stick` desligava como se o usuário tivesse rolado para cima. Agora `Transcript.tsx` e `MessageView.tsx` guardam a última posição e só desligam o acompanhamento quando a posição sobe de fato. Typecheck e build passaram. Falta ver na janela com um turno longo.
- [ ] Web app do celular: o envio com o agente trabalhando ainda não usa o steering (a rota `reply` de `remote.rs` só chama `Orchestrator::reply`). Decidir se ganha o mesmo comportamento do Enter do desktop. **2026-12-04:** decidido pelo mesmo comportamento do desktop. A rota `reply` de `remote.rs` tenta `Orchestrator::steer` quando o turno está rodando e responde 409 com o motivo quando o provedor não aceita (sem fila calada). No `app.js`, com o turno rodando a caixa continua editável: com texto o botão é Enviar (entrega ao turno, aviso "Entregue ao turno em andamento"), vazia continua Parar. `npm run teste:celular` e `node --check` passaram; falta ver no aparelho.
- [x] **print-1 — aviso de sessão duplicada na pasta:** resolvido removendo o diálogo. Duas sessões diretas na mesma pasta não seguram mais o envio — o painel "Arquivos em uso" já conta quem está mexendo onde, e o aviso só atrapalhava quem queria mesmo as duas. Some com ele a questão do Enter.
- [ ] **print-3 — saída de tarefas em passos:** mostrar o checklist do agente (passos com estado: feito / rodando / pendente) como bloco fixo na conversa, no formato do print. **2026-12-04:** bloco "Passos" fixo acima da caixa de composição (`src/views/session/Steps.tsx`), com feito / rodando / pendente, contagem e barra, recolhível por conversa; some depois do turno quando tudo foi feito. `agentTodos` (`checklist.ts`) passou a ler os três formatos: `TodoWrite` do claude, `todowrite` do opencode (sem os `cancelled`) e `TaskCreate`/`TaskUpdate` do claude 2.1.335, que mexem num item por vez e numeram pela saída do `TaskCreate`. Conferido com eventos fabricados; falta ver na janela com um turno real.
- [x] **print-2 — guia da sessão dividida:** o cabeçalho da segunda sessão no split fica truncado ("a validação e como"); revisar o layout da aba em tela dividida.
- [ ] **print-5 — fork:** ao pedir um fork, mostrar a sessão nova no Mapa de agentes ligada à de origem. **2026-12-04:** o Mapa de agentes ganhou a faixa "Ramos (fork)": as origens pelo `fork_of` (até 4, à prova de ciclo), esta sessão destacada e os ramos que nasceram dela; clicar abre o mapa do outro ramo. Some quando a sessão não tem ramo. Falta ver na janela.
- [x] **print-6 e 7 — "interrompido" no fim do turno da CLI:** a causa era uma informação que nunca saía do parser. Ao soltar um subagente em segundo plano a CLI manda o `tool_result` antes do fim; o Argus só guardava isso em `StreamParser.open` e não emitia evento, então a tela via "sem fim" e o fim do turno rotulava de "interrompido" — igualzinho a um subagente morto no meio. Agora sai um `SubagentDetached`, `SubagentInfo.background` chega à tela e o estado é **em segundo plano**, com o tempo ainda correndo.
- [x] **Barra de ações do trecho marcado:** "Responder" e "Comprimir" se posicionavam cada um por conta própria (x e y diferentes), saíam desalinhados e sobrepostos, e a dica de CLI ausente era um bloco de 320px que tapava o trecho. Viraram uma `SelectionBar` só, presa na janela por medida, com a dica no título do botão.
- [x] **Citação em bolha, não em texto cru:** o "Responder" despejava `> …` no rascunho. Agora é `quotes` no store do chat, aparece como bolha ao lado dos anexos e só vira markdown no envio (inclusive saindo pela fila).
- [x] **Resposta da pergunta só para o agente:** resolvido pelo evento próprio. `task_answer_ask` grava `AskAnswered { text, picked, extra }` no lugar do `User` daquele turno: o agente recebe o mesmo texto, mas a escolha volta para o cartão em vez de virar balão de fala. A transcrição casa cartão e resposta por "a primeira resposta depois dele, sem outro cartão no meio" (o bloco argus-ask não tem id). `AskAnswered` abre turno como o `User` — sem isso a resposta do agente ficaria colada no turno anterior, e as varreduras que param no início do turno (comando negado, checklist, mapa, servidores) passariam direto.
- [x] **Pergunta que morria quando você começava a digitar:** a regra era "o cartão aceita clique se estiver no último turno". Bastava escrever qualquer coisa na caixa para o cartão fechar calado — opções apagadas, "já respondida" no canto, nada marcado. Agora quem fecha o cartão é a resposta, não a passagem do tempo: a última pergunta ainda aberta segue clicável e nunca entra no recolhido de "N passos".
- [x] **Crase tripla no meio da frase virava bloco de código:** o parser fazia `src.split(/```/)` — partia em qualquer ocorrência, inclusive dentro de um trecho em `código`. Citar o nome de um bloco numa frase fazia todo o resto da resposta virar bloco com destaque de sintaxe. Agora a cerca só abre no começo da linha (até 3 espaços, como no CommonMark) e só fecha numa linha de crases sem rótulo; cerca sem fechamento continua indo até o fim, que é o que faz a resposta em andamento aparecer certa.
- [x] **Resumir a resposta final (o "caveman"):** virou opção por conversa em Opções → Resposta do agente. É instrução no aviso de sistema (`BRIEF_NOTE`), não reescrita do texto pronto: não custa chamada, não atrasa, vale em qualquer provedor e não mexe em número, caminho nem comando. A nota entra no fim do aviso porque ele é texto fixo entre turnos — mudança no meio regravaria o cache da CLI; pelo mesmo motivo só vale do turno seguinte.
- [x] **CPU/GPU estourando o cabeçalho em tela estreita:** `.srv-usage` era o único item de `.cv-head` sem `flex: none` nem `nowrap` — encolhia, quebrava em quatro linhas e escorria por cima da aba. Agora não quebra e some abaixo de 900px de painel, antes do custo do dia.
- [x] **Saída do subagente não volta para o agente principal:** o principal fica esperando. Investigado em 30/11/2026 e **não é do Argus**: quem entrega o resultado ao principal é a CLI do claude, por dentro. O Argus só lê o stream, e a leitura está certa — `StreamParser` fecha o subagente tanto pelo `tool_result` síncrono quanto pelo `task_notification` do assíncrono (`crates/core/src/agents/claude.rs:763` e `:893`), com fixture real. Se reaparecer, guardar o `.jsonl` do turno: só dá para distinguir "a CLI não mandou" de "o Argus perdeu" com a linha crua na mão. **05/12/2026:** o Argus passou a ler o `SubagentHandback` (`handback_report` em `crates/core/src/agents/claude.rs`, com teste); as notas abaixo são o histórico da investigação.
  - **01/12/2026, com o `.jsonl` na mão (`TK-77888-sessao-46baf350`): existe um terceiro canal que o Argus não lê.** O `tool_result` do `Agent` não traz o relatório — traz um ponteiro: *"This agent's report was delivered to you as a message from `<id>` (its SubagentHandback call). Read it there; it is not repeated here."* (linha 228 do transcript principal, `toolu_01Ek2mzPmzdBi1t56z7c2AA2`). `SubagentHandback` aparece **20 vezes** nesse transcript e **zero vezes em todo o código Rust** — nem em `claude.rs`, nem em `provider.rs`. Ou seja: a leitura do `tool_result` está certa, como se apurou em 30/11, mas ela lê o ponteiro, não o conteúdo. Falta modelar o `SubagentHandback` para o relatório chegar ao histórico.
  - Ressalva que desmonta a pista mais óbvia: dos 9 subagentes do zip, só `executor-erp-a8043bd4448260614` está sem `finished` no `.meta.json` — e **não foi perda de saída**. O `.jsonl` dele termina em `[Request interrupted by user for tool use]` às 12:06:02, com o `tool_result` anterior dizendo que o usuário rejeitou a ferramenta. Foi interrupção do usuário, não sumiço. Não usar esse subagente como evidência do canal perdido.

### 7.6 Achados nos logs e no banco de produção (30/11 e 01/12/2026)

- [x] **Log do turno escrito em dobro.** Num turno de 6,6 MB, metade era repetição: toda linha do stdout do host era gravada por quem lê o pipe (`spawn_host`) e de novo por quem consome o canal, as duas no mesmo arquivo. Medido: 5.977 linhas `out`, 2.853 pares consecutivos byte a byte iguais. Num turno com print colado, o mesmo bloco base64 de 115 KB duas vezes. Ficou a gravação de quem lê o pipe — é por onde toda linha passa, inclusive as que chegam sem ninguém consumindo.
- [x] **Saída das ferramentas do opencode se perdia.** 10.480 chamadas para 3.111 saídas gravadas no banco; separando por provedor, claude 1.993/1.896 (95%) e opencode 8.558/1.286 (15%). O `state.output` só era lido quando a ferramenta era `task` (subagente); para `shell`, `read`, `edit`, `grep` e o resto era descartado, e a conversa ficava com chamadas sem resultado nenhum.
- [x] **Chamada repetida no opencode (suspeita, não confirmada).** Mesmo com a saída de volta, 8.558 chamadas ainda parece muito. A hipótese é que o opencode reemita a mesma ferramenta a cada mudança de estado (pendente → rodando → concluída) e o Argus conte cada uma como chamada nova — o parser não tem estado e não deduplica por id. Confirmar num log real antes de mexer; a correção pede um conjunto de ids já anunciados, como o `StreamParser` do claude faz. **05/12/2026: não confirmada, sem mudança no código.** Nos 8 maiores logs do opencode no Linux (`run --format json`), cada `tool_use` tem `partID` próprio (125/125, 88/88…). No banco local: 986 `ToolUse` do opencode, 979 com conteúdo distinto e 984 `ToolResult`, ou seja, uma chamada por resultado. Os 8.558 do Windows vieram de conversas longas, não de reemissão. O caminho ACP (`acp::update_events`) só gera `ToolUse` no `tool_call`, não no `tool_call_update`.
- [ ] **Hook `Stop` falhando a cada turno.** Todo turno grava `Notice: "Stop hook error occurred"`, e o `SessionStart:resume` falha com código 127 (`impeccable: no engine binary for windows-x64 found`, procurando em `bin/windows-x64/impeccable.exe`). Não afeta a release; polui toda sessão retomada.

### 7.8 Trilha e tela de auditoria (01/12/2026)

_Base: seção 7 do `ESPECIFICACAO_EVOLUCAO.md`. Decidido com o usuário: tabela no
SQLite do Argus, encadeamento de hash desde já, trilha e tela na mesma entrega._

- [x] `crates/core/src/audit.rs`: tabela `audit` no banco do orquestrador, em conexão própria (o `Db` vive dentro do orquestrador e não chega aos comandos de servidores, remoto e configuração). Os 14 campos do 7.3 mais `seq`, `prev_hash` e `hash`. Só `INSERT` e `SELECT` na API; não existe update nem delete de evento. Filtro, paginação por cursor, facetas, verificação da cadeia e exportação JSONL/CSV. 18 testes.
- [x] **Redação do `details`.** `Event::detail` é a única porta de entrada e passa por `redact()`: chave com cara de credencial (token, senha, authorization, cookie, chave…) vira `[removido]` em qualquer profundidade, texto acima de 512 caracteres é cortado e o JSON inteiro tem teto de 4 KB, dizendo o que removeu. Coberto por teste, inclusive o aninhado.
- [x] **Integridade por encadeamento.** `hash = sha256(prev_hash · seq · campos)`, elo zero num genesis fixo, tudo dentro da mesma transação do insert. `verify()` refaz a cadeia e acusa linha alterada, elo errado ou `seq` faltando. **Não é imutabilidade criptográfica** e o texto da tela diz isso: quem tiver o arquivo e refizer a cadeia passa. É o que o 7.5 manda não prometer.
- [x] **Emissores.** Ciclo de vida da tarefa (`set_state`, cobrindo começo, fim, falha, cancelamento, aplicar e descartar worktree); ferramenta negada e comando executado (no `record()` do orquestrador, que é o funil dos quatro provedores); encerrar processo, reiniciar servidor e alterar os comandos liberados (`procs.rs`); ligar, desligar, parear, revogar e falha de autenticação do remoto (`remote.rs`).
- [x] Comandos `audit_list`, `audit_facets`, `audit_verify` e `audit_export` (só leitura; `prune` não está exposto).
- [x] Área **Auditoria** (`src/areas/audit/`): timeline com separador de dia, busca com atraso de 300 ms, filtros por período, origem, ator, ação, decisão, resultado e projeto, painel lateral de detalhe com metadados e cadeia, link para abrir a conversa, exportação com aviso de dados sensíveis e faixa de integridade. Ícone novo na barra; quatro cenários na galeria.
- [x] **Ler e editar arquivo não entram como "execução de ferramenta".** São milhares por conversa e afogariam a trilha; quem as guarda é a transcrição e o mural. Decidir se vale um nível de verbosidade por configuração. **2026-12-04:** decidido: só a leitura, e só quando importa. Evento `arquivo.lido` (sem conteúdo) quando a ferramenta de ler abre arquivo com cara de credencial (`.env`, chave, `.ssh`, `credentials`…) ou caminho absoluto fora do projeto, do worktree e da pasta raiz; no chat geral, só a credencial. Edição continua fora (a transcrição e o diff guardam). `leitura_que_importa` em `orchestrator.rs`, com teste. **05/12/2026:** decidido e feito: só a leitura que importa (`leitura_que_importa` no orquestrador, evento `arquivo.lido`).
- [x] **`harmful.rs` não emite evento.** `is_harmful` hoje só existe nos testes e como referência para a lista da CLI — não há ponto de execução em que o Argus barre o comando, então não há o que registrar. Quando houver (o caso 11 da 7.3), emitir `comando.bloqueado`. **05/12/2026:** quem barra é a CLI, com a lista que o Argus passa a ela; o ponto de registro é a negação. `acao_da_negacao` no orquestrador: comando negado que casa com `is_harmful` vira `comando.bloqueado` com a `regra` nos detalhes (senão continua `ferramenta.negada`). Rótulo na Auditoria; teste `negacao_nociva_vira_comando_bloqueado`.
- [ ] **Emissores que faltam do 7.2:** criação/retomada/troca de sessão e provedor, criação e aplicação de worktree/diff (hoje só o estado final), pendência mobile (depende da Fase 2) e instalação de APK. **08/12/2026:** entraram `tarefa.criou` (`submit_with`), `tarefa.retomou` (`reply_as`), `tarefa.trocou_provedor` (`set_provider`), `worktree.criou` (primeiro turno no Isolado) e `apk.instalou` (`install_apk`, sucesso e falha). Aplicar/descartar já saem pelo `audit_state`. Continuam faltando diff/revert de trecho e a pendência mobile. Falta ver os eventos na Auditoria.
- [ ] **Retenção.** `Trail::prune` existe e corta por data, mas ninguém o chama e ele quebra a cadeia de propósito. Falta a rotina de limpeza, a configuração do prazo e o "exportar antes de descartar" do 7.5. **2026-12-04:** `Trail::prune` virou `Trail::retain`: corta o prefixo da cadeia até o último evento anterior ao prazo, **grava antes** em `auditoria/auditoria-<de>-<até>-<instante>.jsonl` ao lado do banco (com `sync_all`; sem arquivo não apaga) e guarda uma âncora (`audit_anchor`: primeiro `seq` que ficou e o hash do último que saiu). `verify` recomeça da âncora, então a cadeia continua verificável, e o `record` segue a numeração mesmo com a trilha vazia. Rotina `audit::reter` na abertura do app, evento `auditoria.retencao` na própria trilha (sucesso ou falha), prazo em `audit.retencao_dias` (padrão 0 = guardar tudo, teto 3650), página **Configurações › Auditoria** com o total já removido e o último arquivo. Dois testes (corte parcial e total). Falta ver na janela.
- [ ] **Alerta de falhas repetidas** de autenticação e de integridade (8.6). Hoje a falha vira evento; nada avisa. **08/12/2026:** `audit::Vigia` no core conta as falhas numa janela de 10 min: 5 falhas de autenticação do remoto ou 3 falhas ao gravar na trilha abrem um alerta; cadeia quebrada abre na primeira. A cadeia é conferida na abertura do app (thread à parte) e em toda verificação pedida na tela (`audit::verificar`). Alerta novo vira o evento `auditoria.alerta`; repetição só atualiza o mesmo alerta. Comandos `audit_alerts`/`audit_alerts_dismiss`; a barra de status mostra "N alertas de auditoria" (consulta a cada 20 s) e leva à Auditoria, que mostra a faixa com "Dispensar". Três testes em `audit.rs`. Os alertas vivem só na memória: fechar o app os dispensa, e a trilha guarda o `auditoria.alerta`. Falta ver na janela, provocando falhas de token no remoto.

### 7.7 Rotinas, animação de trabalho e marca (01/12/2026)

- [x] **"Tarefas agendadas" virou "Rotinas".** "Tarefa" no Argus já é a sessão com worktree, e a área disputava o nome com ela em todo menu, paleta e notificação. Trocado no rail, no layout, na paleta ("Nova rotina"), no cabeçalho, no vazio, na confirmação de apagar, na barra de estado, em Configurações → Inicialização e nas notificações do `schedules.rs`. Ids internos (`tasks`, `argus:nova-tarefa-agendada`, `Schedule`) ficaram como estavam.
- [x] **Grade de Rotinas.** Três controles repetidos por linha (caixa "Ligada", "Executar agora" e lixeira) disputavam a atenção, e ligado/desligado era só um cinza no texto. Agora: barrinha de estado à esquerda do nome, projeto/agente com ícone, horários com `tabular-nums`, interruptor desenhado (`.tka-switch`) como único controle sempre visível, e executar/apagar só na linha sob o mouse ou com foco.
- [x] **Formulário de horário.** O `<input type="time">` abria a lista de duas colunas do Windows, com cores de fora, e num painel de 360 px ela escapava por cima do formulário inteiro. Trocado por `TimeField.tsx`: duas listas do próprio app (hora e minuto de 5 em 5, com o minuto fora do passo entrando como opção extra) e quatro atalhos. A recorrência inteira foi para um `<fieldset>` com a frase final escrita embaixo — é a única forma de conferir um cron ou uma lista de dias sem salvar e voltar.
- [x] **Animação de "trabalhando".** Os três pontinhos pulando (`cv-wave`) saíram. No lugar, a esteira (`.cv-belt`): um traço se desenha da esquerda para a direita, fica pronto por um instante e sai pela esquerda enquanto o próximo já entra pela direita — duas cópias do mesmo caminho, a segunda com meio ciclo (1,2 s de 2,4 s) de atraso. É o gesto que conclui, como um passo do agente conclui. A regra de um laço focal por tela continua: com um passo rodando à vista quem gira é o `tl-halo` e o traço fica inteiro e parado. Com `prefers-reduced-motion` fica uma cópia só, parada, com a opacidade respirando.
- [x] **Abertura do app, em tela cheia.** A janela aparecia com tudo já pintado, do preto para a interface inteira num quadro. Agora abre em dois tempos: o obturador do ícone em tela cheia (`Splash.tsx`, `.sp` em `styles/shell.css`) — três arcos chegando girando de fora até o lugar, pupila acendendo, e tudo abrindo para fora — e, aos 820 ms, a interface se montando por baixo do véu que some (marca, barra de ícones em cascata, conteúdo subindo 8 px, barra de estado). Total 1,4 s. Os marcos (820/1140/1720 ms) estão em Shell.tsx e no CSS, e as duas classes caem por tempo para que trocar de área não reanime nada. Com `prefers-reduced-motion` o obturador fica parado e só o véu some.
- [x] **Ícone do app: obturador.** O antigo empilhava anel + seis olhos + íris, e em 32 px os olhos viravam sujeira. Agora são três arcos iguais girados 120° em volta de uma pupila sólida, um deles claro (é o que a animação de trabalho varre). Refeitos `docs/icone/argus.svg`, `argus-pequeno.svg`, `argus-dev.svg`, `public/favicon.svg`, `crates/core/assets/remote/icon.svg` e o `ArgusMark` da barra superior (em `currentColor`, sem o quadrado de fundo). `src-tauri/icons/` e `icons/dev/` gerados por `npx tauri icon`; os tamanhos de 30 a 44 px vêm da variante grossa (`argus-pequeno.svg`), porque a espessura do ícone grande some nesse tamanho.
- [x] **Escolher a animação de "trabalhando": F3 · Esteira.** Três rodadas de proposta em `docs/mockups/argus-rotinas-e-marca.html`: §2 (íris, cem olhos, pulso), §2b sem o registro mitológico (Cursor, Trilho, Traço, Metrônomo, Equalizador, Hachura, Bloco) e §2c em volta do traço, que é a direção escolhida — F1 contínuo, F2 costura, F3 esteira, F4 com cabeça, mais K nó e M sem glifo. O que separa as quatro do traço é o que acontece quando a linha fica pronta: F1 nada, F2 etapas, F4 um foco avançando, F3 etapas que terminam. Escolhida a **F3**, implementada em `.cv-belt` (`src/views/session/session.css`) e no `WorkingLine` (`src/views/session/Transcript.tsx`); o glifo passou de 18 para 26 px de largura, que é o espaço de que a entrada e a saída precisam para não serem cortadas.

### 7.9 Três ciclos de vida separados (01/12/2026)

_Base: seção 4 do `ESPECIFICACAO_EVOLUCAO.md`, em especial o 4.7 e os testes do
4.9. Feito em memória por decisão de escopo: o banco fica para depois._

- [x] `crates/core/src/agents/segundo_plano.rs`: `TurnState`, `BackgroundTaskState` e `SessionHostState` com os estados exatos do 4.7, mais `BackgroundTask` com os campos do 4.2 (`parent_task_id`, `root_task_id`, `origin`, `kind`, a linha do tempo e `metadata`) e o `Painel`, que guarda isso por conversa e aplica os eventos do agente. 18 testes, cobrindo 11 dos 13 casos do 4.9.
- [x] **Estado terminal não regride** (regra 8). `ir_para` recusa sair de um estado terminal e recusa repetir o atual, então evento duplicado, atrasado ou fora de ordem não mexe no relógio nem ressuscita tarefa. Vale também para o turno e para o host.
- [x] **Não se infere conclusão** (regras 6 e 9). `ToolResult` não encerra subagente — desde a 2.1.332 ele costuma ser só o ponteiro para o relatório que vem depois. A contagem da CLI (`background_tasks_changed`) cair a zero também não encerra nada: é conferência, não evento terminal. O que o Argus perde de vista vira `Unknown` com causa registrada, nunca `Succeeded`.
- [x] **O fim do turno não é o fim do trabalho** (regras 1, 2 e 4). `finish` fecha só o turno, antes do descarte do host; subagente solto continua `Running` e o host fica `Idle`, reaproveitável. Cancelar o turno não cancela os subagentes: a cascata é decisão de quem chama. O fim de um subagente-pai também não encerra os filhos.
- [x] **Ligado ao orquestrador:** `record()` aplica cada evento, `set_state` marca começo de turno, `finish` marca o fim, `cancel` marca o pedido, `discard_host` marca o encerramento deliberado e `delete` esquece a conversa. `Orchestrator::painel(id)` devolve o estado. Um teste de integração (`painel_separa_o_fim_do_turno_do_fim_do_subagente`) confere o caminho inteiro, não só a máquina isolada.
- [x] **Reconciliação do reinício** (regra 10). As conversas que o banco dizia ativas entram como interrompidas, com host `Stopped` — nunca como vivas. `Painel::reconciliar` recebe a lista do que foi encontrado de pé e marca `Unknown` o resto.
- [x] **Persistência.** Tabela `background_tasks` do 4.2 (chave conversa + id, que é o que identifica de forma estável: o id do `tool_use` só é único dentro da conversa), gravada a cada mudança pelo próprio painel e apagada junto com a conversa. Só as tarefas vão ao banco: o estado do host é do processo, que não sobrevive ao fechamento, e o fim do turno já está no `state` da tarefa — guardar os três daria ao banco uma certeza que ele não tem.
- [x] **Reconciliação com banco** (regra 10 e 4.5). Ao abrir, o que estava ativo volta `Unknown` com a causa, e a correção é gravada: reabrir de novo não recarimba a dúvida. O que tinha terminado volta exatamente como terminou, com árvore, números e horários. Conferido de ponta a ponta em `reiniciar_reconcilia_o_trabalho_em_segundo_plano`, que fecha e reabre o orquestrador sobre o mesmo arquivo.
- [x] **Histórico curto** (4.6). `prune_background_tasks` corta por `finished_at`, não por idade: o que ainda está ativo fica, por mais velho que seja. Roda na abertura, com janela de 7 dias (`JANELA_HISTORICO_BG`).
- [x] **Prazo do histórico configurável.** Configuração `bg.historico_dias` (padrão 7, teto 365, `0` guarda tudo), lida na abertura, com os comandos `bg_history_days_get`/`set` e a página **Configurações › Segundo plano**.
- [x] **`waiting_permission` ligado à pergunta ACP**, que é o único ponto do Argus em que algo de fato espera resposta: a CLI não anda até ser respondida. Com duas perguntas abertas, responder uma não destrava o turno. O cartão do claude não entra aqui — ele aparece **depois** do fim do turno, e ali não há nada esperando.
- [ ] **Permissão de subagente: o mecanismo existe, falta a infraestrutura.** A CLI tem `--permission-prompt-tool <tool>` (só com `--print`, que é o que o Argus usa) e manda um `control_request` de subtipo `can_use_tool` que **já carrega `agent_id` e `agent_type`** — exatamente o vínculo que o 4.6 pede. O bloqueio é outro: esse parâmetro aponta para uma ferramenta MCP, e o servidor MCP do Argus só é servido por HTTP pelo servidor remoto (`remote.rs`). Para fechar o item faltam duas peças que não existem: um servidor MCP **stdio** que o Argus anexe por turno (`--mcp-config`, que ele nunca passa) e um caminho de IPC desse processo de volta à janela aberta. Sem isso, a ferramenta de permissão não teria onde mostrar a pergunta — e um pedido sem resposta trava o turno.
- [x] **As outras origens.** `BackgroundTask` deixou de ser presa a uma conversa (`conversa: Option<u64>`, mais `project`, que é quem agrupa o que não tem conversa) e o painel passou a ter dois escopos: `Escopo::Conversa` e `Escopo::Avulso`. Entraram: **build e servidor do projeto** (`commands/runs.rs`, no `start_run`/`finish`, com o estado vindo do código de saída), **servidor reiniciado** (`server_restart`, fechado por PID no `server_kill`), **rotina** (`schedules.rs`, no disparo) e **sincronização do vault** (`vault_sync.rs`). No banco, `task_id` usa o sentinela `-1` para "sem conversa" em vez de `NULL`: dois `NULL` não conflitam entre si no SQLite, e a chave `(task_id, id)` deixaria de ser única — cada gravação de um servidor viraria linha nova em vez de atualizar a dele.
- [x] **Um fechador só.** Rotina e sincronização abrem uma conversa e vivem por ela; quem as encerra é o `finish` do orquestrador, por `metadata.conversa`. A primeira versão tinha o agendador fechando a dele em paralelo — dois donos gravando vereditos sobre o mesmo trabalho, que é pior que não fechar.
- [x] **Sem heurística de nome** (4.3). Só entra no painel o que o Argus disparou. Servidor que o rastreador apenas detectou continua fora: `Origem::Externo` existe para quando houver de fato um detector que se assuma como tal.
- [x] **`waiting_child_process` ligado.** Não precisou da CLI: no fim de uma execução o Argus confere os processos dela que continuam vivos (`vivos_de`) e, se sobrou algum, a linha espera em vez de fechar — o `npm run dev` que devolve o prompt e deixa o servidor no ar é o caso comum. A varredura fecha quando o último descendente some, como `Unknown`: não há código de saída para consultar.
- [x] **`Tipo::Turno` é a raiz da árvore.** O turno entra como trabalho em segundo plano e o subagente sem pai pendura nele — é o que faz a conversa aparecer como uma tarefa agrupada (4.5) em vez de subagentes soltos. Fecha com o turno; os filhos, não.
- [x] **`Autowork`**: build e testes que o AUTO-WORK dispara entre dois turnos. **`Remoto`**: pedido criado pela API remota (`POST /api/tasks`). **`Externo`**: servidor que o rastreador só detectou rodando na pasta, identificado como externo (4.3) em vez de omitido — foi um excesso de zelo da entrega anterior deixá-lo de fora. Ele fecha depois de 3 varreduras sem aparecer, nunca na primeira: a varredura e o nascimento do processo se cruzam, e fechar na primeira ausência seria o "falso concluído" da 4.8.
- [x] **Uma linha por servidor.** A varredura é quem registra, com o instante real de início; o reinício só marca o PID como "do Argus", porque registrar ali, com outro instante, criaria uma segunda linha para o mesmo processo.
- [x] **`Unknown` carimba a hora do fim.** Ele não é terminal (evento atrasado ainda corrige), mas também não é trabalho em curso — e sem o carimbo a limpeza, que corta por `finished_at`, nunca alcançaria o que o Argus perdeu de vista. Achado ao escrever o teste do `waiting_child_process`.
- [ ] **`Origem::Celular` continua sem emissor.** A pendência vinda do celular é recebida sem executar (7.10) e ainda não há o ponto em que o desktop a promove a conversa; é ali que ela entra.
- [x] **Tela, dentro da área Agentes.** Três vistas: "Linha do tempo" (a de sempre), "Segundo plano" e "Disponíveis". A de segundo plano mostra a árvore da conversa (indentada por `parent_task_id`, com o turno na raiz) e, à parte, o trabalho do próprio Argus agrupado por projeto. `Unknown` aparece como **"Sem resposta"**, em tom de aviso e nunca em tom de falha: se caísse em "falhou", a regra 9 se perderia justo onde importa. "Esperando permissão" e "esperando processo filho" contam como andamento. Comandos `task_panel` e `background_tasks`.
- [ ] **Ações da tela** (4.4): abrir a saída de um item e pedir cancelamento ainda não existem — a vista é só leitura. Filtros por origem/estado/período também não. **2026-12-04:** na área nova entraram filtros por estado (em andamento / encerrados / todos) e por origem, "Abrir" a conversa do grupo e parar com confirmação nativa: o turno pelo `task_cancel` e o processo com PID pelo `server_kill`. Continuam faltando o filtro por período e cancelar um subagente sozinho (a CLI não expõe isso). **2026-12-04 (2):** filtro por período (última hora, 24 h, 7 dias) pela última atividade; o que ainda roda aparece sempre.
- [ ] **A tela não é um lugar na barra.** Ela mora na área Agentes, que exige uma conversa em foco; o trabalho do Argus (servidor, rotina) não depende de conversa nenhuma e hoje só é visto de dentro de uma. **2026-12-04:** área própria "Segundo plano" na barra (`src/areas/background/`), que lista tudo pelo comando novo `background_all` (`Painel::todas`, com teste): conversas agrupadas pela árvore e trabalho do Argus por projeto, quem tem algo andando primeiro. A vista dentro da área Agentes continua. Falta ver na janela.
- [x] **`claude agents --json`** lido em `agentes_instalados`, com `elenco::agentes_da_cli` aceitando os dois formatos que a CLI já usou (lista e mapa) e separando o que veio de arquivo do que é embutido. A existência do subcomando é descoberta pelo resultado, não pelo `--help`: ali a palavra "agents" também aparece no texto de `--agents` e daria falso positivo. Comando `claude_agents_list`, mostrado na vista "Disponíveis" da área Agentes. **Não é o lugar definitivo**: ela nasceu para o editor de elenco, que ainda não existe (só há a API `task_set_elenco`/`task_elenco`, sem tela).
- [x] **Dois testes que não rodavam.** `handback_entrega_o_relatorio_e_nao_o_ponteiro` tinha `#[test]` duplicado e `subagent_events_are_persisted_and_read_back` tinha ficado sem atributo nenhum — compilava, não executava. Resíduo da entrega anterior, achado pelos avisos `duplicate_macro_attributes` e `dead_code`.

### 7.11 Registro da auditoria em arquivo (01/12/2026)

- [x] `crates/core/src/audit_rec.rs` e o botão **"Iniciar registro"** na Auditoria: copia para um `.txt` o que entrar na trilha, por 5, 15, 30 ou 60 minutos. Arquivo em `%APPDATA%/argus/auditoria/auditoria-<data>.txt`, uma linha legível por evento, com "Abrir pasta" ao terminar. 7 testes.
- [x] **Começa do presente.** Só entra o que chegar depois de ligar: um arquivo que diz "gravado às 15h" com eventos das 9h dentro engana quem for ler. Para o passado existe a exportação.
- [x] **Prazo obrigatório, e para sozinha.** De 1 a 240 minutos. Gravação esquecida ligada vira arquivo crescendo sem ninguém olhando, e o conteúdo da trilha não é pouco. Uma por vez: duas dividiriam os eventos entre dois arquivos, e nenhum teria a janela inteira.
- [x] **O laço mora na tela.** Sem janela aberta não há nada escrevendo; o que já saiu fica no disco, porque o arquivo é escrito em modo `append`. Nada de campo novo: o `details` já passou pela redação da trilha ao ser gravado.
- [ ] **Só a trilha, não os logs do app.** O pedido falava em "logs"; o que entra é o que a auditoria registra (ciclo de vida de tarefa, ferramenta negada, comando executado, servidores, remoto). O `tracing` do processo e a saída das CLIs não passam por aqui.

### 7.12 Lista de modelos com link quebrado (03/12/2026)

- [x] **Instalação do claude recuperada.** `~/.local/bin/claude` apontava para `~/.local/share/claude/versions/2.1.334`, pasta que não existia mais. O instalador oficial recriou a pasta de versões e o link para a 2.1.335; `claude --version` responde e `~/.claude` ficou intacto (não foi preciso logar de novo).
- [x] **Erro da lista de modelos corrigido.** `probe_models` dizia "A CLI claude não está instalada (não foi achada no PATH)" mesmo com `~/.local/bin` no PATH do Argus. `claude_indisponivel` agora reconhece o link pendurado, mostra o caminho e o destino inexistente e orienta reinstalar; fora desse caso a mensagem antiga continua. Teste `link_quebrado_tem_mensagem_propria` cobre os dois caminhos.
- [ ] **Rótulos da lista na CLI 2.1.335.** O teste ao vivo (`probe_models_live`) trouxe 14 modelos, mas vários rótulos saíram como texto em inglês da descrição ("For complex work and everyday tasks", "Most capable for your hardest and longest-running tasks") em vez de nomes como "Opus 5". Verificar o formato atual de `description`/`displayName` do `initialize` antes de mudar o parser — não era parte deste pedido.

### 7.13 Chat geral, fora de projeto (03/12/2026)

- [x] **Opção "Chat geral (sem projeto)"** no seletor de projeto da conversa nova e grupo "Chat geral" no topo da lista de sessões. A conversa roda em `<pasta de dados>/chat` (`crates/core/src/chat_geral.rs`, comando `chat_geral_dir`), sempre "Direto na pasta".
- [x] **Disco todo legível, nada gravável.** O orquestrador força Planejar em todo turno do chat geral (`effective_access`), qualquer que seja o acesso gravado; a raiz do sistema (`/` ou `%SystemDrive%\`) entra em `--add-dir` no claude e `--include-directories` no gemini. O codex já lê tudo em `--sandbox read-only`. Aviso de sistema próprio (`chat_geral::NOTE`) no lugar do aviso de plano. 3 testes.
- [ ] **Conferir na janela.** Gates passaram, mas a opção não foi vista na interface nem rodou um turno real (pergunta lendo `/etc/os-release` ou `C:\Windows\...`).
- [ ] **OpenCode no chat geral.** As regras de sessão agora gravam `external_directory * allow` em Planejar no chat geral (ver 7.14). Falta confirmar num turno real que a regra da sessão vence a do agente `plan` da CLI.
- [x] **Chat geral no celular.** `POST /api/tasks` só aceita projetos conhecidos; o chat geral não aparece na web app.
- [ ] **Disco além do sistema no Windows.** Só a unidade do sistema é liberada; arquivos em `D:\` ficam de fora.
- [x] **Web no chat geral (05/12/2026).** No claude, o Planejar do chat geral soma `WebSearch` e `WebFetch` (`chat_geral::EXTRA_TOOLS`); projeto em Planejar continua sem web. O `chat_geral::NOTE` avisa que a web está liberada. Teste em `access_modes_args`.
- [x] **Permissões no PC para o chat geral (05/12/2026).** No claude, o chat geral troca o Planejar comum por `chat_geral::claude_args`: além da leitura e da web, grava só pela regra `Edit(~/**)` (pasta pessoal), com `chat_geral::HOME_DENY` negando `.ssh`, `.gnupg`, configuração dos agentes (`.claude`, `.codex`, `.gemini`, `opencode`), inicialização do shell e da sessão e a pasta de dados do Argus; libera `xdg-open`, `gio open`, `gtk-launch`, `flatpak run`, `notify-send`, `kill`/`pkill`/`killall` e `systemctl --user` (no Windows: `Invoke-Item`, `explorer`, `Stop-Process` e `Start/Stop/Restart-Service`; `Start-Process` fica de fora). Nada de sudo. Textos da janela e o `chat_geral::NOTE` atualizados. Testes em `chat_geral` e `access_modes_args`.
- [ ] Conferir num turno real do chat geral: criar um arquivo em `~/Downloads`, ver a escrita negada fora da home e em `~/.ssh`, abrir um arquivo com `xdg-open` e reiniciar um serviço `--user`. Confirmar também que a CLI aceita `~/` e `//c/...` nas regras no Windows.
- [ ] Codex, Gemini e OpenCode seguem só leitura no chat geral (recebem `chat_geral::NOTE_LEITURA`; o claude recebe `NOTE`, por `note_for`). Decidir se cada um ganha regra própria para gravar na home; o `workspace-write` do codex liberaria shell genérico nela.
- [ ] Conferir num turno real do chat geral uma pergunta que exija busca na web. Codex (`read-only`), Gemini (`plan`) e OpenCode (agente `plan`) não foram mexidos: a web neles depende da regra de cada CLI e não foi testada.

### 7.14 Modo Auto: `cd` fora da pasta negado no OpenCode (03/12/2026)

- [x] **Causa.** Os `cd` bloqueados vinham do OpenCode, não do claude: as regras de sessão do Auto terminavam em `external_directory * deny`, e o OpenCode pede essa permissão para todo `cd`, leitura ou escrita fora do projeto. No banco havia 7 negações "Permission denied: external_directory" (`cd /tmp/opencode/argus && tesseract ...`, leitura de `~/.config/argus/anexos/...`, wine em `~/.local/share`).
- [x] **Auto libera fora da pasta.** `opencode_session_rules` não grava mais a negação no Auto; os nocivos continuam negados no shell. Mesma lógica do Auto do claude: confia no agente e barra só a lista de nocivos.
- [x] **Restrito lê os anexos.** Continua negando fora da pasta, mas libera depois a pasta de dados do Argus e a temporária (`<pasta>/*`). Antes o agente não conseguia abrir o anexo que a própria IDE mandou.
- [x] **Auto do claude: web, instalação e Linux.** `WebSearch` e `WebFetch` liberados (também no caso Haiku). `AUTO_INSTALL`: npm/pnpm/yarn/bun/deno, pip/uv/pipx, cargo/rustup, go, dotnet, composer, gem/bundle, `flatpak install --user`, brew, winget, scoop. `AUTO_READ_LINUX` (só fora do Windows): `systemctl status/show/is-*`, `journalctl` (já havia), `loginctl`, `hostnamectl`, `dmesg`, `sensors`, `nvidia-smi`, `pactl`/`wpctl`, `nmcli` de consulta, `ping -c`, `dig`, `curl -I` e afins. As entradas `PowerShell(...)` passam a ir só no Windows. Teste mede a linha do Windows: cerca de 24,3 mil caracteres (limite 32.767).
- [x] **Instalação do sistema continua fora.** `pacman -S`, `apt install`, `yay`/`paru` pedem `sudo`, que está na lista de nocivos e não teria quem digitasse a senha num turno sem terminal. Decidir se vale um caminho próprio (ex.: o agente devolve o comando para o usuário rodar).
- [ ] **Conferir num turno real do OpenCode** no Auto (`cd /tmp && ls`) e no Restrito (leitura de um anexo colado).
- [ ] **Claude e `cd` composto.** Não houve negação de `cd` do claude no banco; se aparecer ("cd to ... was blocked"), o caminho é liberar a pasta por `--add-dir`, não afrouxar o `--allowedTools`.
- [x] **Nome do pacote Arch colide com o AUR.** O nosso `argus-bin` tem o mesmo nome do `argus-bin` do AUR (release-argus, monitor de releases, versão 0.38.0). Em 03/12/2026 o atualizador do CachyOS trocou o 0.1.9 pelo do AUR num `-Syu`, porque a versão de lá era maior, e ainda criou o usuário de sistema `argus` e o `argus.service`. Renomear o pacote (ex.: `argus-ide-bin`) e documentar o `IgnorePkg` para quem já tem o nome antigo.
- [x] **AppImage vaza `LD_LIBRARY_PATH` para os terminais e agentes.** Os processos filhos herdam `LD_LIBRARY_PATH=/tmp/.mount_Argus_*/usr/lib/...` e carregam as bibliotecas embutidas: `pacman` morre com `undefined symbol: nghttp2_option_set_no_rfc9113_leading_and_trailing_ws_validation` (libnghttp2 antiga) e o `git` avisa sobre a `libpcre2-8`. Limpar `LD_LIBRARY_PATH`, `APPDIR` e `APPIMAGE` (ou restaurar os valores originais) antes de abrir PTY e CLIs.
  - Feito em 03/12/2026: `scripts/empacotar-arch.sh` gera `argus-ide-bin`, com `provides=('argus-ide')` e `conflicts=('argus-ide' 'argus-bin<0.2')`. O conflito com versão pega só as nossas 0.1.x, e o `argus-bin` do AUR fica de fora. Quem instalou o do AUR por engano: `sudo pacman -Rns argus-bin`.
  - Feito em 03/12/2026: `login_path::clean_child_env` tira dos filhos as pastas do AppImage. Cada variável que aponta para `$APPDIR` perde essas entradas e sai do ambiente se ficar vazia, e `APPDIR`, `APPIMAGE`, `ARGV0` e `OWD` são removidas. O processo do Argus mantém tudo, porque o WebKit precisa. Aplicado em PTY, agentes (claude, orchestrator, provider, titler, extra_chat), servidores (`procs`), git (checkpoints, isolation, vault_sync), curl (imagem), node/adb (devices), caveman, tailscale, connections e `xdg-open`.
- [ ] **Conferir no AppImage** que `pacman -Q` e `git status` rodam sem erro no terminal integrado e num turno de agente.
- [x] **A conversa não acompanhava o fim da resposta.** O efeito de rolagem só rodava quando mudava `entries.length`. Texto crescendo no mesmo item, markdown e código desenhados depois e o turno recolhido ao terminar deixavam a tela parada no começo da resposta. Agora um `ResizeObserver` no `.cv-log` (`Transcript.tsx`) e um `MutationObserver` na `.chat-list` (`MessageView.tsx`) mantêm o fim à vista enquanto `stick` estiver ligado. Quem rolou para cima continua onde parou.
- [x] **Conferir a rolagem na janela.** Conferido em 03/12/2026 pela ponte, no app de desenvolvimento: durante e depois de um turno com subagente, a distância até o fim da conversa ficou em 0.
- [x] **print-2 resolvido em código no commit `ba5df38` (01/12/2026)**: teto do título por container query e botões fixos à direita. A pendência tinha ficado aberta por falta de conferência visual.
- [ ] **Conferir o split na janela** com duas conversas de título longo em grupos estreitos.
- [x] **Comando com sudo vira cartão (03/12/2026).** `SUDO_NOTE` no aviso de sistema pede ao agente um bloco ```argus-sudo em vez de tentar rodar. `SudoCard.tsx` mostra o comando com "Abrir no terminal" (aba do painel inferior: `bash -c "<cmds>; exec $SHELL"`, ou `powershell -NoExit` no Windows), "Copiar" e "Já rodei", que avisa o agente com o turno parado. O `sudo` continua na lista de nocivos.
- [x] **Conferido num turno real (03/12/2026).** No chat geral, o pedido de instalar o htop voltou como bloco `argus-sudo` e virou cartão. O agente escreveu só `pacman -S htop`; `comSudo` (`SudoCard.tsx`) põe o `sudo` na frente quando falta, e o `SUDO_NOTE` passou a pedir o comando completo. "Abrir no terminal" abriu a aba com `bash -c 'sudo pacman -S htop; echo; exec "${SHELL:-bash}"'`.
- [x] **Chat geral no celular (03/12/2026).** `/api/projects` devolve o chat geral primeiro (`"chat_geral": true`). `POST /api/tasks` aceita a pasta dele (criada se faltar), e o acesso somente leitura continua forçado pelo orquestrador. A lista de auto-work do celular esconde o chat geral.
- [x] **Subagente em segundo plano deixava a conversa ocupada e sumia da tela (03/12/2026).** `host_turn_started` (`claude.rs`) tratava qualquer linha `assistant` como começo de turno, inclusive a de um subagente depois do `result`. A sessão voltava a "trabalhando" e o que o usuário digitava ia para a fila. Agora linha com `parent_tool_use_id` não abre turno. Na interface, "background" passou a contar como rodando: grupo `running` em `subagentGroup` (antes caía em "done" e sumia no "Limpar concluídas"), atividade no cartão, relógio sem depender de `busy` e contagem na árvore. Também entrou uma faixa `BackgroundStrip` na conversa principal, com os subagentes vivos clicáveis.
- [x] **Conferido num turno real (03/12/2026).** Com um Agent em `run_in_background`, a faixa "1 subagente em segundo plano" apareceu em 6 s com o tempo correndo. O turno principal fechou sem prender a conversa, e o resumo do subagente chegou no turno seguinte.
- [x] **Título automático repetido e longo (03/12/2026).** O titler juntava o texto em pedaços (`TextDelta`) e o texto inteiro (`Text`) da CLI, e o título era gravado em dobro ("…no LinuxInstalação do G Hub…"). Agora vale o texto inteiro, e os pedaços só entram se ele faltar (`texto_da_resposta`, com teste). O pedido mudou para um nome de aba: de 2 a 5 palavras, até 36 caracteres (`AUTO_MAX`), sem artigo no começo. O título posto à mão continua indo até 80. Os títulos antigos gravados em dobro são consertados na tela por `semRepeticao` (`events.ts`).
- [x] **Títulos em dobro consertados no banco (04/12/2026).** As tarefas 4, 5 e 7 foram tituladas pela 0.1.10, antes da correção, e o banco guardava o título repetido. O `Db::init` agora tira a cópia colada ao abrir (`db::sem_repeticao`, mesma regra do `semRepeticao` da tela, idempotente, com teste).
- [x] **Erro 206 no Windows ao iniciar conversa do claude (04/12/2026).** A linha de comando passava de 32.767 caracteres (tarefa 95, modo Auto): só as listas de permissão do Auto no Windows somam cerca de 24,6 mil. Acima de 16 mil caracteres, `permissions::compactar` move `--allowedTools`/`--disallowedTools` para `<dados>/permissoes/permissoes-<hash>.json` (`{"permissions":{"allow","deny"}}`), passado em `--settings`. Só no Windows. O `--settings` entra na chave do host, para trocar de processo quando a política muda. Teste `listas_longas_vao_para_arquivo_de_configuracao`.
- [ ] Conferir no Windows uma conversa do claude em modo Auto depois do erro 206: o turno começa, o comando liberado passa sem pedir e o negado continua negado (a regra de `--settings` não foi testada contra a CLI real).
- [x] **Subagente em segundo plano preso em "rodando" (04/12/2026).** Na conversa "Validação 20261207" (Windows), três subagentes soltos terminaram e o agente principal recebeu o resultado, mas a tela seguiu com "em segundo plano" e "O turno parou antes de o subagente terminar". O Argus só fechava subagente solto pelo `task_notification`. Hipótese, ainda sem o log do Windows: quando o principal lê o resultado sozinho (TaskOutput), a CLI não notifica. Agora o `task_updated` com status final marca o fim, e a próxima `background_tasks_changed` ou o `result` da mesma sessão fecha com o último texto do subagente, se o aviso não veio. Teste `background_subagent_ends_without_notification`.
- [ ] Conferir no Windows, com o log da conversa (`%APPDATA%\argus\logs\claude-<tarefa>-*.log`), se os subagentes presos tiveram `task_updated` sem `task_notification`. Os que já estão presos no histórico continuam assim: a correção vale para os próximos.
- [x] **Dispositivos só com a tela do celular (04/12/2026).** O quadro abre o painel do Screen-Mirror com `?tela=1` (commit `955ef7c` no Screen-Mirror): só o espelho e a coluna de ferramentas ao lado; topo, abas, barra de navegação e números somem. Voltar e Início seguem no botão direito e no do meio do mouse. O aparelho escolhido na lista vai em `&serial=`. "abrir fora" continua com o painel completo.
- [ ] Conferir a tela Dispositivos no modo só tela com o celular conectado (não foi visto: Node 22 e navegador sem janela indisponíveis aqui).
- [x] Rodar `scripts/diagnostico.ps1` no Windows e trazer o relatório antes de publicar a 0.1.12 (05/12/2026). A maior linha de comando teve 32.493 caracteres, sendo 29.242 das listas de permissão. Isso confirma a correção do erro 206. O relatório não serviu para os subagentes: o aviso de fim que chega entre turnos não ia para o log.
- [x] **Log entre turnos e tokens no diagnóstico (05/12/2026).** As linhas que a CLI manda com a conversa parada vão para o log do último turno com o rótulo `out_idle`. O turno de segundo plano grava `cwd=` no `meta`. O `diagnostico.ps1` junta os avisos de subagente por tarefa em todos os arquivos e ganhou a seção "4. Tokens": entrada, escrita de cache (1 h e 5 min), leitura, saída, peso aproximado no custo, turnos com cache frio e números por projeto e por dia.
- [ ] Depois da 0.1.12 instalada no Windows, rodar o `diagnostico.ps1` de novo. Conferir se sobra subagente sem aviso e ler a seção de tokens. A nova seção ainda não rodou em PowerShell de verdade.
- [x] **Testes do core gravavam logs na pasta real (04/12/2026).** Os turnos falsos (`fake-…`, `hostfake-…`, `um-…`) deixaram mais de mil arquivos em `~/.config/argus/logs/`. Nos testes do core, `paths::data_dir` aponta para `<temp>/argus-testes`.
- [x] **Inspetor esticava para a direita (03/12/2026).** Conteúdo largo (caminho, bloco de código, tabela) empurrava o painel direito. `.rp` agora tem `min-width: 0` e `overflow: hidden`, e `.rp-scroll` e `.rp-tabs` rolam com a barra invisível (`scrollbar-width: none`). Conferido pela ponte: o painel ficou em 340 px com 2.890 px de conteúdo, rolando por dentro.
- [ ] **Renomear com IA as sessões que já existem.** Os títulos antigos continuam longos. Uma ação "Gerar nome curto" no menu da sessão reaproveitaria o titler. **08/12/2026:** `Orchestrator::retitle` (mesmo titler, sobrescreve o título), comando `task_retitle` e item "Gerar nome curto" no menu da sessão, desligado com o turno ativo. Falta ver na janela.
- [ ] Teste `acp_session_new_error_ends_the_turn_once` falhou uma vez com a suíte inteira do core no Linux e passou sozinho 3 de 3 e na suíte seguinte. Provável disputa ao gravar e executar o script falso sob carga.

### 7.15 Reabrir a última pasta raiz (05/12/2026)

- [x] **O Argus reabre a última pasta raiz escolhida.** A raiz aberta pela interface (`workspace_open_root`) fica gravada na tabela `settings`, chave `workspace.last_root` (`workspace::save_last_root`). No início, `ARGUS_ROOT` continua com prioridade; sem ela, `startup_root` reabre a pasta gravada se ela ainda existir. Raiz aberta por `ARGUS_ROOT` não é gravada, e pasta que sumiu abre sem raiz, sem erro e sem apagar o valor. Testes em `workspace`.
- [ ] Conferir no app de verdade: escolher pasta, fechar, abrir de novo. No Windows, conferir caminho com acento e unidade de rede. O `argus-dev` usa outro banco, então lembra uma pasta própria.

### 7.16 Ilha flutuante, fundo do Vidro e revisão de design (08/12/2026)

_Escopo em `BRIEFING.md`. Código em `src/ilha/`, `src-tauri/src/commands/ilha.rs`, `src/store/vidro.ts` e `.claude/skills/revisao-design/`._

- [x] Janela `ilha` (mesmo bundle; `src/main.tsx` escolhe pela etiqueta da janela), sem moldura, transparente, sempre no topo, fora da barra de tarefas, sem roubar foco. Precisa ser `resizable(true)`: no GTK, janela fixa ignora `set_size` e a pílula ficava com ~200 px de altura.
- [x] Compacta (pílula horizontal 520×58 ou vertical 64×264) e expandida com altura do conteúdo (teto 468/560). Mídia com capa e controles (sistema, ou o player local via `media_ilha_current`), uso de hoje e janela de 5h, cinco conversas mais recentes, aviso de fim de turno com som só sem foco, perguntas e permissões ACP (sem "Sempre").
- [x] Encaixe nas quatro bordas (`src/ilha/geometria.ts`), conferido na janela em XWayland: topo (700,44) e direita (1528,395) no monitor 1920×1080. A posição é reaplicada 120 ms depois porque o KWin recebia a posição antes do tamanho novo e empurrava a janela.
- [x] Fundo do Vidro configurável (Aparência › Cor do fundo), mesmo matiz no tema e na ilha, luminosidade travada em faixa escura para manter o contraste; "Restaurar o jade". Aparência da ilha (Vidro/OLED), som e Reposicionar em Aparência.
- [x] Skill `revisao-design` em `.claude/skills/`, baseada na `apple-design`.
- [x] **Wayland nativo:** o KWin ignora a posição pedida pela app e o "sempre no topo". Decidido em 08/12/2026: numa sessão Wayland o Argus sobe pelo XWayland (`backend_da_ilha` em `main.rs`, só sem `GDK_BACKEND` definido; `ARGUS_WAYLAND=1` mantém o nativo). A variável sai do ambiente no `setup`, para agentes e terminais não herdarem. Conferido: sem variável nenhuma, a ilha nasce em (700,44), 520×58, desenhada.
- [ ] Com o XWayland, conferir a janela principal no uso normal (colar com acentos, IME, arrastar arquivo para o chat) e o pacote instalado (AppImage/pacote Arch).
- [x] **Escondida como o Coucou** (pedido de 08/12/2026, revê o "fora do escopo" do briefing): por padrão a ilha é só uma faixa de 180×6 px encostada na borda; o mouse em cima mostra a compacta; clique ou mouse parado 0,7 s abre a completa; sair esconde depois de 0,35 s. Avisos e pedidos continuam abrindo sozinhos. Interruptor "Esconder a ilha" em Aparência. O arrasto só começa depois de 4 px com o botão segurado, para o clique não virar arrasto. O `min_inner_size` caiu de 58 para 4 px (com 58 a faixa ficava 180×58). Conferido na janela: faixa em (870,32), 180×6.
- [x] Conferir com o mouse de verdade: faixa → compacta → completa (clique e mouse parado), esconder ao sair, arrastar e encaixar nas quatro bordas (o Wayland não deixa o `xdotool` mover o ponteiro). **08/12/2026:** testado pelo usuário no KDE (XWayland).
- [ ] Conferir com mídia real (Spotify, navegador) a capa e os controles pelo MPRIS; e com o player local tocando uma pasta.
- [ ] Conferir um aviso de fim de turno, o som fora de foco, uma pergunta e uma permissão do OpenCode respondidas pela ilha.
- [ ] Conferir na janela o seletor de cor do Vidro (tema e ilha repintando juntos) e rodar a `revisao-design` sobre a ilha e o Vidro.
- [ ] Validar no Windows (SMTC, posição, sempre no topo, foco).
