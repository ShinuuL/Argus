/**
 * Aba Issues: os projetos da sua conta que têm issue aberta, cada um com as suas, e de cada
 * issue uma conversa em cópia isolada. O PR sai depois, pela revisão (aba
 * Alterações).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { api, baseName, errorMessage, type Path } from "@/api";
import { useApp, useWorkbench } from "@/store";
import { githubIssues, type Issue } from "@/views/connections/api";
import { Btn, Empty } from "@/ui";
import { Icon } from "@/shell/icons";
import { useProviders } from "@/views/agents";

/** Teto de `gh issue list` no core. */
const TETO = 20;
/** Consultas ao `gh` ao mesmo tempo, como na lista de repositórios. */
const FRENTES = 4;

/**
 * Issues abertas de cada projeto. A lista de projetos cresce enquanto o GitHub
 * responde, então cada um entra numa fila e é consultado uma vez só.
 * Texto no lugar da lista é a mensagem de erro daquele projeto.
 */
export function useIssues(projects: Path[], enabled: boolean, reposPendentes: number) {
  const [porProjeto, setPorProjeto] = useState<Record<string, Issue[] | string>>({});
  const fila = useRef<Path[]>([]);
  const pedidos = useRef(new Set<Path>());
  const frentes = useRef(0);
  const geracao = useRef(0);
  const [rev, setRev] = useState(0);
  const key = projects.join("|");

  const puxar = useCallback(() => {
    while (frentes.current < FRENTES && fila.current.length > 0) {
      const p = fila.current.shift() as Path;
      const g = geracao.current;
      frentes.current += 1;
      void githubIssues(p)
        .catch((e) => errorMessage(e))
        .then((r) => {
          if (g !== geracao.current) return;
          frentes.current -= 1;
          setPorProjeto((antes) => ({ ...antes, [p]: r }));
          puxar();
        });
    }
  }, []);

  useEffect(() => {
    if (!enabled) return;
    for (const p of projects) {
      if (pedidos.current.has(p)) continue;
      pedidos.current.add(p);
      fila.current.push(p);
    }
    puxar();
    // `projects` é um array novo a cada render; `key` diz quando mudou.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, enabled, rev, puxar]);

  const refresh = useCallback(() => {
    geracao.current += 1;
    frentes.current = 0;
    fila.current = [];
    pedidos.current = new Set();
    setPorProjeto({});
    setRev((n) => n + 1);
  }, []);

  const faltam = projects.filter((p) => porProjeto[p] === undefined).length;
  const completo = reposPendentes === 0 && faltam === 0 && projects.length > 0;
  const total = completo
    ? projects.reduce((n, p) => {
        const r = porProjeto[p];
        return n + (Array.isArray(r) ? r.length : 0);
      }, 0)
    : undefined;

  return { projects, porProjeto, faltam, total, refresh };
}

interface Props {
  issues: ReturnType<typeof useIssues>;
  /** A lista de repositórios do GitHub ainda está chegando. */
  consultando: boolean;
  /** Projetos cujo repositório o `gh` não conseguiu ler. */
  semResposta: Path[];
}

export function AbaIssues({ issues, consultando, semResposta }: Props) {
  const { projects, porProjeto, faltam, refresh } = issues;
  const providers = useProviders();
  const [error, setError] = useState<string | null>(null);
  const [abrindo, setAbrindo] = useState<string | null>(null);

  const abrir = async (project: Path, issue: Issue) => {
    const provider = (providers.find((p) => p.id === "claude") ?? providers[0])?.id;
    if (!provider) return setError("Nenhum agente disponível.");
    const ok = await api
      .systemConfirm(
        "Conversa a partir da issue",
        `Abrir uma conversa em cópia isolada de ${baseName(project)} para a issue #${issue.number}? O texto da issue é enviado ao agente.`,
      )
      .catch(() => false);
    if (!ok) return;
    setAbrindo(issue.url);
    try {
      const id = await api.taskCreate(project, provider, issue.pedido, { mode: "Isolated" });
      await useApp.getState().refreshTasks();
      useWorkbench.getState().openSession(id);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setAbrindo(null);
    }
  };

  if (projects.length === 0 && semResposta.length === 0)
    return (
      <Empty icon={<Icon name="diff" size={20} />} title={consultando ? "Consultando o GitHub…" : "Nenhum repositório seu no GitHub"}>
        As issues aparecem para os projetos da pasta raiz cujo repositório no GitHub a conta da CLI gh administra.
      </Empty>
    );

  const comIssues = projects.flatMap((p) => {
    const r = porProjeto[p];
    return Array.isArray(r) && r.length > 0 ? [{ project: p, lista: r }] : [];
  });
  const falhas = [
    ...semResposta.map((p) => ({ project: p, motivo: "o GitHub não respondeu" })),
    ...projects.flatMap((p) => {
      const r = porProjeto[p];
      return typeof r === "string" ? [{ project: p, motivo: r }] : [];
    }),
  ];
  const pendente = consultando || faltam > 0;

  return (
    <div className="gt-issues">
      <div className="gt-issues-top">
        <span className="ui-mut ui-sm">
          {pendente
            ? faltam > 0
              ? `Consultando ${faltam} de ${projects.length} repositórios…`
              : "Consultando o GitHub…"
            : `${comIssues.length} de ${projects.length} repositórios com issue aberta`}
        </span>
        <span className="ui-sp" />
        <Btn variant="ghost" small disabled={pendente} onClick={refresh}>Atualizar</Btn>
      </div>
      {error && <p className="gt-err-in ui-sm" role="alert">{error}</p>}
      {falhas.map((f) => (
        <p key={f.project} className="gt-err-in ui-sm" role="alert">{baseName(f.project)}: {f.motivo}</p>
      ))}
      {!pendente && comIssues.length === 0 && falhas.length === 0 && (
        <p className="ui-mut ui-sm">Nenhuma issue aberta nos repositórios consultados.</p>
      )}
      {comIssues.map(({ project, lista }) => (
        <section key={project} className="gt-issues" aria-label={baseName(project)}>
          <h3>
            {baseName(project)} <span className="ui-mut">{lista.length >= TETO ? `${TETO} ou mais` : lista.length}</span>
          </h3>
          {lista.map((i) => (
            <div key={i.url} className="ui-card gt-action">
              <span className="gt-grow">#{i.number} {i.title}</span>
              <Btn variant="ghost" small onClick={() => void api.systemOpenUrl(i.url)}>Abrir no navegador</Btn>
              <Btn small disabled={abrindo !== null} onClick={() => void abrir(project, i)}>
                {abrindo === i.url ? "Abrindo…" : "Resolver em conversa isolada"}
              </Btn>
            </div>
          ))}
        </section>
      ))}
    </div>
  );
}
