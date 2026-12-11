/**
 * Aba "Celular": o painel do Screen-Mirror ao lado da conversa, para acompanhar
 * o aparelho enquanto o agente trabalha. A área Dispositivos continua sendo o
 * lugar de gerenciar aparelhos, APKs e a pasta do Screen-Mirror; aqui a faixa
 * é enxuta e só mostra o essencial.
 */
import { useState } from "react";
import { type Device } from "@/api";
import { Icon } from "@/shell/icons";
import { useLayout } from "@/store";
import { Btn } from "@/ui";
import { STATE_LABEL } from "@/views/devices/status";
import { useScreenMirror } from "@/views/devices/useScreenMirror";
// Reaproveita as fichas de aparelho, o quadro de erro e o iframe da área Dispositivos.
import "@/views/devices/devices.css";
import "./mirror.css";

const abrirDispositivos = () => useLayout.getState().setArea("devices");

/** Uma ficha por aparelho, ou o estado do sidecar quando não há nenhum. */
function Fichas({ devices, url, busy }: { devices: Device[]; url: string | null; busy: boolean }) {
  if (devices.length === 0) {
    return <span className="small muted">{url ? "Nenhum celular conectado por ADB." : busy ? "iniciando…" : "parado"}</span>;
  }
  return (
    <>
      {devices.map((d) => (
        <span key={d.serial} className={`dv-chip ${d.state === "device" ? "ok" : "warn"}`} title={d.serial}>
          {d.model ?? d.serial}
          {d.connection === "wifi" ? " · Wi-Fi" : ""}
          {d.state !== "device" ? ` · ${STATE_LABEL[d.state] ?? d.state}` : ""}
        </span>
      ))}
    </>
  );
}

/** Sidecar parado: o que falta resolver ou o botão de iniciar. */
function Parado({ problem, busy, pronto, onStart }: { problem: string | null; busy: boolean; pronto: boolean; onStart: () => void }) {
  return (
    <div className="mr-empty">
      <Icon name="phone" size={28} />
      {problem ? (
        <>
          <p className="dv-problem">{problem}</p>
          <Btn variant="ghost" onClick={abrirDispositivos}>Resolver em Dispositivos</Btn>
        </>
      ) : (
        <>
          <p className="small muted">O Screen-Mirror está parado.</p>
          <Btn onClick={onStart} disabled={busy || !pronto}>
            <Icon name="play" size={14} /> Iniciar
          </Btn>
        </>
      )}
    </div>
  );
}

export default function MirrorTab() {
  const { status, devices, error, busy, url, problem, start } = useScreenMirror();
  const [frameKey, setFrameKey] = useState(0);

  return (
    <div className="mr">
      <div className="mr-bar">
        <Icon name="phone" size={16} />
        <Fichas devices={devices} url={url} busy={busy} />
        <span className="mr-spacer" />
        {url && (
          <Btn variant="ghost" small title="Recarregar o painel" aria-label="Recarregar o painel" onClick={() => setFrameKey((k) => k + 1)}>
            <Icon name="refresh" size={14} />
          </Btn>
        )}
        <Btn
          variant="ghost"
          small
          title="Abrir a área Dispositivos (APKs, pasta do Screen-Mirror, logcat e arquivos)"
          onClick={abrirDispositivos}
        >
          <Icon name="devices" size={14} /> Dispositivos
        </Btn>
      </div>

      {error && <div className="dv-error">{error}</div>}

      {url ? (
        <iframe
          key={frameKey}
          className="dv-frame"
          src={url}
          title="Espelhamento do celular"
          allow="autoplay; clipboard-read; clipboard-write; fullscreen"
        />
      ) : (
        <Parado problem={problem} busy={busy} pronto={!!status} onStart={start} />
      )}
    </div>
  );
}
