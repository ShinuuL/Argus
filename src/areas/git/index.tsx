/**
 * Área "Git" em tela cheia (telas 05 e 10 do mockup): abas Repositórios,
 * Pull requests, Inatividade, Conexões e Alterações (revisão da sessão em
 * foco). Os dados vêm do `gh` (connections_repo), do status git dos projetos e
 * do diff da sessão. O que o backend ainda não fornece (checks, revisões, data
 * de atualização dos PRs) aparece como "—" ou estado vazio.
 *
 * Três decisões de organização:
 *
 * 1. **"Branches locais" não existe mais.** A aba mostrava Projeto, branch,
 *    remoto e último commit — as mesmas linhas de Repositórios, com metade das
 *    colunas. Duas tabelas sobre o mesmo conjunto de projetos é o usuário
 *    tendo que lembrar em qual delas estava a coluna que ele quer. Virou uma
 *    tabela só.
 * 2. **"Conexões" saiu de dentro de Repositórios.** O login das CLIs ficava
 *    num cartão embaixo da tabela, onde ninguém procura o motivo de a coluna
 *    GitHub estar vazia. Virou aba, com o diagnóstico junto.
 * 3. **"Inatividade" é nova.** Responde "o que está parado e desde quando",
 *    que nenhuma das outras abas respondia sem o usuário varrer a coluna
 *    "Quando" linha por linha.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, baseName, errorMessage, type CommitInfo, type Path } from "@/api";
import { useApp, useLayout, useWorkbench } from "@/store";
import { useActiveContext } from "@/shell/useActiveContext";
import { connectionsRepo, connectionsStatus, type Connection, type RepoInfo } from "@/views/connections/api";
import { AreaHeader, Btn, Chip, DataTable, Empty, StatusDot, Tab, Tabs, type Column, type Tone, AreaStatus } from "@/ui";
import { Icon } from "@/shell/icons";
import { Review, useSessionDiff } from "./Review";
import "./git.css";

type GitTab = "repos" | "prs" | "idle" | "conns" | "changes";

/** Resposta do `gh` para um projeto: undefined = consultando, null = não é GitHub, string = erro. */
type Repo = RepoInfo | null | string | undefined;

interface PrRow {
  key: string;
  project: Path;
  repo: RepoInfo;
  number: number;
  title: string;
}

/** Linha da aba Inatividade. `dias` é null quando o repositório não tem nenhum commit. */
interface IdleRow {
  path: Path;
  dias: number | null;
  commit: CommitInfo | null;
}

const NO_DATA = "O Argus ainda não lê esta informação do GitHub";

/** A partir de quantos dias sem commit um projeto conta como parado. */
const PARADO_DIAS = 30;
const DIA_MS = 86_400_000;

/** "hoje", "há 12 dias", "há 4 meses" — a escala muda para o número não virar ruído. */
function haQuanto(dias: number): string {
  if (dias <= 0) return "hoje";
  if (dias === 1) return "ontem";
  if (dias < 60) return `há ${dias} dias`;
  const anos = Math.floor(dias / 365);
  if (anos >= 1) return anos === 1 ? "há 1 ano" : `há ${anos} anos`;
  return `há ${Math.floor(dias / 30)} meses`;
}

const dataHora = (t: number) => new Date(t * 1000).toLocaleString("pt-BR", { dateStyle: "short", timeStyle: "short" });

/** Verde até 30 dias, amarelo até 90, vermelho depois. Sem commit nenhum é amarelo. */
function tomDaIdade(dias: number | null): Tone {
  if (dias == null) return "warn";
  if (dias >= PARADO_DIAS * 3) return "bad";
  if (dias >= PARADO_DIAS) return "warn";
  return "ok";
}

/**
 * Repositório GitHub de cada projeto, **em cache**.
 *
 * O cache é a correção que importa aqui: antes a consulta inteira era refeita
 * toda vez que a aba saía de Repositórios e voltava, porque o efeito dependia
 * de `enabled`. Com uma pasta de catorze projetos isso era catorze chamadas ao
 * `gh`, uma de cada vez, só para repetir na tela a resposta que já estava nela
 * — e a tabela voltava para "consultando…" no caminho.
 *
 * Agora só os projetos ainda sem resposta entram na fila, o que já foi lido
 * continua desenhado, e reconsultar tudo é uma escolha explícita (`refresh`).
 */
function useRepos(projects: Path[], enabled: boolean) {
  const [repos, setRepos] = useState<Record<string, Repo>>({});
  const [faltam, setFaltam] = useState(0);
  const cache = useRef<Record<string, Repo>>({});
  const [rev, setRev] = useState(0);
  const key = projects.join("|");

  useEffect(() => {
    if (!enabled) return;
    const pendentes = projects.filter((p) => !(p in cache.current));
    if (pendentes.length === 0) {
      setFaltam(0);
      return;
    }
    let alive = true;
    setFaltam(pendentes.length);
    (async () => {
      /*
       * Quatro de cada vez.
       *
       * Era uma de cada vez, com a justificativa de que "várias em paralelo
       * travam a rede". A justificativa valia quando cada projeto custava duas
       * chamadas ao `gh` e todos os projetos eram consultados; hoje o lado
       * Rust descarta sem rede quem não tem remoto do GitHub e só pede a lista
       * de PRs de quem tem PR aberto, então a fila ficou curta o bastante para
       * quatro frentes não afogarem nada. Quatro e não "todos": catorze
       * processos `gh` ao mesmo tempo é o que trava de verdade.
       */
      const fila = [...pendentes];
      const trabalhar = async () => {
        for (;;) {
          const p = fila.shift();
          if (p == null || !alive) return;
          const r = await connectionsRepo(p).catch((e) => errorMessage(e));
          if (!alive) return;
          cache.current = { ...cache.current, [p]: r };
          setRepos(cache.current);
          setFaltam((n) => n - 1);
        }
      };
      await Promise.all(Array.from({ length: Math.min(4, fila.length) }, trabalhar));
    })();
    return () => {
      alive = false;
    };
    // `repos` de fora de propósito: ele muda a cada resposta, e entrar aqui
    // cancelaria a própria fila no meio.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, enabled, rev]);

  const refresh = useCallback(() => {
    cache.current = {};
    setRepos({});
    setRev((n) => n + 1);
  }, []);

  return { repos, faltam, refresh };
}

/**
 * Login das CLIs.
 *
 * Reconsultar **não** apaga a lista que já está na tela: o estado anterior fica
 * desenhado enquanto a nova resposta não chega. Piscar para vazio e voltar é a
 * tela dizendo que perdeu a informação quando ela só está sendo reconferida.
 */
function useConnections() {
  const [list, setList] = useState<Connection[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [consultando, setConsultando] = useState(true);
  const refresh = useCallback(() => {
    setConsultando(true);
    setError(null);
    connectionsStatus().then(
      (l) => (setList(l), setConsultando(false)),
      (e) => (setError(errorMessage(e)), setConsultando(false)),
    );
  }, []);
  useEffect(refresh, [refresh]);
  return { list, error, consultando, refresh };
}

/**
 * O estado de uma conexão, nomeado.
 *
 * Era uma frase montada com ifs aninhados, e por isso "não instalada" e "não
 * conectada" saíam parecidas na tela sendo problemas **diferentes**: uma se
 * resolve instalando um programa, a outra num terminal, em dez segundos. Com
 * os estados separados cada um pode ter a sua ação — e deixa de existir o
 * "Fazer login" que não aparece porque o programa não está lá, sem dizer isso.
 */
type ConnState = "conectada" | "desconectada" | "ausente" | "indefinida";

function connState(c: Connection): ConnState {
  if (!c.installed) return "ausente";
  if (c.error) return "indefinida";
  return c.logged_in ? "conectada" : "desconectada";
}

const CONN_TONE: Record<ConnState, Tone | undefined> = {
  conectada: "ok",
  desconectada: "warn",
  ausente: undefined,
  indefinida: "bad",
};

const CONN_LABEL: Record<ConnState, string> = {
  conectada: "conectada",
  desconectada: "instalada, sem login",
  ausente: "não instalada",
  indefinida: "não deu para verificar",
};

/**
 * Onde instalar cada CLI, e o que o Argus usa dela.
 *
 * O "para quê" não é enfeite: sem ele a tela pede quatro logins sem dizer o
 * que cada um destrava, e a resposta honesta para três deles hoje é "nada
 * ainda" — só o `gh` é lido em algum lugar da interface.
 */
const CONN_INFO: Record<string, { instalar: string; usa: string }> = {
  gh: {
    instalar: "winget install GitHub.cli",
    usa: "Repositório, branch padrão e PRs abertos das abas Repositórios e Pull requests.",
  },
  gcloud: {
    instalar: "https://cloud.google.com/sdk/docs/install",
    usa: "Ainda nada na interface: o Argus só confere o login.",
  },
  firebase: {
    instalar: "npm i -g firebase-tools",
    usa: "Ainda nada na interface: o Argus só confere o login.",
  },
  vercel: {
    instalar: "npm i -g vercel",
    usa: "Ainda nada na interface: o Argus só confere o login.",
  },
};

/** Cartão de um serviço: estado, conta, o que o Argus usa e a saída dali. */
function ConnCard({ c }: { c: Connection }) {
  const st = connState(c);
  const info = CONN_INFO[c.id];
  return (
    <div className="gt-conn-card">
      <div className="gt-conn-head">
        <StatusDot tone={CONN_TONE[st]} />
        <b className="gt-grow">{c.label}</b>
        <Chip tone={CONN_TONE[st]}>{CONN_LABEL[st]}</Chip>
      </div>
      <div className="gt-conn-acc">
        {st === "conectada" ? (
          c.account ? (
            <>
              como <span className="ui-mono">{c.account}</span>
            </>
          ) : (
            "login ativo (a CLI não informa a conta)"
          )
        ) : st === "indefinida" ? (
          <span className="gt-err-in">{c.error}</span>
        ) : st === "ausente" ? (
          <>
            instale com <span className="ui-mono">{info?.instalar ?? c.id}</span>
          </>
        ) : (
          "a CLI está na máquina; falta o login dela"
        )}
      </div>
      {info && <div className="ui-mut ui-sm">{info.usa}</div>}
      <div className="gt-conn-foot">
        {st === "desconectada" && (
          <Btn small onClick={() => useWorkbench.getState().openTerminal({ title: `login ${c.id}`, command: c.login })}>
            Fazer login
          </Btn>
        )}
        {st === "conectada" && (
          <Btn
            small
            variant="ghost"
            title="Abre a CLI no terminal embutido para trocar de conta ou sair"
            onClick={() => useWorkbench.getState().openTerminal({ title: `login ${c.id}`, command: c.login })}
          >
            Trocar de conta
          </Btn>
        )}
        {st === "ausente" && info?.instalar.startsWith("http") && (
          <Btn small variant="ghost" onClick={() => void api.systemOpenUrl(info.instalar)}>
            Abrir a página de instalação
          </Btn>
        )}
        {st === "indefinida" && (
          <Btn
            small
            variant="ghost"
            onClick={() => useWorkbench.getState().openTerminal({ title: c.id, command: c.login })}
            title="Roda o comando no terminal embutido para ver o erro inteiro"
          >
            Ver no terminal
          </Btn>
        )}
      </div>
    </div>
  );
}

export default function GitArea() {
  const projects = useApp((s) => s.projects);
  const statuses = useApp((s) => s.statuses);
  const { taskId, project } = useActiveContext();
  const [tab, setTab] = useState<GitTab>(taskId != null ? "changes" : "repos");
  const [selPr, setSelPr] = useState<string | null>(null);
  // showChanges() (comando /diff, barra de status, "Revisar" do inspetor) sempre cai na revisão.
  const diffRev = useLayout((s) => s.diffRev);
  useEffect(() => {
    if (diffRev > 0) setTab("changes");
  }, [diffRev]);
  const conns = useConnections();
  const gitProjects = useMemo(() => projects.map((p) => p.path).filter((p) => statuses[p] != null), [projects, statuses]);
  const { repos, faltam, refresh } = useRepos(gitProjects, tab === "prs" || tab === "repos");
  const { files } = useSessionDiff(taskId);

  const gh = conns.list?.find((c) => c.id === "gh");
  const prs: PrRow[] = useMemo(
    () =>
      gitProjects.flatMap((p) => {
        const r = repos[p];
        return r && typeof r === "object"
          ? r.pull_requests.map((pr) => ({ key: `${r.name_with_owner}#${pr.number}`, project: p, repo: r, number: pr.number, title: pr.title }))
          : [];
      }),
    [gitProjects, repos],
  );
  const loading = faltam > 0;
  const ghRepos = gitProjects.filter((p) => repos[p] && typeof repos[p] === "object").length;
  const pr = prs.find((r) => r.key === selPr) ?? null;
  const changesCount = taskId != null ? files.length : (project ? statuses[project]?.changed_files.length : 0) ?? 0;

  /*
   * "Agora" recalculado só quando os dados mudam, não a cada render: a idade
   * em dias não precisa de precisão de milissegundo, e um Date.now() solto no
   * corpo faria a ordenação da tabela mudar de identidade sem motivo.
   */
  const agora = useMemo(() => Date.now(), [gitProjects, statuses]);
  const inatividade = useMemo<IdleRow[]>(
    () =>
      gitProjects
        .map((p) => {
          const c = statuses[p]?.last_commit ?? null;
          return { path: p, commit: c, dias: c ? Math.floor((agora - c.time * 1000) / DIA_MS) : null };
        })
        // Mais parado primeiro; "sem commit nenhum" encabeça a lista.
        .sort((a, b) => (b.dias ?? Number.MAX_SAFE_INTEGER) - (a.dias ?? Number.MAX_SAFE_INTEGER)),
    [gitProjects, statuses, agora],
  );
  const parados = useMemo(() => inatividade.filter((r) => r.dias == null || r.dias >= PARADO_DIAS), [inatividade]);

  /** Branch atual + remoto, usado na coluna de Repositórios. */
  const branchCell = (p: Path) => {
    const s = statuses[p];
    const r = repos[p];
    const padrao = r && typeof r === "object" ? r.default_branch : null;
    const fora = padrao != null && s?.branch != null && s.branch !== padrao;
    return (
      <span className="ui-mono" title={padrao ? `branch padrão do repositório: ${padrao}` : undefined}>
        {s?.branch ?? "HEAD destacado"}
        {fora && <span className="ui-mut"> ≠ {padrao}</span>}
      </span>
    );
  };

  const prCols: Column<PrRow>[] = [
    { key: "pr", header: "PR", render: (r) => `#${r.number} ${r.title}` },
    { key: "repo", header: "Repositório", render: (r) => r.repo.name_with_owner.split("/").pop() },
    { key: "branch", header: "Branch", render: () => <span className="ui-mut" title={NO_DATA}>—</span> },
    { key: "checks", header: "Checks", render: () => <Chip title={NO_DATA}>—</Chip> },
    { key: "rev", header: "Revisão", render: () => <Chip title={NO_DATA}>—</Chip> },
    { key: "upd", header: "Atualizado", render: () => <span className="ui-mut" title={NO_DATA}>—</span> },
  ];

  /** Repositórios: a antiga tabela de repos com as colunas que eram de "Branches locais". */
  const repoCols: Column<Path>[] = [
    { key: "name", header: "Projeto", render: (p) => baseName(p) },
    {
      key: "gh",
      header: "GitHub",
      render: (p) => {
        const r = repos[p];
        return r === undefined ? (
          <span className="ui-mut">consultando…</span>
        ) : r === null ? (
          <span className="ui-mut">não é GitHub</span>
        ) : typeof r === "string" ? (
          <Chip tone="bad" title={r}>erro</Chip>
        ) : (
          r.name_with_owner
        );
      },
    },
    { key: "branch", header: "Branch", render: branchCell },
    {
      key: "sync",
      header: "Remoto",
      render: (p) => {
        const s = statuses[p];
        if (!s) return "—";
        if (!s.ahead && !s.behind) return <Chip tone="ok">em dia</Chip>;
        return (
          <span className="gt-chips">
            {s.ahead > 0 && <Chip tone="info">{s.ahead} à frente</Chip>}
            {s.behind > 0 && <Chip tone="warn">{s.behind} atrás</Chip>}
          </span>
        );
      },
    },
    { key: "chg", header: "Alterados", right: true, render: (p) => statuses[p]?.changed_files.length ?? 0 },
    {
      key: "prs",
      header: "PRs",
      right: true,
      render: (p) => {
        const r = repos[p];
        return r && typeof r === "object" ? r.pull_requests.length : "—";
      },
    },
    {
      key: "when",
      header: "Última alteração",
      right: true,
      render: (p) => {
        const c = statuses[p]?.last_commit;
        if (!c) return <span className="ui-mut">sem commit</span>;
        const dias = Math.floor((agora - c.time * 1000) / DIA_MS);
        return (
          <span className={dias >= PARADO_DIAS ? "ui-mut" : undefined} title={`${dataHora(c.time)} · ${c.message.split("\n")[0]}`}>
            {haQuanto(dias)}
          </span>
        );
      },
    },
    {
      key: "open",
      header: "",
      right: true,
      render: (p) => {
        const r = repos[p];
        return r && typeof r === "object" ? (
          <Btn variant="ghost" small onClick={(e) => (e.stopPropagation(), void api.systemOpenUrl(r.url))}>Abrir</Btn>
        ) : null;
      },
    },
  ];

  const idleCols: Column<IdleRow>[] = [
    { key: "name", header: "Projeto", render: (r) => baseName(r.path) },
    {
      key: "idade",
      // "Ociosidade" e não "Parado há": a coluna também mostra "hoje", e
      // "Parado há: hoje" seria a tabela se contradizendo.
      header: "Ociosidade",
      render: (r) => <Chip tone={tomDaIdade(r.dias)}>{r.dias == null ? "sem commit" : haQuanto(r.dias)}</Chip>,
    },
    { key: "data", header: "Última alteração", render: (r) => <span className="ui-mut">{r.commit ? dataHora(r.commit.time) : "—"}</span> },
    { key: "msg", header: "Último commit", render: (r) => <span className="ellipsis gt-last">{r.commit?.message.split("\n")[0] ?? "—"}</span> },
    { key: "autor", header: "Autor", render: (r) => <span className="ui-mut">{r.commit?.author ?? "—"}</span> },
    { key: "branch", header: "Branch", render: (r) => <span className="ui-mono">{statuses[r.path]?.branch ?? "HEAD destacado"}</span> },
    {
      key: "pend",
      header: "Não commitado",
      right: true,
      render: (r) => {
        const n = statuses[r.path]?.changed_files.length ?? 0;
        // Parado há meses *com* alteração solta na pasta é o caso que merece o olho.
        return n === 0 ? <span className="ui-mut">—</span> : <Chip tone="warn">{n}</Chip>;
      },
    },
  ];

  const askAgent = (r: PrRow) => {
    const text = `Resolva os comentários de revisão do PR #${r.number} (${r.title}) em ${r.repo.url}/pull/${r.number}. Use \`gh pr view ${r.number} --comments\` para ler a revisão.`;
    void navigator.clipboard?.writeText(text).catch(() => {});
    useWorkbench.getState().openNewChat(r.project);
  };

  /*
   * Sem projeto com git, as abas estão vazias **pelo mesmo motivo** — então o
   * motivo é dito uma vez, no lugar delas, em vez de quatro vezes. E com a
   * saída junto: antes a tela diagnosticava e parava, com "Abrir pasta raiz" a
   * uma tela de distância. Conexões fica de fora: o login das CLIs não depende
   * de ter pasta aberta, e é justamente onde se conserta a coluna GitHub.
   */
  const semGit = gitProjects.length === 0 && tab !== "changes" && tab !== "conns";

  const sub = [
    `${gitProjects.length} repositório${gitProjects.length === 1 ? "" : "s"}`,
    prs.length ? `${prs.length} PR${prs.length === 1 ? "" : "s"} aberto${prs.length === 1 ? "" : "s"}` : "",
    parados.length ? `${parados.length} parado${parados.length === 1 ? "" : "s"}` : "",
  ]
    .filter(Boolean)
    .join(" · ");

  return (
    <div className="ui-area">
      <div className="ui-area-main gt-area">
        {tab !== "changes" && <AreaHeader title="Git" sub={semGit ? "nenhum repositório" : sub} />}
        <div className="gt-top">
          <Tabs label="Seções do Git" className="gt-tabs">
            <Tab on={tab === "repos"} onClick={() => setTab("repos")} count={gitProjects.length}>Repositórios</Tab>
            <Tab on={tab === "prs"} onClick={() => setTab("prs")} count={loading ? undefined : prs.length}>Pull requests</Tab>
            <Tab on={tab === "idle"} onClick={() => setTab("idle")} count={parados.length} title={`Projetos sem commit há ${PARADO_DIAS} dias ou mais`}>
              Inatividade
            </Tab>
            <Tab on={tab === "conns"} onClick={() => setTab("conns")}>Conexões</Tab>
            <Tab on={tab === "changes"} onClick={() => setTab("changes")} count={changesCount || undefined}>Alterações</Tab>
          </Tabs>
          <span className="ui-sp" />
          {(tab === "prs" || tab === "repos") && !semGit && (
            <Btn variant="ghost" small onClick={refresh} disabled={loading}>
              {loading ? `Consultando… (faltam ${faltam})` : "Atualizar"}
            </Btn>
          )}
          {tab === "conns" && (
            <Btn variant="ghost" small onClick={conns.refresh} disabled={conns.consultando}>
              {conns.consultando ? "Consultando…" : "Atualizar"}
            </Btn>
          )}
        </div>

        {tab === "changes" ? (
          <Review taskId={taskId} project={project} />
        ) : semGit ? (
          <div className="gt-body">
            <Empty
              icon={<Icon name="diff" size={20} />}
              title="Nenhum projeto com git na pasta raiz"
              action={<Btn onClick={() => void useApp.getState().pickRoot()}>Abrir pasta raiz</Btn>}
            >
              Com a pasta aberta, aqui ficam os repositórios, os pull requests, o que está parado há
              tempo demais e as alterações que o agente fez — prontas para revisar antes de virar
              commit.
            </Empty>
          </div>
        ) : (
          <div className="gt-body">
            {tab === "repos" && <DataTable columns={repoCols} rows={gitProjects} rowKey={(p) => p} filterText={(p) => p} filterLabel="Filtrar repositórios" />}

            {tab === "prs" && (
              <>
                <DataTable
                  columns={prCols}
                  rows={prs}
                  rowKey={(r) => r.key}
                  filterText={(r) => `#${r.number} ${r.title} ${r.repo.name_with_owner}`}
                  filterLabel="Filtrar PRs"
                  selected={selPr}
                  onRowClick={(r) => setSelPr(r.key)}
                  empty={
                    <Empty icon={<Icon name="diff" size={20} />} title={loading ? "Consultando o GitHub…" : "Nenhum PR aberto"}>
                      {loading
                        ? `Lendo os repositórios pela CLI do gh — faltam ${faltam}.`
                        : "Nenhum dos repositórios do GitHub tem pull request aberto agora."}
                    </Empty>
                  }
                />
                {pr && (
                  <div className="ui-card gt-action">
                    <StatusDot tone="info" />
                    <span className="gt-grow">
                      #{pr.number} {pr.title} · <span className="ui-mut">{pr.repo.name_with_owner}</span>
                    </span>
                    <Btn variant="ghost" onClick={() => void api.systemOpenUrl(`${pr.repo.url}/pull/${pr.number}`)}>Abrir no navegador</Btn>
                    <Btn onClick={() => askAgent(pr)} title="Abre uma conversa nova no projeto; o pedido vai para a área de transferência">
                      Pedir ao agente para resolver
                    </Btn>
                  </div>
                )}
              </>
            )}

            {tab === "idle" && (
              <>
                <p className="ui-mut ui-sm gt-hint">
                  Todos os repositórios, do mais parado para o mais recente. Os {PARADO_DIAS} dias são
                  a linha de corte do contador da aba; a lista mostra o resto para a comparação fazer
                  sentido.
                </p>
                <DataTable
                  columns={idleCols}
                  rows={inatividade}
                  rowKey={(r) => r.path}
                  filterText={(r) => r.path}
                  filterLabel="Filtrar repositórios"
                  empty={
                    <Empty icon={<Icon name="history" size={20} />} title="Nenhum repositório para medir">
                      A idade vem do último commit de cada projeto da pasta raiz.
                    </Empty>
                  }
                />
                {parados.length === 0 && inatividade.length > 0 && (
                  <p className="ui-mut ui-sm">
                    Nenhum projeto passou de {PARADO_DIAS} dias sem commit.
                  </p>
                )}
              </>
            )}

            {tab === "conns" && (
              <>
                <p className="ui-desc gt-hint">
                  O Argus pergunta a cada CLI se ela está na máquina e se tem login — e é só isso
                  que ele lê. Nenhuma credencial passa por aqui: o que a CLI responder com a
                  palavra "token" é descartado antes de qualquer leitura.
                </p>
                {conns.error && <p className="gt-err-in ui-sm">{conns.error}</p>}
                {conns.list === null && !conns.error && <p className="ui-mut ui-sm">Consultando as CLIs…</p>}
                <div className="gt-conn-grid">
                  {conns.list?.map((c) => (
                    <ConnCard key={c.id} c={c} />
                  ))}
                </div>
                {/*
                  * Login direto (OAuth) ainda não existe, e dizer isso aqui é melhor do que
                  * deixar o usuário procurar o botão. A regra que impedia mudou em 30/11
                  * (ver "Cofre de credenciais" no PROXIMOS_PASSOS.md); o que falta agora é o
                  * cofre, não a permissão.
                  */}
                <div className="ui-card">
                  <div className="ui-card-h">Entrar com Google ou GitHub</div>
                  <p className="ui-desc">
                    Ainda não dá. Até 30/11 a regra do projeto proibia o Argus de guardar
                    credencial, e por isso toda conexão passa por uma CLI que faz o próprio login.
                    A regra mudou: o caminho agora é o cofre (chave no keyring do Windows, o
                    agente nunca vê o segredo), e com ele entram o OAuth do Google e do GitHub —
                    e os serviços que não têm CLI nenhuma, por MCP.
                  </p>
                  <p className="ui-mut ui-sm">Desenho e ordem em PROXIMOS_PASSOS.md › Cofre de credenciais.</p>
                </div>
              </>
            )}
          </div>
        )}

        {tab !== "changes" && (
          <AreaStatus>
            <StatusDot tone={gh?.logged_in ? "ok" : gh ? "warn" : undefined} />
            <span>{!gh ? "GitHub: verificando…" : gh.logged_in ? `GitHub conectado${gh.account ? ` · ${gh.account}` : ""}` : gh.installed ? "GitHub não conectado" : "CLI gh não instalada"}</span>
            <span className="ui-sp" />
            {parados.length > 0 && <span>{parados.length} parado{parados.length === 1 ? "" : "s"} há {PARADO_DIAS}+ dias</span>}
            <span>{ghRepos} de {gitProjects.length} repositórios no GitHub</span>
          </AreaStatus>
        )}
      </div>
    </div>
  );
}
