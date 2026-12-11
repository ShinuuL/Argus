import { useState } from "react";
import { api, type DeviceList, type MirrorStatus } from "@/api";
import { Icon } from "@/shell/icons";
import { useWorkbench } from "@/store";
import { ApkBar } from "./ApkBar";
import { STATE_LABEL } from "./status";
import { useScreenMirror } from "./useScreenMirror";
import "./devices.css";

/**
 * Dispositivos: celulares Android pelo Screen-Mirror, que roda como processo
 * auxiliar do Argus. O painel do próprio Screen-Mirror é embutido num iframe
 * (espelhamento, logcat, arquivos, apps); a faixa de cima mostra o estado e os
 * aparelhos conectados.
 */
export default function DevicesView() {
  const m = useScreenMirror();
  const { url, error } = m;
  const [frameKey, setFrameKey] = useState(0);

  return (
    <div className="dv">
      <Faixa m={m} onRecarregar={() => setFrameKey((k) => k + 1)} />

      {url && <ApkBar devices={m.devices} />}
      {error && <div className="dv-error">{error}</div>}

      {url ? (
        <iframe
          key={frameKey}
          className="dv-frame"
          src={url}
          title="Painel do Screen-Mirror"
          allow="autoplay; clipboard-read; clipboard-write; fullscreen"
        />
      ) : (
        <Configurar problem={m.problem} dirInput={m.dirInput} setDirInput={m.setDirInput} onSave={m.saveDir} busy={m.busy} />
      )}
    </div>
  );
}

/** Fichas dos aparelhos conectados, com o estado e se estão espelhando. */
function Aparelhos({ list }: { list: DeviceList | null }) {
  return (
    <div className="dv-devs">
      {list?.devices.map((d) => (
        <span key={d.serial} className={`dv-chip ${d.state === "device" ? "ok" : "warn"}`} title={d.serial}>
          {d.model ?? d.serial}
          {d.connection === "wifi" ? " · Wi-Fi" : ""}
          {d.state !== "device" ? ` · ${STATE_LABEL[d.state] ?? d.state}` : ""}
          {list.mirroring.includes(d.serial) ? " · espelhando" : ""}
        </span>
      ))}
      {list && list.devices.length === 0 && <span className="small muted">Nenhum celular conectado por ADB.</span>}
    </div>
  );
}

/** Faixa de cima: estado do sidecar, aparelhos, MCP dos agentes e ações. */
function Faixa({ m, onRecarregar }: { m: ReturnType<typeof useScreenMirror>; onRecarregar: () => void }) {
  const { status, list, busy, url, problem } = m;
  return (
    <div className="dv-bar">
      <Icon name="devices" size={18} />
      <b>Dispositivos</b>
      {url ? (
        <span className="dv-chip ok" title={`PID ${status?.pid ?? "?"}`}>
          no ar em {url.replace(/^http:\/\//, "")}
        </span>
      ) : (
        <span className="dv-chip">{busy ? "iniciando…" : "parado"}</span>
      )}
      <Aparelhos list={list} />
      <span className="dv-spacer" />
      {status?.dir && <AgentesMcp status={status} busy={busy} onChange={m.setAgents} />}
      {url ? (
        <>
          <button title="Abre o espelhamento como aba, ao lado da conversa" onClick={() => useWorkbench.getState().openMirror()}>
            <Icon name="phone" size={14} /> Abrir como aba
          </button>
          <button title="Recarregar o painel" onClick={onRecarregar}>
            <Icon name="refresh" size={14} />
          </button>
          <button title="Abrir o painel no navegador" onClick={() => void api.systemOpenUrl(url)}>
            <Icon name="globe" size={14} />
          </button>
          <button onClick={m.stop} disabled={busy}>
            Parar
          </button>
        </>
      ) : (
        <button className="primary" onClick={m.start} disabled={busy || !status || !!problem}>
          <Icon name="play" size={14} /> Iniciar
        </button>
      )}
    </div>
  );
}

function AgentesMcp({ status, busy, onChange }: { status: MirrorStatus; busy: boolean; onChange: (on: boolean) => void }) {
  return (
    <label
      className="dv-toggle small"
      title="Claude e Codex recebem as ferramentas do Screen-Mirror (mcp__screen-mirror__*), a não ser que já o tenham configurado. A política do Screen-Mirror continua valendo. OpenCode e Gemini: registre o Screen-Mirror na configuração da própria CLI."
    >
      <input type="checkbox" checked={status.agentsMcp} disabled={busy} onChange={(e) => onChange(e.target.checked)} />
      Agentes controlam o celular
    </label>
  );
}

/** Sidecar parado: o que falta e a pasta do projeto Screen-Mirror. */
function Configurar({
  problem,
  dirInput,
  setDirInput,
  onSave,
  busy,
}: {
  problem: string | null;
  dirInput: string;
  setDirInput: (v: string) => void;
  onSave: () => void;
  busy: boolean;
}) {
  return (
    <div className="page-col">
      {problem && <p className="dv-problem">{problem}</p>}
      <label className="dv-field">
        <span className="small muted">Pasta do projeto Screen-Mirror</span>
        <div className="dv-row">
          <input
            value={dirInput}
            placeholder="D:\…\Screen-Mirror"
            onChange={(e) => setDirInput(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && onSave()}
          />
          <button onClick={onSave} disabled={busy || !dirInput.trim()}>
            Salvar
          </button>
        </div>
      </label>
      <p className="small muted">
        O Screen-Mirror roda só em 127.0.0.1, numa porta livre escolhida pelo Argus, e é encerrado junto com a janela.
        Também é possível apontar a pasta pela variável <code>ARGUS_SCREEN_MIRROR</code>; sem nada configurado, o
        Argus procura <code>Screen-Mirror</code> dentro da pasta raiz.
      </p>
    </div>
  );
}
