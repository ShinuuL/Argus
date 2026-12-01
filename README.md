# Argus

**Um centro de comando local para projetos, agentes de IA e ferramentas de desenvolvimento.**

O Argus é uma IDE desktop que reúne projetos de uma pasta raiz e orquestra agentes de programação por meio de suas CLIs oficiais. Seu objetivo é permitir que o desenvolvedor distribua trabalho entre agentes, acompanhe execuções, revise alterações e mantenha controle sobre o que será aplicado ao projeto.

> O Argus está em desenvolvimento ativo. Recursos descritos neste README devem ser interpretados conforme o estado indicado no repositório; propostas futuras estão documentadas em `docs/ESPECIFICACAO_EVOLUCAO.md`.

## Visão geral

- Gerenciamento de múltiplos projetos em uma única interface.
- Orquestração de Claude Code, OpenCode, Codex e Gemini por suas CLIs.
- Sessões, histórico, anexos e acompanhamento de execução.
- Revisão de alterações com diff, aplicação ou descarte.
- Trabalho direto na pasta ou isolado em Git worktrees.
- Terminais, servidores, métricas e ferramentas de desenvolvimento.
- Acompanhamento remoto pelo celular, com evolução planejada para registro offline de pendências.

## Arquitetura

| Camada | Tecnologia |
|---|---|
| Desktop | Tauri 2 |
| Interface | React + TypeScript |
| Core | Rust (`argus-core`) |
| Persistência | SQLite |
| Mobile | Tauri 2 / Android |
| Agentes | CLIs oficiais dos provedores |
| Acesso remoto | Axum |

O core Rust concentra a lógica de orquestração, processos, permissões, isolamento e persistência. A interface se comunica com o backend por comandos Tauri tipados e eventos.

### Princípios

- As CLIs oficiais cuidam da autenticação dos respectivos provedores.
- O Argus não deve extrair nem armazenar tokens de autenticação dos agentes.
- Alterações feitas por agentes devem permanecer revisáveis.
- Processos e tarefas precisam manter relação com projeto e sessão de origem.
- Ações sensíveis devem passar pela política de permissões.

## Requisitos

Para desenvolvimento no Windows:

- Rust stable (MSVC).
- Node.js 20 ou superior.
- WebView2.
- CLIs dos agentes que você pretende utilizar, instaladas e autenticadas separadamente.
- Android SDK/NDK para compilar o aplicativo mobile.

## Desenvolvimento

Clone o repositório:

```bash
git clone https://github.com/ShinuuL/Argus.git
cd Argus
npm install
```

Executar somente o frontend:

```bash
npm run dev
```

Executar o aplicativo desktop com recarga:

```bash
npm run app:dev
```

Verificar tipos e build:

```bash
npm run typecheck
npm run build
```

Testes do core:

```bash
cargo test --workspace
```

## Aplicativo Android

O projeto mobile fica em `src-mobile` e não faz parte do workspace Cargo principal.

Inicializar o ambiente Android, quando necessário:

```bash
npm run celular:init
```

Executar no dispositivo/emulador:

```bash
npm run celular:dev
```

Gerar APK:

```bash
npm run celular:apk
```

A geração e assinatura de releases devem seguir os scripts e instruções do repositório. Não armazene keystores, senhas ou arquivos de assinatura no Git.

## Estrutura do projeto

```text
Argus/
├── crates/
│   └── core/          # Lógica principal em Rust
├── docs/              # Documentação do projeto
├── public/            # Recursos estáticos
├── scripts/           # Scripts de desenvolvimento e validação
├── src/               # Interface React + TypeScript
├── src-mobile/        # Aplicativo Android Tauri
├── src-tauri/         # Aplicação desktop e comandos Tauri
├── AGENTS.md          # Regras para agentes e colaboradores
├── CHANGELOG.md       # Histórico de versões
├── DESIGN.md          # Sistema visual
├── PENDENCIAS.md      # Integrações e pendências
├── PRODUCT.md         # Direção de produto
└── PROXIMOS_PASSOS.md # Estado e roadmap de trabalho
```

## Segurança

- O acesso remoto permanece desativado por padrão.
- O servidor remoto exige autenticação.
- As CLIs mantêm suas próprias credenciais.
- Permissões e isolamento são tratados no core.
- Não coloque tokens, senhas, keystores ou dados pessoais em issues, commits ou logs.
- Revise `AGENTS.md` antes de solicitar alterações a agentes de código.

## Documentação

- [Especificação de evolução](docs/ESPECIFICACAO_EVOLUCAO.md) — tarefas em segundo plano, APK offline, integração Claude CLI, auditoria, segurança e roadmap.
- [AGENTS.md](AGENTS.md) — regras obrigatórias para agentes que trabalham no repositório.
- [PRODUCT.md](PRODUCT.md) — propósito e posicionamento do produto.
- [DESIGN.md](DESIGN.md) — sistema visual.
- [PROXIMOS_PASSOS.md](PROXIMOS_PASSOS.md) — estado atual e próximos passos.
- [PENDENCIAS.md](PENDENCIAS.md) — integração de outros projetos.

## Roadmap de evolução

As próximas frentes propostas estão detalhadas na especificação:

1. Fortalecer o lifecycle de turnos, hosts e tarefas assíncronas; implementar um painel Tasks por sessão inspirado no Claude Code Desktop.
2. Construir a tela de auditoria.
3. Adicionar caixa de saída offline no APK e sincronização idempotente.
4. Ampliar a experiência Claude Code exclusivamente pela CLI.
5. Medir e diagnosticar a lentidão de inicialização antes de otimizar.
6. Reforçar segurança, recuperação e testes.

Esses itens são propostas, não promessas de disponibilidade em uma versão específica.

## Contribuição e fluxo de trabalho

Antes de alterar código:

1. Leia `AGENTS.md`.
2. Confirme o escopo e os arquivos envolvidos.
3. Não adicione dependências sem autorização.
4. Não faça commit ou push sem solicitação explícita.
5. Atualize `PROXIMOS_PASSOS.md` e `PENDENCIAS.md` quando aplicável.
6. Execute os gates de validação definidos em `AGENTS.md`.

## Licença

Consulte o arquivo `LICENSE` do repositório. Se ainda não houver uma licença publicada, os termos de uso e redistribuição devem ser definidos antes de distribuir o projeto.

---

**Argus — O Vigia de Muitos Olhos.**
