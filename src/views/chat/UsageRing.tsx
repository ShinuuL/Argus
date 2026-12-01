/**
 * Bolinha de uso na barra do compositor: um anel que enche com a janela mais
 * usada. Só cota de verdade, nunca estimativa — as janelas calculadas por
 * contagem de tokens (plugin `usage-window` do OpenCode e a reconstrução pelo
 * histórico do Argus) saíram daqui: nunca funcionaram.
 *
 * O `rate_limits` responde da conta quando consegue (`/api/oauth/usage`, o
 * mesmo endereço do `/usage` da CLI interativa) e cai no que o
 * `rate_limit_event` gravou quando não. Daqui as duas são iguais: janela,
 * fração usada, reinício e estado.
 *
 * O consumo muda a cada resposta da CLI, sem evento para o Argus. Por isso a
 * lista é relida ao abrir o popover e a cada 30 segundos.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { api, onOrch, variantOf, type RateLimitInfo } from "@/api";
import { Popover } from "@/shell/Popover";

const WINDOW_LABEL: Record<string, string> = {
  five_hour: "Limite de 5 horas",
  seven_day: "Semanal · todos os modelos",
  seven_day_opus: "Semanal · Opus",
  seven_day_sonnet: "Semanal · Sonnet",
};
const ORDER = ["five_hour", "seven_day", "seven_day_opus", "seven_day_sonnet"];

type Row = {
  id: string;
  name: string;
  pct: number | null;
  resetAtSec: number | null;
  status: string;
  /** Quando a leitura foi feita, se não for de agora. */
  lidoEmSec?: number | null;
};

/** "há 7 min", "há 2 h". Vazio quando a leitura é de agora. */
function agoLabel(sec: number | null | undefined): string {
  if (sec == null) return "";
  const min = Math.floor((Date.now() / 1000 - sec) / 60);
  if (min < 1) return "agora";
  if (min < 60) return `há ${min} min`;
  const h = Math.floor(min / 60);
  return h < 24 ? `há ${h} h` : `há ${Math.floor(h / 24)} d`;
}

function tone(u: number, status: string): "ok" | "warn" | "err" {
  if (status === "rejected" || u >= 0.9) return "err";
  if (u >= 0.7 || status === "allowed_warning") return "warn";
  return "ok";
}

/** "Reinicia às 18:00" (hoje) ou "Reinicia ter., 10:00". */
function resetLabel(sec: number | null): string {
  if (sec == null) return "";
  const d = new Date(sec * 1000);
  const hm = d.toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
  if (d.toDateString() === new Date().toDateString()) return `Reinicia às ${hm}`;
  return `Reinicia ${d.toLocaleDateString("pt-BR", { weekday: "short" })}, ${hm}`;
}

export function UsageRing() {
  const [limits, setLimits] = useState<RateLimitInfo[]>([]);
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement>(null);
  const alive = useRef(true);

  const refresh = useCallback(() => {
    void api.rateLimits().then((l) => alive.current && setLimits(l), () => undefined);
  }, []);

  useEffect(() => {
    alive.current = true;
    refresh();
    const timer = window.setInterval(refresh, 30_000);
    const off = onOrch((ev) => {
      if (!("Agent" in ev)) return;
      const { kind, data } = variantOf(ev.Agent.event);
      if (kind !== "RateLimit") return;
      const info = data as RateLimitInfo;
      setLimits((cur) => [...cur.filter((x) => x.window !== info.window), info]);
    });
    return () => {
      alive.current = false;
      window.clearInterval(timer);
      void off.then((f) => f()).catch(() => undefined);
    };
  }, [refresh]);

  // Só janelas que a CLI informou de verdade e cujo ciclo ainda não virou: um
  // valor de ciclo vencido não vale mais, e janela nenhuma é inventada aqui.
  const nowSec = Date.now() / 1000;
  const all: Row[] = limits
    .filter((l) => l.utilization != null && !(l.resets_at != null && l.resets_at <= nowSec))
    .sort((a, b) => ((ORDER.indexOf(a.window) + 99) % 99) - ((ORDER.indexOf(b.window) + 99) % 99))
    .map((l) => ({
      id: `cli:${l.window}`,
      name: WINDOW_LABEL[l.window] ?? l.window,
      pct: Math.round((l.utilization ?? 0) * 100),
      resetAtSec: l.resets_at,
      status: l.status,
      lidoEmSec: l.lido_em,
    }));
  // Sem dados a CLI ainda não informou cota: mostre o anel vazio, com uma
  // explicação honesta, em vez de sumir com o indicador.
  const idle = all.length === 0;
  const top = idle ? null : all.reduce((m, l) => ((l.pct ?? -1) > (m.pct ?? -1) ? l : m), all[0]);
  const u = Math.min(1, Math.max(0, top?.pct ?? 0) / 100);
  const t = top ? tone(u, top.status) : "idle";
  const R = 6.5;
  const C = 2 * Math.PI * R;
  const summary = idle
    ? "Limites de uso: a CLI ainda não informou nenhuma janela · clique para detalhes"
    : all.map((l) => `${l.name}: ${l.pct == null ? "sem calibração" : `${l.pct}%`}`).join(" · ") +
      " · clique para detalhes";

  return (
    <span className="ur">
      <button
        ref={btn}
        type="button"
        className={`ur-btn ${t}`}
        aria-label={`Uso do plano: ${summary}`}
        title={summary}
        aria-expanded={open}
        aria-haspopup="dialog"
        onClick={() => { setOpen((v) => !v); refresh(); }}
      >
        <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
          <circle cx="8" cy="8" r={R} className="ur-track" />
          <circle cx="8" cy="8" r={R} className="ur-fill" strokeDasharray={C} strokeDashoffset={C * (1 - u)} transform="rotate(-90 8 8)" />
        </svg>
      </button>
      <Popover anchor={btn} open={open} onClose={() => setOpen(false)} ariaLabel="Seus limites de uso" width={360} className="ur-pop">
        <div className="ur-head">Seus limites de uso</div>
        {idle && (
          <p className="ur-note">
            Nenhuma janela de uso disponível. O anel enche assim que a conta responder ou a CLI reportar uma
            cota; enquanto isso, não há percentual para mostrar.
          </p>
        )}
        {all.map((row) => {
          const shown = row.pct;
          const lt = tone((shown ?? 0) / 100, row.status);
          return (
            <div key={row.id} className="ur-row">
              <div className="ur-line">
                <span className="ur-name">{row.name}</span>
                <span className="ur-meta">
                  {/* Leitura de antes vem rotulada: um número velho sem aviso
                      se passa por atual, que é pior do que não mostrar. */}
                  {row.lidoEmSec != null ? `Lido ${agoLabel(row.lidoEmSec)}` : resetLabel(row.resetAtSec)}
                  <b>{shown == null ? "—" : `${shown}%`}</b>
                </span>
              </div>
              {shown == null ? (
                <span className="ur-nocal">Sem calibração: defina um limite para ver o %.</span>
              ) : (
                <div className="ur-bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={shown} aria-label={row.name}>
                  <i className={lt} style={{ transform: `scaleX(${Math.min(1, shown / 100)})` }} />
                </div>
              )}
            </div>
          );
        })}
        {!idle && (
          <p className="ur-note">
            {all.some((r) => r.lidoEmSec != null)
              ? "Cotas reais da sua conta. A consulta ao vivo não respondeu agora, então estes são os últimos valores lidos — ficam aqui até chegar informação nova."
              : "Estas são as cotas reais da sua conta, não estimativa."}
          </p>
        )}
      </Popover>
    </span>
  );
}
