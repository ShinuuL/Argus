/**
 * Trabalho em segundo plano: o da conversa em foco e o do próprio Argus.
 *
 * O que esta tela existe para mostrar é a diferença que o núcleo toma o
 * cuidado de guardar e que um `status` só apagava:
 *
 * - **"Sem resposta" não é "falhou".** `unknown` é o Argus dizendo que perdeu
 *   de vista — processo que sumiu sem código de saída, app fechado com o
 *   trabalho andando, host descartado. Cair em "falhou" seria afirmar o que
 *   ninguém viu, e é justamente o que a regra 9 proíbe.
 * - **O turno pode acabar com trabalho vivo.** Por isso a lista separa o que
 *   ainda anda do que já parou, em vez de ordenar tudo por hora.
 * - **"Esperando filho" e "esperando permissão" são andamento**, não fim.
 *
 * A árvore vem do `root_task_id`: o turno é a raiz, os subagentes penduram
 * nele, e o que o Argus disparou sozinho (servidor, rotina, build) não tem
 * conversa e é agrupado pelo projeto.
 */
import { useEffect, useMemo, useState } from "react";
import { api, type BackgroundKind, type BackgroundOrigin, type BackgroundTask, type BackgroundTaskState, type TaskId, type TaskPanel } from "@/api";
import { Card, Chip, StatusDot, type Tone } from "@/ui";

const RECARGA_MS = 2000;

export const ESTADO: Record<BackgroundTaskState, { txt: string; tone: Tone }> = {
  created: { txt: "Criado", tone: "info" },
  starting: { txt: "Começando", tone: "info" },
  running: { txt: "Rodando", tone: "info" },
  waiting_permission: { txt: "Esperando permissão", tone: "warn" },
  waiting_child_process: { txt: "Esperando processo filho", tone: "warn" },
  completion_notified: { txt: "Resultado avisado", tone: "ok" },
  succeeded: { txt: "Concluído", tone: "ok" },
  failed: { txt: "Falhou", tone: "bad" },
  cancel_requested: { txt: "Cancelando", tone: "warn" },
  cancelled: { txt: "Cancelado", tone: "info" },
  interrupted: { txt: "Interrompido", tone: "warn" },
  // Deliberadamente não é "bad": ninguém viu falhar. É um aviso de que o
  // Argus perdeu de vista, não um veredito.
  unknown: { txt: "Sem resposta", tone: "warn" },
};

export const TIPO: Record<BackgroundKind, string> = {
  agent_turn: "Turno",
  subagent: "Subagente",
  shell: "Comando",
  server: "Servidor",
  schedule: "Rotina",
  sync: "Sincronização",
  other: "Outro",
};

export const ORIGEM: Record<BackgroundOrigin, string> = {
  argus: "Argus",
  agent: "Agente",
  autowork: "Auto-work",
  schedule: "Rotina",
  remote: "Remoto",
  mobile: "Celular",
  external: "Externo",
};

export function duracao(t: BackgroundTask, agora: number): string {
  const ini = t.started_at ?? t.created_at;
  const fim = t.finished_at ?? agora;
  const s = Math.max(0, fim - ini);
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)} min`;
  return `${Math.floor(s / 3600)} h ${Math.floor((s % 3600) / 60)} min`;
}

export function nomeProjeto(p: string | null): string {
  if (!p) return "Sem projeto";
  const partes = p.replace(/[\\/]+$/, "").split(/[\\/]/);
  return partes[partes.length - 1] || p;
}

/** Ordena a árvore: raiz primeiro, filhos logo abaixo, cada nível por hora. */
export function emArvore(tarefas: BackgroundTask[]): { t: BackgroundTask; nivel: number }[] {
  const porPai = new Map<string | null, BackgroundTask[]>();
  const ids = new Set(tarefas.map((t) => t.id));
  for (const t of tarefas) {
    // Pai que não está na lista (foi limpo do histórico) vira raiz: melhor uma
    // raiz a mais do que uma linha que some.
    const pai = t.parent_task_id && ids.has(t.parent_task_id) ? t.parent_task_id : null;
    const v = porPai.get(pai) ?? [];
    v.push(t);
    porPai.set(pai, v);
  }
  const out: { t: BackgroundTask; nivel: number }[] = [];
  const visitar = (pai: string | null, nivel: number) => {
    const filhos = (porPai.get(pai) ?? []).slice().sort((a, b) => a.created_at - b.created_at);
    for (const t of filhos) {
      out.push({ t, nivel });
      if (nivel < 6) visitar(t.id, nivel + 1);
    }
  };
  visitar(null, 0);
  return out;
}

/** Os estados que ainda contam como trabalho em andamento. */
export const ATIVOS = new Set<BackgroundTaskState>([
  "created",
  "starting",
  "running",
  "waiting_permission",
  "waiting_child_process",
  "cancel_requested",
]);

function Linha({ t, nivel, agora }: { t: BackgroundTask; nivel: number; agora: number }) {
  const e = ESTADO[t.status];
  const ativo = ATIVOS.has(t.status);
  return (
    <div className="sp-linha" style={{ paddingLeft: `calc(${nivel} * var(--space-3))` }}>
      <StatusDot tone={e.tone} title={ativo ? "em andamento" : e.txt} />
      <span className="sp-tipo">{TIPO[t.kind]}</span>
      <span className="sp-resumo ellipsis" title={t.summary || t.id}>
        {t.summary || t.id}
      </span>
      {t.origin !== "agent" && t.origin !== "argus" ? <Chip>{ORIGEM[t.origin]}</Chip> : null}
      {t.solto ? <Chip title="Solto em segundo plano: o fim pode chegar num turno seguinte">solto</Chip> : null}
      <span className="sp-estado">{e.txt}</span>
      {t.motivo ? (
        <span className="sp-motivo ellipsis" title={t.motivo}>
          {t.motivo}
        </span>
      ) : null}
      <span className="sp-dur">{duracao(t, agora)}</span>
    </div>
  );
}

export default function SegundoPlano({ taskId }: { taskId: TaskId }) {
  const [painel, setPainel] = useState<TaskPanel | null>(null);
  const [avulsas, setAvulsas] = useState<BackgroundTask[]>([]);
  const [agora, setAgora] = useState(() => Math.floor(Date.now() / 1000));

  useEffect(() => {
    let vivo = true;
    const ler = () => {
      setAgora(Math.floor(Date.now() / 1000));
      void api.taskPanel(taskId).then((p) => vivo && setPainel(p), () => undefined);
      void api.backgroundTasks().then((v) => vivo && setAvulsas(v), () => undefined);
    };
    ler();
    const t = setInterval(ler, RECARGA_MS);
    return () => {
      vivo = false;
      clearInterval(t);
    };
  }, [taskId]);

  const daConversa = useMemo(() => emArvore(painel?.tarefas ?? []), [painel]);
  const porProjeto = useMemo(() => {
    const m = new Map<string, BackgroundTask[]>();
    for (const t of avulsas) {
      const k = nomeProjeto(t.project);
      const v = m.get(k) ?? [];
      v.push(t);
      m.set(k, v);
    }
    // Ativo primeiro dentro de cada projeto; depois, o mais recente.
    for (const v of m.values()) v.sort((a, b) => b.updated_at - a.updated_at);
    return [...m.entries()].sort((a, b) => a[0].localeCompare(b[0], "pt-BR"));
  }, [avulsas]);

  return (
    <div className="sp">
      <Card title={<span className="sp-ct">Desta conversa{painel ? <em className="sp-sub">turno {painel.turno} · processo {painel.host}</em> : null}</span>}>
        {daConversa.length === 0 ? (
          <p className="ui-empty">Nada em segundo plano nesta conversa.</p>
        ) : (
          daConversa.map(({ t, nivel }) => <Linha key={t.id} t={t} nivel={nivel} agora={agora} />)
        )}
      </Card>

      <Card title={<span className="sp-ct">Do Argus<em className="sp-sub">servidor, rotina, build e sincronização</em></span>}>
        {porProjeto.length === 0 ? (
          <p className="ui-empty">Nada rodando fora das conversas.</p>
        ) : (
          porProjeto.map(([projeto, lista]) => (
            <div key={projeto} className="sp-grupo">
              <div className="sp-grupo-nome">{projeto}</div>
              {lista.map((t) => (
                <Linha key={t.id} t={t} nivel={0} agora={agora} />
              ))}
            </div>
          ))
        )}
      </Card>
    </div>
  );
}
