/**
 * "Comprimir com caveman" sobre o trecho selecionado da conversa.
 *
 * A CLI comprime o texto de verdade (ou diz que não conseguiu). As duas versões
 * aparecem lado a lado e quem decide é o usuário: nada substitui a resposta
 * recebida sem confirmação.
 */
import { useEffect, useState } from "react";
import { cavemanCompress, cavemanStatus, errorMessage, type CavemanResult } from "@/api";
import { Icon } from "@/shell/icons";
import type { QuoteSpot } from "./quote";

interface Props {
  spot: QuoteSpot;
  onPick(text: string): void;
  onClose(): void;
}

/**
 * Só o botão: quem o posiciona é a `SelectionBar`, junto de "Responder". O
 * comparativo (`cv-caveman`) continua sendo um painel próprio, preso ao canto.
 */
export function CavemanAction({ spot, onPick, onClose }: Props) {
  const [result, setResult] = useState<CavemanResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [hint, setHint] = useState<string | null>(null);

  useEffect(() => {
    let vivo = true;
    cavemanStatus()
      .then((s) => { if (vivo && !s.installed) setHint(s.hint); })
      .catch((e) => { if (vivo) setError(errorMessage(e)); });
    return () => { vivo = false; };
  }, []);

  const compress = async () => {
    setBusy(true);
    setError(null);
    try {
      setResult(await cavemanCompress(spot.text));
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  if (result) {
    return (
      <div className="cv-caveman" role="dialog" aria-label="Escolher a saída">
        <div className="cv-caveman-head">
          <strong>caveman</strong>
          <span className="muted">
            {result.compressed_for_real
              ? `${Math.round(result.report.ratio * 100)}% menor · ${result.report.engine}`
              : "sem compressão (pass-through)"}
          </span>
          <button type="button" className="ses-ask-ibtn" aria-label="Fechar" onClick={onClose}>
            <Icon name="close" size={12} />
          </button>
        </div>
        {!result.compressed_for_real && result.report.note && (
          <div className="cv-caveman-note">{result.report.note}</div>
        )}
        <div className="cv-caveman-cols">
          <div>
            <div className="cv-caveman-label">Original</div>
            <pre>{result.original}</pre>
            <button type="button" onClick={() => { onPick(result.original); onClose(); }}>Usar original</button>
          </div>
          <div>
            <div className="cv-caveman-label">Comprimido</div>
            <pre>{result.compressed}</pre>
            <button type="button" className="primary" onClick={() => { onPick(result.compressed); onClose(); }}>
              Usar comprimido
            </button>
          </div>
        </div>
      </div>
    );
  }

  // A CLI ausente (ou o erro) vira o próprio título do botão, não mais um bloco
  // de texto ao lado: aquele bloco tinha largura própria, empurrava a barra e
  // tapava o trecho que a pessoa tinha acabado de marcar.
  const aviso = error ?? hint;
  return (
    <button
      type="button"
      className="cv-quote"
      disabled={busy || !!hint}
      title={aviso ?? "Reescreve o trecho marcado em menos palavras; você compara e escolhe"}
      onMouseDown={(e) => {
        e.preventDefault();
        void compress();
      }}
    >
      <Icon name="sparkles" size={12} /> {busy ? "Comprimindo…" : "Comprimir"}
      {aviso && <Icon name="alert" size={11} />}
    </button>
  );
}
