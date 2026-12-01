/**
 * Campo de horário do Argus, no lugar do `<input type="time">`. O nativo abre
 * uma lista de duas colunas desenhada pelo sistema: cores de fora, altura fixa
 * e, num painel de 360 px, ela escapava por cima do formulário inteiro.
 *
 * Aqui são duas listas do próprio app (hora e minuto), lado a lado, mais os
 * horários que a pessoa de fato escolhe (manhã, almoço, fim do dia).
 */
import { Select } from "@/shell/Select";
import "./tasks.css";

const two = (n: number) => String(n).padStart(2, "0");

const HOURS = Array.from({ length: 24 }, (_, h) => ({ value: two(h), label: `${two(h)}h` }));
const MINUTES = Array.from({ length: 12 }, (_, i) => ({ value: two(i * 5), label: two(i * 5) }));

/** Atalhos: cobrem quase toda escolha real e poupam duas listas. */
const PRESETS = ["08:00", "12:00", "18:00", "23:00"];

/** Separa "HH:MM" tolerando vazio ou lixo (cai em 09:00). */
function split(v: string): [string, string] {
  const m = /^(\d{1,2}):(\d{1,2})$/.exec(v.trim());
  if (!m) return ["09", "00"];
  return [two(Math.min(23, Number(m[1]))), two(Math.min(59, Number(m[2])))];
}

export function TimeField({ value, onChange, label = "Horário" }: { value: string; onChange(v: string): void; label?: string }) {
  const [h, m] = split(value);
  // Minuto fora do passo de 5 (vindo de um cron ou de uma tarefa antiga): entra
  // na lista como opção extra em vez de ser silenciosamente arredondado.
  const minutes = MINUTES.some((o) => o.value === m) ? MINUTES : [...MINUTES, { value: m, label: m }].sort((a, b) => a.value.localeCompare(b.value));

  return (
    <div className="tka-time">
      <div className="tka-time-pick">
        <Select ariaLabel={`${label}: hora`} value={h} options={HOURS} onChange={(x) => onChange(`${x}:${m}`)} popWidth={96} />
        <span className="tka-time-sep" aria-hidden="true">
          :
        </span>
        <Select ariaLabel={`${label}: minuto`} value={m} options={minutes} onChange={(x) => onChange(`${h}:${x}`)} popWidth={96} />
      </div>
      <div className="tka-time-presets" role="group" aria-label={`${label}: atalhos`}>
        {PRESETS.map((p) => (
          <button key={p} type="button" aria-pressed={p === `${h}:${m}`} className={p === `${h}:${m}` ? "on" : undefined} onClick={() => onChange(p)}>
            {p}
          </button>
        ))}
      </div>
    </div>
  );
}
