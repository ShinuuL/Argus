/**
 * Estado do Screen-Mirror compartilhado pela área Dispositivos, pela tela
 * Dispositivos e pela aba Celular: lê o estado ao abrir (e inicia uma vez
 * sozinho quando tudo está pronto), atualiza os aparelhos a cada 3 s enquanto
 * o sidecar está no ar e expõe as ações de iniciar, parar e trocar a pasta.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage, type DeviceList, type MirrorStatus } from "@/api";
import { missing as faltaPadrao } from "./status";

/** Aparelhos: atualiza a cada 3 s enquanto o sidecar estiver no ar. */
function useAparelhos(url: string | null, setStatus: (s: MirrorStatus) => void): DeviceList | null {
  const [list, setList] = useState<DeviceList | null>(null);
  useEffect(() => {
    if (!url) {
      setList(null);
      return;
    }
    let alive = true;
    const tick = () =>
      api.devicesList().then(
        (l) => alive && setList(l),
        () => alive && api.devicesStatus().then((s) => alive && setStatus(s), () => {}),
      );
    void tick();
    const id = window.setInterval(tick, 3000);
    return () => {
      alive = false;
      window.clearInterval(id);
    };
  }, [url, setStatus]);
  return list;
}

export function useScreenMirror(falta: (s: MirrorStatus) => string | null = faltaPadrao) {
  const [status, setStatus] = useState<MirrorStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [dirInput, setDirInput] = useState("");
  const autoStarted = useRef(false);
  const faltaRef = useRef(falta);
  faltaRef.current = falta;

  const run = useCallback(async (action: () => Promise<MirrorStatus>) => {
    setBusy(true);
    try {
      setStatus(await action());
      setError(null);
    } catch (e) {
      setError(errorMessage(e));
      setStatus(await api.devicesStatus().catch(() => null));
    } finally {
      setBusy(false);
    }
  }, []);

  // Ao abrir: lê o estado e, se tudo estiver pronto, inicia uma vez sozinho.
  useEffect(() => {
    let alive = true;
    api.devicesStatus().then(
      (s) => {
        if (!alive) return;
        setStatus(s);
        if (s.dir) setDirInput(s.dir);
        if (!s.url && !faltaRef.current(s) && !autoStarted.current) {
          autoStarted.current = true;
          void run(api.devicesStart);
        }
      },
      (e) => alive && setError(errorMessage(e)),
    );
    return () => {
      alive = false;
    };
  }, [run]);

  const url = status?.url ?? null;
  const list = useAparelhos(url, setStatus);

  const start = () => void run(api.devicesStart);
  const stop = () =>
    void run(async () => {
      await api.devicesStop();
      return api.devicesStatus();
    });
  const saveDir = () => {
    const d = dirInput.trim();
    if (d) void run(() => api.devicesSetDir(d));
  };
  const setAgents = (on: boolean) => void run(() => api.devicesSetAgents(on));

  return {
    status,
    list,
    devices: list?.devices ?? [],
    error,
    busy,
    url,
    problem: status ? falta(status) : null,
    dirInput,
    setDirInput,
    start,
    stop,
    saveDir,
    setAgents,
  };
}
