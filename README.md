# Argus

Uma IDE de desktop para trabalhar com agentes de linha de comando — Claude Code,
OpenCode, Codex e Gemini — no Windows. Cada conversa roda num processo da CLI
escolhida, dentro de um projeto, e o Argus cuida do que a CLI sozinha não cuida:
onde o trabalho acontece, quanto custou, o que foi alterado na pasta, e o que um
agente precisa saber sobre o que o outro está fazendo.

Tauri 2 por fora, `argus-core` em Rust por dentro, interface em React 18 e
TypeScript.

## O que ele faz

**Conversas em cópia isolada.** Por padrão cada conversa trabalha num worktree
do git, só com o que está commitado; você revisa o diff e aplica. O modo direto,
quando escolhido, mexe na pasta de verdade.

**Mural de arquivos.** Toda ferramenta de arquivo que passa vira uma anotação de
quem está mexendo em quê, agora. Duas conversas na mesma pasta não se bloqueiam:
cada uma recebe no começo do turno seguinte o aviso do que a outra está tocando,
e o painel "Arquivos em uso" mostra o estado. Um agente pode também **declarar o
terreno antes de começar** e mandar recado para outro — anotação é lembrete,
declaração é reserva.

**Custo e uso à vista.** Tokens, custo equivalente em API por turno e por dia, e
a janela de uso do plano lida da própria conta.

**Ponto de retorno.** Antes de cada pedido o Argus fotografa a pasta: dá para
desfazer o que um pedido mudou em disco sem mexer na conversa.

**Servidores, terminal e arquivos** no mesmo lugar — o que o agente abriu
aparece com o processo e um botão para derrubar.

**Acesso pelo celular.** O computador serve uma web app da conversa. O servidor
escuta em `127.0.0.1`; quem publica para fora, quando você pede, é o Tailscale.

**Rotinas** (tarefas agendadas), com notificação do sistema.

**MCP.** O Argus também é servidor: `POST /mcp` entrega memória, projetos e
mural por JSON-RPC, com o mesmo token das outras rotas. Nenhuma ferramenta
exposta cria turno, tarefa ou subagente — dá para ler e avisar, não para
multiplicar.

## Como rodar

Requisitos: Rust (stable, MSVC), Node.js 20 ou mais novo e o WebView2 (já vem no
Windows 11).

```powershell
npm install                                   # uma vez, ou quando o package.json mudar
npm run app:dev                               # abre a IDE com recarga automática da interface
npm run tauri build -- --debug --no-bundle    # gera target\debug\argus-desktop.exe, sem instalador
```

Os dados ficam em `%APPDATA%\argus\`: `argus.db`, `pricing.json`,
`allowed_tools.json` e a pasta `anexos\`, limpa depois de um dia.

Variáveis úteis:

| Variável | O que faz |
|---|---|
| `ARGUS_ROOT` | abre essa pasta raiz automaticamente |
| `ARGUS_DB` | usa outro banco SQLite |
| `ARGUS_ALLOWED_TOOLS` | usa outro arquivo de comandos permitidos |
| `ARGUS_PONTE` | liga a ponte de validação (ver abaixo) |

## Verificações

Rodadas nesta ordem antes de fechar qualquer mudança:

```powershell
npm run typecheck                                 # tipos da interface
cargo test --workspace                            # core + desktop
cargo check -p argus-desktop
npm run teste:celular                             # web app do celular
npm run build
node --check crates/core/assets/remote/app.js     # sintaxe da web app
```

### Ponte de validação

Com `ARGUS_PONTE=1` o app abre uma porta local que deixa conferir a janela de
verdade, sem clicar:

```powershell
$env:ARGUS_PONTE=1; npm run app:dev
node scripts/ui.mjs ver
node scripts/ui.mjs clicar "Configurações"
node scripts/ui.mjs tecla Enter --seletor "textarea.chat-input"
node scripts/ui.mjs erros
```

Sem `--seletor`, a tecla vai para quem tem o foco — e com a janela sem foco do
Windows isso é o `body`. Se um pedido estourar o tempo, a saída diz qual lado
caiu: o servidor da ponte ou a página.

## Estrutura

```
src/              interface em React 18 + TypeScript + zustand
  api/            uma função tipada por comando Tauri, eventos e tipos que espelham o serde
  store/          estado global e a ligação dos eventos do core com a tela
  shell/          layout, barras, atalhos e ícones
  styles/         tokens.css (todas as cores por tema), components.css, shell.css
  views/          conversa, chat, workbench, explorer, servidores, provedores, configurações…
  dev/            ponte de validação e galeria de estados
src-tauri/        crate argus-desktop (Tauri 2) — comandos e repasse de eventos
src-mobile/       crate argus-celular (Tauri 2 Android): só a tela de pareamento
crates/core/      crate argus-core — orquestrador, provedores de agente, mural, banco,
                  servidor remoto, MCP, métricas, rotinas, permissões
scripts/          publicação, validação da janela, prints e testes da web app
```

Monaco e xterm entram por npm e são empacotados pelo vite; nada vem de CDN.

## Release

A versão fica em cinco lugares, que precisam andar juntos: `package.json`,
`src-tauri/tauri.conf.json`, `[workspace.package]` no `Cargo.toml`,
`src-mobile/tauri.conf.json` e `src-mobile/Cargo.toml`. Cada release tem uma tag
`vX.Y.Z` e o instalador `Argus_X.Y.Z_x64-setup.exe` anexado no GitHub.

A publicação sai de `node scripts/publicar.mjs`, rodado na máquina: a chave de
assinatura do atualizador nunca sai dela. O CI só confere. O histórico de cada
versão está no [CHANGELOG](CHANGELOG.md).
