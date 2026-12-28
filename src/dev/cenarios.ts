/**
 * Cenários da galeria de estados (ver `galeria.ts`).
 *
 * Cada cenário descreve **o que o backend responde**, não o que a tela desenha.
 * Isso é de propósito: a tela renderizada é a de verdade, com os mesmos
 * componentes, o mesmo CSS e os mesmos efeitos — só os dados são fabricados.
 * Um "estado vazio" aqui é o estado vazio que o usuário vê, não uma imitação.
 *
 * Três respostas possíveis para um comando:
 *
 *   { valor }   responde isso
 *   "demora"    nunca responde  → a tela fica em "carregando" para sempre
 *   { erro }    rejeita         → a tela mostra o caminho de erro
 *
 * Comando que o cenário não menciona passa direto para o backend real. Por isso
 * o app continua vivo (janela, tema, ponte) mesmo com meia dúzia de comandos
 * fabricados.
 */
import type { AuditFacets, AuditRecord, CofreEstado, CofreRegistro, CofreResumo, CommandSpec, MetricsReport, Project, ProjectChanged, ProjectStatus, RootInfo, Schedule, ServerInfo, Task } from "@/api";
import type { Connection, RepoInfo } from "@/views/connections/api";
import type { Area } from "@/store";
import type { ThemeId } from "@/store/theme";

export type Resposta = { valor: unknown } | "demora" | { erro: string };

export interface Cenario {
  /** Usado em `node scripts/galeria.mjs <id>` e no nome do arquivo da foto. */
  id: string;
  rotulo: string;
  /** Área que a galeria abre sozinha ao carregar. */
  area: Area;
  /** Tema forçado; ausente = o que estiver escolhido. */
  tema?: ThemeId;
  /** Largura da janela em px; ausente = 1400. */
  largura?: number;
  /**
   * Conversa a abrir como aba, para os cenários de Conversas.
   *
   * A área "chat" sozinha mostra sempre a conversa nova e vazia — é o estado em
   * que o app abre, e era o único que a galeria sabia fotografar. Com o id de
   * uma tarefa das fixtures, a aba abre com histórico e a tela de Conversas
   * cheia (cabeçalho da sessão, linha do tempo, compositor) entra na foto.
   */
  sessao?: number;
  respostas: Record<string, Resposta>;
  /**
   * Eventos do backend que este cenário recusa ouvir.
   *
   * Fabricar a resposta do comando não basta para as telas que também são
   * alimentadas por evento: o backend empurra a realidade logo depois do boot
   * e apaga a fixture. Calar `servers-changed` é o que mantém a lista cheia
   * cheia.
   */
  calar?: string[];
  /**
   * O que a validação exige ver na tela. Texto puro procura no `innerText`;
   * `@` na frente quer dizer seletor CSS. Sem isto, "a foto saiu" provaria só
   * que a área trocou — uma fixture que carregou vazia passaria.
   */
  esperar?: string[];
}

// ------------------------------------------------------------------ fixtures

const RAIZ = "D:/Dev/Projetos";

const projeto = (name: string): Project => ({ name, path: `${RAIZ}/${name}`, kinds: ["Node"] });

const RAIZ_CHEIA: RootInfo = {
  root: RAIZ,
  projects: ["loja-api", "loja-web", "painel", "integracao-fiscal", "app-mobile", "scripts"].map(projeto),
  watch_error: null,
};

/**
 * Agora, de verdade.
 *
 * Era um instante fixo, para que duas fotos do mesmo cenário fossem iguais ao
 * pixel. Só que o app mostra *tempo relativo*: um mês depois de escrito, o
 * instante fixo virou "No ar há 8775h13" na foto de Servidores — um número
 * absurdo, que estraga a foto muito mais do que a instabilidade que ele
 * evitava. As durações daqui são deslocamentos a partir deste ponto.
 */
const AGORA = Math.floor(Date.now() / 1000);

const tarefa = (id: number, prompt: string, state: Task["state"], project: string): Task => ({
  id,
  project: `${RAIZ}/${project}`,
  provider: "claude",
  prompt,
  state,
  workdir: null,
  session_id: `sess-${id}`,
  turns: 3,
  model: null,
  mode: "Direct",
  handoff: false,
  access: "normal",
  archived: false,
  fork_of: null,
});

/*
 * Duas sessões são **ramo** (`fork_of`), que é o que a barra esquerda aninha:
 * a 28 saiu da 27 e a 26 saiu da 28, para a foto ter dois níveis e não só um.
 * Sem isso a árvore de ramos nunca aparecia na galeria — era o caso que
 * existia no banco desde o "Voltar a este ponto" e nenhum cenário cobria.
 */
const TAREFAS: Task[] = [
  tarefa(31, "Corrigir o cálculo de ICMS ST na emissão", "Running", "integracao-fiscal"),
  tarefa(30, "Migrar o painel para a nova paleta", "Running", "painel"),
  tarefa(29, "Teste de ponta a ponta do checkout", "Queued", "loja-web"),
  tarefa(27, "Revisar o contrato da API de estoque", { Failed: "a CLI saiu com código 1" }, "loja-api"),
  { ...tarefa(28, "Subir o servidor de desenvolvimento", "Completed", "loja-api"), fork_of: 27 },
  { ...tarefa(26, "Servidor na porta livre mais próxima", "Completed", "loja-api"), fork_of: 28 },
];

const servidor = (pid: number, name: string, port: number, cwd: string): ServerInfo => ({
  pid,
  name,
  cmdline: `${name} run dev`,
  port,
  url: `http://localhost:${port}`,
  owner: { kind: "Session", id: 30 },
  started_at: AGORA - 3600,
  cwd: `${RAIZ}/${cwd}`,
  source: "session",
  exposure: null,
});

const SERVIDORES: ServerInfo[] = [
  servidor(12001, "node", 5173, "loja-web"),
  servidor(12002, "node", 3000, "loja-api"),
  servidor(12003, "python", 8000, "integracao-fiscal"),
  { ...servidor(12004, "node", 4321, "painel"), source: "folder" },
  {
    ...servidor(12005, "node", 8080, "app-mobile"),
    exposure: { kind: "cloudflared", label: "Cloudflare", pid: 12099, url: "https://exemplo.trycloudflare.com" },
  },
];

const agenda = (id: number, name: string, enabled: boolean, last: Schedule["last_status"]): Schedule => ({
  id,
  name,
  kind: "Agent",
  project: `${RAIZ}/loja-api`,
  provider: "claude",
  model: null,
  mode: null,
  prompt: "Rodar os testes e abrir uma conversa se algum quebrar",
  recurrence: { kind: "Daily", time: "07:30" },
  enabled,
  created_at: AGORA - 86_400 * 30,
  last_run: AGORA - 86_400,
  next_run: AGORA + 3600,
  last_task: 28,
  last_status: last,
  last_late: false,
});

const AGENDAS: Schedule[] = [
  agenda(1, "Testes da manhã", true, "Completed"),
  agenda(2, "Varredura de dependências", true, { Failed: "npm audit saiu com código 1" }),
  agenda(3, "Resumo da semana", false, null),
];

/**
 * Um evento da trilha. `seq` é a posição na cadeia e `atras` são os segundos
 * desde agora — relativo, não absoluto, para a foto cair sempre em "Hoje" e o
 * separador de dia aparecer.
 */
function evento(seq: number, atras: number, action: string, campos: Partial<AuditRecord>): AuditRecord {
  const h = (n: number) => String(n).padStart(2, "0").repeat(32).slice(0, 64);
  return {
    seq,
    event_id: `00000000-0000-4000-8000-${String(seq).padStart(12, "0")}`,
    occurred_at: Math.floor(Date.now() / 1000) - atras,
    actor_type: "user",
    actor_id: null,
    action,
    resource_type: null,
    resource_id: null,
    project_id: "D:\\Dev\\Projetos\\loja-api",
    session_id: null,
    task_id: null,
    origin: "desktop",
    decision: "not_applicable",
    result: "success",
    correlation_id: campos.task_id != null ? `task:${campos.task_id}` : null,
    details: null,
    schema_version: 1,
    prev_hash: h(seq - 1),
    hash: h(seq),
    ...campos,
  };
}

/*
 * Trilha de auditoria da galeria.
 *
 * Os seis eventos são escolhidos para cobrir o que a tela tem de mostrar
 * diferente: uma ferramenta negada (borda vermelha), uma falha, uma ação
 * privilegiada (selo), um comando com texto longo na coluna do meio, e dois
 * eventos da mesma conversa para a correlação aparecer. Hashes são fixos: foto
 * que muda a cada rodada não serve para comparar.
 */
const AUDITORIA: AuditRecord[] = [
  evento(6, 0, "ferramenta.negada", {
    actor_type: "agent",
    actor_id: "claude",
    origin: "cli",
    decision: "denied",
    result: "failure",
    resource_type: "ferramenta",
    resource_id: "PowerShell",
    task_id: 31,
    details: { comando: "git push origin main", provedor: "claude", modo_acesso: "normal" },
  }),
  evento(5, 40, "comando.executou", {
    actor_type: "agent",
    actor_id: "claude",
    origin: "cli",
    decision: "allowed",
    resource_type: "ferramenta",
    resource_id: "PowerShell",
    task_id: 31,
    details: { comando: "npm run typecheck", provedor: "claude", modo_acesso: "normal" },
  }),
  evento(4, 300, "remoto.ligou", {
    origin: "desktop",
    decision: "allowed",
    resource_type: "servidor",
    resource_id: "remoto",
    details: { porta: 7788, exposicao: "Tailscale", url_publica: "https://maquina.ts.net" },
  }),
  evento(3, 900, "processo.encerrou", {
    origin: "desktop",
    decision: "allowed",
    result: "failure",
    resource_type: "processo",
    resource_id: "18240",
    details: { servidor: "loja-api", porta: 3000, erro: "processo 18240 não pertence a nenhuma sessão" },
  }),
  evento(2, 3600, "tarefa.iniciou", {
    actor_type: "system",
    origin: "module",
    resource_type: "tarefa",
    resource_id: "31",
    task_id: 31,
    details: { provedor: "claude" },
  }),
  evento(1, 90_000, "permissao.comandos_alterou", {
    origin: "desktop",
    decision: "allowed",
    resource_type: "politica",
    resource_id: "comandos_liberados",
    details: { antes: "npm test", depois: "npm test · npm run build" },
  }),
];

const FACETAS_VAZIAS: AuditFacets = { actions: [], origins: [], actor_types: [], projects: [] };

/** Só o que existe na trilha fabricada: a faceta vem do banco, não de uma lista fixa. */
const FACETAS: AuditFacets = {
  actions: [...new Set(AUDITORIA.map((e) => e.action))].sort(),
  origins: [...new Set(AUDITORIA.map((e) => e.origin))].sort(),
  actor_types: [...new Set(AUDITORIA.map((e) => e.actor_type))].sort(),
  projects: [...new Set(AUDITORIA.map((e) => e.project_id).filter((p): p is string => !!p))].sort(),
};

const linha = (key: string, mult: number) => ({
  key,
  input_tokens: 120_000 * mult,
  output_tokens: 18_000 * mult,
  cache_read: 900_000 * mult,
  cache_write: 60_000 * mult,
  turns: 40 * mult,
  api_cost_usd: 3.2 * mult,
});

/** Quatorze dias com variação real: é o que mostra se a escala do gráfico presta. */
const DIAS = [31, 47, 12, 55, 38, 61, 44, 29, 50, 66, 41, 35, 58, 49].map((v, i) => ({
  day: `2026-11-${String(i + 8).padStart(2, "0")}`,
  line: linha("", v / 10),
}));

const RELATORIO: MetricsReport = {
  total: linha("total", 56),
  projects: [linha(`${RAIZ}/loja-api`, 22), linha(`${RAIZ}/painel`, 15), linha(`${RAIZ}/integracao-fiscal`, 11), linha(`${RAIZ}/loja-web`, 8)],
  providers: [linha("claude", 44), linha("codex", 12)],
  models: [linha("sonnet", 38), linha("haiku", 12), linha("opus", 6)],
  days: DIAS,
  has_db: true,
  insights: {
    cache_hit_rate: 0.82,
    split: { input: 12.4, cache_write: 9.1, cache_read: 4.8, output: 31.2 },
    tasks: [31, 30, 29, 28, 27].map((id) => ({
      task_id: id,
      project: "loja-api",
      title: TAREFAS.find((t) => t.id === id)?.prompt ?? "",
      cost: 12.5 - id * 0.3,
      turns: 18,
      cost_per_turn: 0.7,
      max_context: 148_000,
      cache_hit_rate: 0.8,
    })),
    rewrite_turns: 4,
    rewrite_write_cost: 1.9,
    rewrites: [],
  },
};

/**
 * Histórico da conversa 31, com um pouco de cada linha que a tela sabe desenhar:
 * pedido, raciocínio, ferramenta que deu certo, ferramenta que falhou, aviso e
 * resposta final. Uma conversa só de texto não mostraria nada do que a linha do
 * tempo faz.
 */
const HISTORICO: unknown[] = [
  { User: "O ICMS ST está vindo zerado na emissão quando o produto tem redução de base. Investiga e corrige." },
  { Thinking: "Primeiro achar onde a base reduzida entra no cálculo; o zero provavelmente vem de uma divisão por uma alíquota ainda não carregada." },
  { ToolUse: { name: "Grep", input: { pattern: "icms_st", path: "src/fiscal" } } },
  { ToolResult: { ok: true, output: "src/fiscal/calculo.rs:142\nsrc/fiscal/calculo.rs:198\nsrc/fiscal/testes.rs:77" } },
  { Text: "A redução de base é aplicada **depois** do cálculo do ST, em `calculo.rs:198`. Com redução, a base que chega ao ST já foi zerada." },
  { ToolUse: { name: "Edit", input: { file_path: "src/fiscal/calculo.rs" } } },
  { ToolResult: { ok: true, output: "1 alteração aplicada" } },
  { ToolUse: { name: "Bash", input: { command: "cargo test -p fiscal" } } },
  { ToolResult: { ok: false, output: "test st_com_reducao ... FAILED\nesperado 42.18, veio 42.17" } },
  // Negação com comando longo: o cartão recolhe depois de três linhas.
  {
    Denied: {
      tool: "Bash",
      command:
        "cat > scripts/conferir-st.sh <<'EOF'\n#!/usr/bin/env bash\nset -euo pipefail\nfor nota in fixtures/notas/*.xml; do\n  cargo run -q -p fiscal -- conferir \"$nota\" --st --reducao\ndone\nEOF\nchmod +x scripts/conferir-st.sh && ./scripts/conferir-st.sh",
    },
  },
  { Denied: { tool: "Write", command: "" } },
  { Notice: { level: "warn", text: "O teste compara centavos com igualdade exata." } },
  { ToolUse: { name: "Bash", input: { command: "cargo test -p fiscal" } } },
  { ToolResult: { ok: true, output: "test result: ok. 34 passed; 0 failed" } },
  { Text: "Corrigido: a redução passou a entrar antes do ST e o arredondamento virou meio-para-cima em duas casas, como manda a nota técnica. Os 34 testes do módulo fiscal passam." },
  { Usage: { input_tokens: 18_400, output_tokens: 3_100, cache_read: 212_000, cache_write: 14_900 } },
];

/**
 * Aparelhos conectados.
 *
 * A moldura do Screen-Mirror fica vazia na foto: o painel é outro aplicativo,
 * servido por um sidecar que não está no ar durante a galeria, e não há como
 * fabricar o conteúdo de um iframe pelo `invoke`. O cenário existe para o que é
 * do Argus — a lista de aparelhos, o cabeçalho com o modelo, a legenda da
 * moldura e a ficha à direita.
 */
const MIRROR_NO_AR = {
  dir: "D:/Dev/Projetos/Screen-Mirror",
  node: "22.18.0",
  nodeTooOld: false,
  needsInstall: false,
  url: "http://127.0.0.1:7331",
  pid: 15_440,
  error: null,
  agentsMcp: true,
};

const APARELHOS = {
  devices: [
    { serial: "R58N70PQRST", state: "device", model: "Galaxy S23", connection: "usb" },
    { serial: "192.168.0.42:5555", state: "device", model: "Redmi Note 12", connection: "wifi" },
    { serial: "ZY22GHJK9L", state: "unauthorized", model: null, connection: "usb" },
  ],
  mirroring: ["R58N70PQRST"],
};

// ------------------------------------------------------------------ cenários

/**
 * Tudo vazio: nenhuma pasta raiz, nenhuma sessão, nada rodando.
 *
 * `workspace_current` é o que a carga inicial chama (`bootstrap.ts`);
 * `workspace_refresh` é o do botão "Atualizar" e do foco da janela. Os dois
 * precisam responder igual, senão a tela muda sozinha quando alguém volta para
 * a janela no meio da sessão de fotos.
 */
const VAZIO: Record<string, Resposta> = {
  workspace_current: { valor: null },
  workspace_refresh: { valor: null },
  tasks_list: { valor: [] },
  servers_list: { valor: [] },
  schedules_list: { valor: [] },
  audit_list: { valor: { rows: [], next: null, total: 0 } },
  audit_facets: { valor: FACETAS_VAZIAS },
};

/** Backend que nunca responde: é o estado "carregando" de cada tela. */
const DEMORA = (...cmds: string[]): Record<string, Resposta> =>
  Object.fromEntries(cmds.map((c) => [c, "demora" as Resposta]));

const ERRO = (msg: string, ...cmds: string[]): Record<string, Resposta> =>
  Object.fromEntries(cmds.map((c) => [c, { erro: msg } as Resposta]));

const CHEIO: Record<string, Resposta> = {
  workspace_current: { valor: RAIZ_CHEIA },
  workspace_refresh: { valor: RAIZ_CHEIA },
  workspace_open_root: { valor: RAIZ_CHEIA },
  monitor_statuses: { valor: [] },
  tasks_list: { valor: TAREFAS },
  servers_list: { valor: SERVIDORES },
  schedules_list: { valor: AGENDAS },
  metrics_report: { valor: RELATORIO },
  audit_list: { valor: { rows: AUDITORIA, next: null, total: AUDITORIA.length } },
  audit_facets: { valor: FACETAS },
  audit_verify: { valor: { checked: AUDITORIA.length, broken_at: null, problem: null } },
};

/**
 * Status git dos seis projetos da raiz cheia.
 *
 * As idades são escolhidas para cobrir as três faixas da aba Inatividade, que é
 * o que a foto precisa provar: `scripts` passa de um ano (vermelho),
 * `app-mobile` e `loja-web` passam de trinta dias (amarelo), o resto é recente
 * (verde). `app-mobile` tem alteração solta na pasta de propósito — parado há
 * meses **com** trabalho não commitado é o caso que a aba existe para achar.
 */
const gitStatus = (branch: string, diasAtras: number, ahead: number, behind: number, alterados: number): ProjectStatus => ({
  branch,
  ahead,
  behind,
  changed_files: Array.from({ length: alterados }, (_, i) => [`src/arquivo-${i + 1}.ts`, "Modified" as const]),
  last_commit: {
    id: `c0ffee${diasAtras}`,
    message: "Ajusta o cálculo do frete por faixa de CEP",
    author: "Gabriel",
    time: AGORA - 86_400 * diasAtras,
  },
});

const STATUSES: ProjectChanged[] = [
  { path: `${RAIZ}/loja-api`, status: gitStatus("main", 0, 2, 0, 3) },
  { path: `${RAIZ}/loja-web`, status: gitStatus("feat/checkout", 41, 0, 5, 0) },
  { path: `${RAIZ}/painel`, status: gitStatus("main", 4, 0, 0, 1) },
  { path: `${RAIZ}/integracao-fiscal`, status: gitStatus("main", 12, 1, 0, 0) },
  { path: `${RAIZ}/app-mobile`, status: gitStatus("main", 98, 0, 0, 7) },
  { path: `${RAIZ}/scripts`, status: gitStatus("master", 420, 0, 0, 0) },
];

const cmd = (program: string, ...args: string[]): CommandSpec => ({ program, args, cwd: null, env: [] });

const CONEXOES: Connection[] = [
  { id: "gh", label: "GitHub", installed: true, logged_in: true, account: "ShinuuL", error: null, login: cmd("gh", "auth", "login") },
  { id: "vercel", label: "Vercel", installed: true, logged_in: true, account: "shinuul", error: null, login: cmd("vercel", "login") },
  { id: "gcloud", label: "Google Cloud", installed: true, logged_in: false, account: null, error: null, login: cmd("gcloud", "auth", "login") },
  { id: "firebase", label: "Firebase", installed: false, logged_in: false, account: null, error: null, login: cmd("firebase", "login") },
];

/**
 * O `gh` responde o mesmo repositório para todo projeto.
 *
 * É a limitação de fabricar por comando, não por argumento: `connections_repo`
 * recebe o projeto, e o cenário não vê o argumento. Para as fotos de Git basta
 * — o que está sendo provado é a tabela, não qual repositório é qual. Deixar
 * sem fixture seria pior: aí a coluna GitHub viraria seis chips de "erro".
 */
const REPO: RepoInfo = {
  name_with_owner: "ShinuuL/loja-api",
  url: "https://github.com/ShinuuL/loja-api",
  default_branch: "main",
  admin: true,
  pull_requests: [
    { number: 142, title: "Frete por faixa de CEP" },
    { number: 139, title: "Sobe o worker de preços para o cron novo" },
  ],
};

/** Raiz cheia **com** git: é o que as abas de Git precisam para ter linha. */
const CHEIO_GIT: Record<string, Resposta> = {
  ...CHEIO,
  monitor_statuses: { valor: STATUSES },
  connections_status: { valor: CONEXOES },
  connections_repo: { valor: REPO },
};

/**
 * Eventos calados em todo cenário (ver `Cenario.calar`).
 *
 * São os que empurram a realidade por cima do que foi fabricado. Ficam de fora
 * os do terminal (`pty-*`) e os de mídia: nenhum cenário mexe com eles, e calar
 * o que não atrapalha só esconderia defeito de verdade na hora da foto.
 */
const CALAR = ["servers-changed", "schedules-changed", "workspace-changed", "project-changed", "runs-changed", "run-finished", "orch"];

const lista = (cs: Omit<Cenario, "calar">[]): Cenario[] => cs.map((c) => ({ ...c, calar: CALAR }));

/** O que a aba de conversa lê ao abrir a tarefa 31 das fixtures. */
const CONVERSA: Record<string, Resposta> = {
  ...CHEIO,
  task_get: { valor: TAREFAS[0] },
  task_history: { valor: HISTORICO },
  task_todos: { valor: [] },
  task_checkpoints: { valor: [] },
  task_subagents: { valor: [] },
  task_subagent_times: { valor: [] },
  task_effort: { valor: null },
  task_idle_secs: { valor: null },
};

/** Área Agentes com um elenco de dois papéis; gravar o elenco só responde ok. */
const ELENCO: Record<string, Resposta> = {
  ...CONVERSA,
  task_elenco: {
    valor: [
      { nome: "mural-core", descricao: "Mexe no mural e nos recados. Use quando a mudança tocar o mural.", arquivos: ["crates/core/src/mural.rs"], criterio: "Testes do mural passam." },
      { nome: "tela-agentes", descricao: "Cuida da área Agentes da interface.", arquivos: ["src/areas/agents/**"], criterio: "" },
    ],
  },
  task_set_elenco: { valor: null },
  claude_agents_list: { valor: [{ nome: "general-purpose", descricao: "Agente de uso geral.", de_arquivo: false }] },
};

/**
 * O agente escreveu uma pergunta com opções e errou o JSON (foi o que aconteceu
 * de verdade em 2026-11-21: faltou a chave final). Antes, o bloco inteiro saía
 * pelo caminho do markdown e o usuário levava mil caracteres de JSON cru sem
 * pergunta nenhuma; agora vira um aviso de uma linha (ver `ask.ts`).
 */
const ASK_QUEBRADO: Record<string, Resposta> = {
  ...CONVERSA,
  task_get: { valor: { ...TAREFAS[0], state: "Completed" as Task["state"] } },
  task_history: {
    valor: [
      { User: "Terminou o passo 3? Me diz o que vem depois." },
      {
        Text:
          "As quatro telas estão feitas. Sobre o que vem depois:\n\n" +
          '```argus-ask\n{"questions":[{"header":"Próximo passo","question":"Por onde seguir?","options":[{"label":"Comparar as telas","description":"Diff contra os prints antigos"}]}]\n```',
      },
      { Result: { ok: true, summary: "", cost: null } },
    ],
  },
};

const DISPOSITIVOS: Record<string, Resposta> = {
  ...VAZIO,
  devices_status: { valor: MIRROR_NO_AR },
  devices_list: { valor: APARELHOS },
  devices_apks: { valor: [] },
};

/** Cofre trancado: a tela de senha-mestra, sem tocar no cofre real. */
const COFRE_TRANCADO: Record<string, Resposta> = {
  ...VAZIO,
  cofre_status: {
    valor: {
      gaveta: "ferramenta",
      existe: true,
      aberto: false,
      caminho: "C:/Users/eu/AppData/Roaming/argus-dev/cofre/ferramenta.kdbx",
      expira_em_seg: null,
      aberto_ha_seg: null,
    } satisfies CofreEstado,
  },
  cofre_cache_disponivel: { valor: false },
};

/** Cofre aberto com dois registros: prova a lista e o botão de revelar. */
const COFRE_ABERTO: Record<string, Resposta> = {
  ...VAZIO,
  cofre_status: {
    valor: {
      gaveta: "ferramenta",
      existe: true,
      aberto: true,
      caminho: "C:/Users/eu/AppData/Roaming/argus-dev/cofre/ferramenta.kdbx",
      expira_em_seg: 240,
      aberto_ha_seg: 60,
    } satisfies CofreEstado,
  },
  cofre_cache_disponivel: { valor: false },
  cofre_listar: {
    valor: [
      {
        id: "1",
        nome: "OpenRouter",
        servico: "openrouter",
        tipo: "token",
        projeto: "D:/Dev/Projetos/Argus",
        usuario: null,
        url: "https://openrouter.ai",
        env: "OPENROUTER_API_KEY",
        atualizado: "2026-12-18 10:00:00",
      },
      {
        id: "2",
        nome: "Figma",
        servico: "figma",
        tipo: "token",
        projeto: null,
        usuario: "eu",
        url: "https://figma.com",
        env: null,
        atualizado: "2026-12-17 09:00:00",
      },
    ] satisfies CofreResumo[],
  },
  cofre_revelar: {
    valor: {
      id: "1",
      nome: "OpenRouter",
      servico: "openrouter",
      tipo: "token",
      projeto: "D:/Dev/Projetos/Argus",
      usuario: null,
      url: "https://openrouter.ai",
      env: "OPENROUTER_API_KEY",
      atualizado: "2026-12-18 10:00:00",
      notas: null,
      segredo: "sk-or-v1-falsa-da-galeria",
    } satisfies CofreRegistro,
  },
};

export const CENARIOS: Cenario[] = lista([
  // ---- vazio (o que os prints de 2026-11-21 já mostraram, agora reproduzível)
  { id: "conversas-vazio", rotulo: "Conversas · sem pasta raiz", area: "chat", respostas: VAZIO, esperar: ["Comece abrindo seus projetos", "Abrir pasta raiz"] },
  { id: "dispositivos-vazio", rotulo: "Dispositivos · sidecar parado", area: "devices", respostas: { ...VAZIO, devices_status: { valor: { ...MIRROR_NO_AR, url: null, pid: null } } }, esperar: ["Sidecar parado", "Screen-Mirror"] },
  { id: "git-vazio", rotulo: "Git · vazio", area: "git", respostas: VAZIO, esperar: ["@[data-ponte='vazio']", "Nenhum projeto com git na pasta raiz"] },
  /*
   * A foto abre em Repositórios (a aba padrão), e é de lá que ela prova a
   * Inatividade: o contador da aba e a barra de status leem a mesma conta que
   * a tabela da aba. A galeria não sabe trocar de aba — validar o número que
   * sobe das fixtures (`app-mobile` 98 dias e `scripts` 420) é o que dá para
   * cobrir sem inventar um clique no runner.
   */
  { id: "git-cheio", rotulo: "Git · repositórios e inatividade", area: "git", respostas: CHEIO_GIT, esperar: ["6 repositórios", "Inatividade", "3 parados há 30+ dias", "em dia"] },
  { id: "servidores-vazio", rotulo: "Servidores · vazio", area: "servers", respostas: VAZIO, esperar: ["@[data-ponte='vazio']", "Nenhum servidor em execução"] },
  { id: "agendadas-vazio", rotulo: "Agendadas · vazio", area: "tasks", respostas: VAZIO, esperar: ["@[data-ponte='vazio']", "Nenhuma rotina"] },
  { id: "auditoria-vazio", rotulo: "Auditoria · trilha vazia", area: "audit", respostas: VAZIO, esperar: ["@[data-ponte='vazio']", "A trilha está vazia"] },
  { id: "cofre-trancado", rotulo: "Cofre · trancado", area: "cofre", respostas: COFRE_TRANCADO, esperar: ["Cofre trancado"] },
  { id: "cofre-aberto", rotulo: "Cofre · aberto", area: "cofre", respostas: COFRE_ABERTO, esperar: ["OpenRouter", "Figma"] },
  { id: "metricas-vazio", rotulo: "Métricas · sem histórico", area: "metrics", respostas: { ...VAZIO, metrics_report: { valor: { ...RELATORIO, has_db: false, days: [], projects: [], providers: [], models: [], total: linha("total", 0) } } }, esperar: ["Histórico desligado", "Nenhum uso registrado no período"] },

  // ---- carregando (a área já prova que a tela montou; o texto muda de tela para tela)
  { id: "servidores-carregando", rotulo: "Servidores · carregando", area: "servers", respostas: DEMORA("servers_list") },
  { id: "metricas-carregando", rotulo: "Métricas · carregando", area: "metrics", respostas: DEMORA("metrics_report") },
  { id: "agendadas-carregando", rotulo: "Agendadas · carregando", area: "tasks", respostas: DEMORA("schedules_list") },
  { id: "auditoria-carregando", rotulo: "Auditoria · carregando", area: "audit", respostas: DEMORA("audit_list", "audit_facets") },

  // ---- erro
  { id: "servidores-erro", rotulo: "Servidores · erro", area: "servers", respostas: ERRO("não consegui listar as portas: acesso negado", "servers_list"), esperar: ["acesso negado"] },
  { id: "metricas-erro", rotulo: "Métricas · erro", area: "metrics", respostas: ERRO("banco de histórico corrompido (database disk image is malformed)", "metrics_report"), esperar: ["banco de histórico corrompido"] },
  { id: "agendadas-erro", rotulo: "Agendadas · erro", area: "tasks", respostas: ERRO("não consegui ler as rotinas", "schedules_list"), esperar: ["não consegui ler as rotinas"] },
  { id: "auditoria-erro", rotulo: "Auditoria · banco indisponível", area: "audit", respostas: ERRO("auditoria indisponível: o banco não abriu nesta sessão", "audit_list"), esperar: ["o banco não abriu nesta sessão"] },
  { id: "dispositivos-erro", rotulo: "Dispositivos · ADB recusando", area: "devices", respostas: ERRO("adb: device unauthorized. Confirme a depuração USB no aparelho.", "devices_list", "devices_status"), esperar: ["device unauthorized"] },

  // ---- cheio
  { id: "servidores-cheio", rotulo: "Servidores · cheio", area: "servers", respostas: CHEIO, esperar: ["5 em execução", "loja-api"] },
  { id: "agendadas-cheio", rotulo: "Agendadas · cheio", area: "tasks", respostas: CHEIO, esperar: ["Testes da manhã", "Varredura de dependências"] },
  { id: "metricas-cheio", rotulo: "Métricas · 14 dias", area: "metrics", respostas: CHEIO, esperar: ["Tokens por dia", "82%"] },
  /*
   * A foto cobra as três marcações que separam esta tela de uma lista comum: o
   * selo de ação privilegiada, a pílula "negado" e o comando que o agente
   * tentou rodar. Se a linha negada perder o destaque, o texto some junto.
   */
  { id: "auditoria-cheio", rotulo: "Auditoria · timeline", area: "audit", respostas: CHEIO, esperar: ["6 eventos no filtro", "Ferramenta negada", "git push origin main", "privilegiada", "negado"] },
  { id: "agentes-elenco", rotulo: "Agentes · elenco do Enxame", area: "agents", sessao: 31, respostas: ELENCO, esperar: ["Elenco"] },
  { id: "conversas-cheio", rotulo: "Conversas · com histórico", area: "chat", sessao: 31, respostas: CONVERSA, esperar: ["Corrigir o cálculo de ICMS ST", "Os 34 testes do módulo fiscal passam"] },
  /*
   * A barra esquerda com ramos aninhados. `esperar` cobra as três linhas da
   * cadeia 27 → 28 → 26: se a árvore pendurasse um ramo no pai errado, ou
   * sumisse com ele, uma delas faltaria no texto da tela.
   */
  { id: "conversas-ramos", rotulo: "Conversas · ramos aninhados", area: "chat", respostas: CHEIO, esperar: ["Revisar o contrato da API de estoque", "Subir o servidor de desenvolvimento", "Servidor na porta livre mais próxima"] },
  { id: "conversas-ask-quebrado", rotulo: "Conversas · pergunta ilegível", area: "chat", sessao: 31, respostas: ASK_QUEBRADO, esperar: ["não deu para ler"] },
  { id: "dispositivos-cheio", rotulo: "Dispositivos · três aparelhos", area: "devices", respostas: DISPOSITIVOS, esperar: ["Galaxy S23", "Redmi Note 12"] },

  // ---- janela estreita e os outros três temas, sobre a tela mais densa
  { id: "servidores-estreito", rotulo: "Servidores · 900 px", area: "servers", largura: 900, respostas: CHEIO, esperar: ["5 em execução"] },
  { id: "metricas-ciano", rotulo: "Métricas · Ardósia", area: "metrics", tema: "ciano", respostas: CHEIO, esperar: ["Tokens por dia"] },
  { id: "metricas-ambar", rotulo: "Métricas · Grafite", area: "metrics", tema: "ambar", respostas: CHEIO, esperar: ["Tokens por dia"] },
  { id: "metricas-violeta", rotulo: "Métricas · Noite", area: "metrics", tema: "violeta", respostas: CHEIO, esperar: ["Tokens por dia"] },
]);

export const acharCenario = (id: string): Cenario | undefined => CENARIOS.find((c) => c.id === id);
