/**
 * Prévia do frontend do projeto ativo: o servidor de dev dentro do inspetor.
 *
 * "Ver o agente moldando o frontend ao vivo" aqui não tem protocolo novo — é o
 * HMR do próprio projeto do usuário dentro de um `iframe`. O Argus só descobre
 * o comando (`runs.rs`) e embute a porta que já responde (`procs.rs`), como a
 * aba Dispositivos faz com o Screen-Mirror. A legenda diz isso com todas as
 * letras: o app é dele, servido pelo servidor de dev dele.
 *
 * Limite honesto: `iframe` de outra origem não deixa ler o DOM. Selecionar um
 * componente aqui (o modo "apontar") exige um plugin Vite de desenvolvimento
 * injetado no projeto, que ainda não existe — por isso o aviso no rodapé.
 */
import { useEffect, useState } from "react";
import { api, baseName, errorMessage, type Path } from "@/api";
import { Icon } from "@/shell/icons";
import { ensureRunsSync, preferredServer, serverOf, startCommand, useRuns } from "@/views/builds/runs";
import "./preview.css";

/** Ação curta com erro mostrado no próprio painel (não no aviso global). */
async function act(fn: () => Promise<void>, setError: (m: string | null) => void): Promise<void> {
  try {
    await fn();
    setError(null);
  } catch (e) {
    setError(errorMessage(e));
  }
}

export default function PreviewPanel({ project }: { project: Path | null }) {
  useEffect(ensureRunsSync, []);
  const run = useRuns((s) => (project ? serverOf(s.runs, project) : undefined));
  const cmd = useRuns((s) => (project ? preferredServer(s, project) : undefined));
  // Recarregar o iframe sem reiniciar o servidor.
  const [frame, setFrame] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!project) {
    return (
      <div className="pv-empty">
        <h2>Nenhum projeto ativo</h2>
        <p>Abra uma conversa ou escolha um projeto na barra à esquerda para ver o frontend dele aqui.</p>
      </div>
    );
  }

  const start = () => {
    if (!cmd) return;
    setBusy(true);
    void act(() => startCommand(project, cmd.id), setError).finally(() => setBusy(false));
  };
  const stop = () => {
    if (!run) return;
    setBusy(true);
    void act(() => api.runsStop(run.id), setError).finally(() => setBusy(false));
  };

  // Servidor no ar com endereço: o `iframe` é o próprio app do usuário.
  if (run?.url) {
    return (
      <div className="pv">
        <div className="pv-bar">
          <span className="pv-state">
            <b>{baseName(project)}</b> em <b>:{run.port}</b>
          </span>
          <div className="pv-actions">
            <button title="Recarregar a prévia" onClick={() => setFrame((n) => n + 1)}>
              <Icon name="refresh" size={14} />
            </button>
            <button title="Abrir no navegador" onClick={() => void act(() => api.systemOpenUrl(run.url as string), setError)}>
              <Icon name="globe" size={14} />
            </button>
            <button title="Parar o servidor de dev" disabled={busy} onClick={stop}>
              <Icon name="stop" size={14} />
            </button>
          </div>
        </div>
        <iframe
          key={frame}
          className="pv-frame"
          src={run.url}
          title={`Prévia de ${baseName(project)}`}
          allow="clipboard-read; clipboard-write; fullscreen"
        />
        {error && <div className="err small" role="alert">{error}</div>}
        <p className="pv-note">
          É o seu app, servido pelo seu próprio servidor de dev. O HMR repinta sozinho quando o agente salva um arquivo.
          Selecionar componentes aqui ainda não funciona: o <code>iframe</code> é de outra origem e não deixa ler o DOM.
        </p>
      </div>
    );
  }

  // Servidor subindo: a porta ainda não respondeu.
  if (run) {
    return (
      <div className="pv-empty">
        <h2>Subindo o servidor de dev</h2>
        <p>
          {run.label}
          {run.port != null ? ` — aguardando a porta ${run.port} responder.` : " — aguardando a porta responder."}
        </p>
        <div className="pv-actions">
          <button disabled={busy} onClick={stop}>
            <Icon name="stop" size={14} /> Parar
          </button>
        </div>
        {error && <div className="err small" role="alert">{error}</div>}
      </div>
    );
  }

  // Nada no ar: explica o que a aba é e oferece o botão quando há comando.
  return (
    <div className="pv-empty">
      <h2>Prévia do projeto</h2>
      <p>
        O Argus embute o servidor de dev de <b>{baseName(project)}</b> aqui. Com o servidor no ar, cada arquivo que o agente
        salva repinta esta região pelo HMR do próprio projeto.
      </p>
      {cmd ? (
        <p>
          Servidor detectado: <code>{cmd.label}</code>
          {cmd.port != null ? ` (porta ${cmd.port})` : ""}.
        </p>
      ) : (
        <p>Nenhum servidor de dev detectado neste projeto. Ele sai do script <code>dev</code> do package.json.</p>
      )}
      <div className="pv-actions">
        {cmd && (
          <button className="primary" disabled={busy} onClick={start}>
            <Icon name="play" size={14} /> Iniciar {cmd.label}
          </button>
        )}
      </div>
      {error && <div className="err small" role="alert">{error}</div>}
    </div>
  );
}
