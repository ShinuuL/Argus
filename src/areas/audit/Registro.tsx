/**
 * Botão "Iniciar registro": copia a trilha para um arquivo de texto por um
 * tempo escolhido.
 *
 * Duas coisas que o desenho assume:
 *
 * - **O laço mora aqui, não no núcleo.** Enquanto a gravação está ligada, esta
 *   tela chama `auditRecordTick` de tempos em tempos. Assim não existe tarefa
 *   de fundo escrevendo sem ninguém por perto, e fechar o app encerra o laço
 *   junto — o que já saiu está no disco, porque o arquivo é escrito em modo
 *   `append`.
 * - **O prazo é obrigatório.** Não há "gravar até eu mandar parar": o núcleo
 *   recusa prazo fora da faixa, e uma gravação esquecida ligada vira um
 *   arquivo que cresce sem ninguém olhando.
 */
import { useCallback, useEffect, useState } from "react";
import { Circle, FolderOpen, Square } from "lucide-react";
import { api, type AuditRecording } from "@/api";
import { Btn } from "@/ui";

/** De quanto em quanto tempo a tela copia o que chegou. */
const TICK_MS = 3000;

/** Prazos oferecidos, em minutos. */
const PRAZOS = [5, 15, 30, 60] as const;

function restante(g: AuditRecording, agoraSec: number): string {
  const s = Math.max(0, g.fim - agoraSec);
  const m = Math.floor(s / 60);
  return m > 0 ? `${m} min` : `${s}s`;
}

export default function Registro() {
  const [grav, setGrav] = useState<AuditRecording | null>(null);
  const [erro, setErro] = useState<string | null>(null);
  const [agora, setAgora] = useState(() => Math.floor(Date.now() / 1000));
  const [aberto, setAberto] = useState(false);

  useEffect(() => {
    api.auditRecordStatus().then(setGrav, () => undefined);
  }, []);

  // Só enquanto grava: sem gravação não há laço nenhum rodando.
  useEffect(() => {
    if (!grav?.ativa) return;
    const t = setInterval(() => {
      setAgora(Math.floor(Date.now() / 1000));
      api.auditRecordTick().then(
        (g) => setGrav(g),
        () => undefined,
      );
    }, TICK_MS);
    return () => clearInterval(t);
  }, [grav?.ativa]);

  const comecar = useCallback(
    (min: number) => {
      setErro(null);
      setAberto(false);
      api.auditRecordStart(min).then(setGrav, (e: unknown) => setErro(String(e)));
    },
    [],
  );

  const parar = useCallback(() => {
    api.auditRecordStop().then(setGrav, (e: unknown) => setErro(String(e)));
  }, []);

  if (grav?.ativa) {
    return (
      <span className="ad-reg ad-reg-on">
        <Btn variant="ghost" small onClick={parar} title={`Gravando em ${grav.arquivo}`}>
          <Square size={12} aria-hidden="true" /> Parar registro
        </Btn>
        <span className="ad-reg-info" aria-live="polite">
          <Circle size={8} className="ad-reg-dot" aria-hidden="true" />
          {grav.eventos} evento(s) · {restante(grav, agora)}
        </span>
      </span>
    );
  }

  return (
    <span className="ad-reg">
      {aberto ? (
        <span className="ad-reg-prazos" role="group" aria-label="Por quanto tempo gravar">
          {PRAZOS.map((m) => (
            <Btn key={m} variant="ghost" small onClick={() => comecar(m)}>
              {m} min
            </Btn>
          ))}
          <Btn variant="ghost" small onClick={() => setAberto(false)}>
            Cancelar
          </Btn>
        </span>
      ) : (
        <Btn
          variant="ghost"
          small
          onClick={() => setAberto(true)}
          title="Copia para um arquivo de texto o que entrar na trilha a partir de agora"
        >
          <Circle size={12} aria-hidden="true" /> Iniciar registro
        </Btn>
      )}
      {grav && !grav.ativa ? (
        <Btn
          variant="ghost"
          small
          onClick={() => api.auditRecordReveal().then(undefined, (e: unknown) => setErro(String(e)))}
          title={grav.arquivo}
        >
          <FolderOpen size={12} aria-hidden="true" /> {grav.eventos} evento(s) gravado(s)
        </Btn>
      ) : null}
      {erro ? (
        <span className="ad-reg-erro" role="alert">
          {erro}
        </span>
      ) : null}
    </span>
  );
}
