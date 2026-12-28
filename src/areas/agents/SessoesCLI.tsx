/**
 * Sessões da CLI do Claude (`claude agents --json --all`), inclusive as abertas
 * fora do Argus. Consulta local a cada 10 s só com a janela visível.
 *
 * Sessão em segundo plano aceita attach (abre terminal), logs, stop (com
 * confirmação) e respawn. Sessão interativa de outro terminal é só leitura.
 */
import { useState } from "react";
import { api, baseName } from "@/api";
import { ehExterna, estadoSessaoCli, projetoDaSessao, useCliSessions } from "@/store/cliSessions";
import { useApp } from "@/store";
import { useWorkbench } from "@/store/workbench";
import { Btn, Card, Chip, Empty } from "@/ui";

export default function SessoesCLI({ compacto = false }: { compacto?: boolean }) {
  const sessions = useCliSessions((s) => s.sessions);
  const carregando = useCliSessions((s) => s.carregando);
  const erro = useCliSessions((s) => s.erro);
  const refresh = useCliSessions((s) => s.refresh);
  const projetos = useApp((s) => s.projects);
  const tasks = useApp((s) => s.tasks);
  const [log, setLog] = useState<{ titulo: string; texto: string } | null>(null);
  const [acaoErro, setAcaoErro] = useState<string | null>(null);

  const externas = sessions.filter((s) => ehExterna(s, tasks));

  if (erro && sessions.length === 0) {
    return <Empty title="Não foi possível ler as sessões da CLI" action={<Btn small onClick={() => void refresh()}>Tentar de novo</Btn>}>{erro}</Empty>;
  }
  if (carregando && sessions.length === 0) {
    return <p className="ui-empty">Lendo sessões da CLI…</p>;
  }
  if (sessions.length === 0) {
    return <p className="ui-empty">Nenhuma sessão ativa do Claude informada pela CLI.</p>;
  }

  const agir = async (acao: "logs" | "stop" | "respawn", s: (typeof sessions)[number]) => {
    setAcaoErro(null);
    if (acao === "stop" && !window.confirm(`Parar a sessão "${s.name || s.id}"?`)) return;
    try {
      const texto = await api.claudeSessionAction(acao, s.id ?? s.session_id);
      if (acao === "logs") setLog({ titulo: s.name || s.id || "Sessão", texto });
      else void refresh();
    } catch (e) {
      setAcaoErro(e instanceof Error ? e.message : String(e));
    }
  };

  const anexar = async (s: (typeof sessions)[number]) => {
    setAcaoErro(null);
    try {
      const cwd = projetoDaSessao(s.cwd, projetos)?.path ?? (s.cwd || undefined);
      const command = await api.claudeSessionAttachCommand(s.id ?? s.session_id, cwd);
      useWorkbench.getState().openTerminal({ title: `attach ${s.name || s.id}`, cwd, command });
    } catch (e) {
      setAcaoErro(e instanceof Error ? e.message : String(e));
    }
  };

  const itens = compacto ? externas : sessions;

  return (
    <div className="cli">
      {acaoErro && <p className="ui-empty">{acaoErro}</p>}
      {!compacto && externas.length > 0 && (
        <p className="muted pad">{externas.length} {externas.length === 1 ? "sessão aberta fora do Argus" : "sessões abertas fora do Argus"}</p>
      )}
      <Card title={<span className="sp-ct">Sessões da CLI<em className="sp-sub">{itens.length} {itens.length === 1 ? "ativa" : "ativas"}</em></span>}>
        {itens.length === 0 && <p className="ui-empty">Todas as sessões da CLI pertencem a conversas do Argus.</p>}
        {itens.map((s) => {
          const est = estadoSessaoCli(s);
          const externa = ehExterna(s, tasks);
          const projeto = projetoDaSessao(s.cwd, projetos);
          const fundo = s.kind === "background";
          return (
            <div key={s.session_id} className="cli-linha">
              <Chip tone={est.tone}>{est.label}</Chip>
              <span className="cli-dados" title={`${s.name}\n${s.cwd}`}>
                <b className="ellipsis">{s.name || s.session_id.slice(0, 8)}</b>
                <small className="ellipsis">
                  {projeto ? projeto.name || baseName(projeto.path) : s.cwd || "sem pasta"} · {fundo ? "segundo plano" : "interativa"}
                  {externa ? " · fora do Argus" : ""}
                </small>
              </span>
              {fundo && s.id && (
                <span className="cli-acoes">
                  <Btn small onClick={() => void anexar(s)}>Abrir</Btn>
                  <Btn small onClick={() => void agir("logs", s)}>Logs</Btn>
                  <Btn small variant="bad" onClick={() => void agir("stop", s)}>Parar</Btn>
                  <Btn small onClick={() => void agir("respawn", s)}>Reiniciar</Btn>
                </span>
              )}
            </div>
          );
        })}
      </Card>
      {log && (
        <div className="card pad" style={{ marginTop: 10 }}>
          <div className="row"><b>Logs · {log.titulo}</b><Btn small onClick={() => setLog(null)}>Fechar</Btn></div>
          <pre className="ag-pre" style={{ maxHeight: 260 }}>{log.texto}</pre>
        </div>
      )}
    </div>
  );
}
