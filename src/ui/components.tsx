import { useEffect, useMemo, useRef, useState, type ButtonHTMLAttributes, type HTMLAttributes, type ReactNode } from "react";
import { Search } from "lucide-react";

export type Tone = "ok" | "warn" | "bad" | "info";
const cx = (...c: (string | false | null | undefined)[]) => c.filter(Boolean).join(" ");

/** Card (.card). Props: title? (cabeçalho), actions? (à direita do título), + atributos de div. */
export function Card({ title, actions, className, children, ...rest }: Omit<HTMLAttributes<HTMLDivElement>, "title"> & { title?: ReactNode; actions?: ReactNode }) {
  return (
    <div className={cx("ui-card", className)} {...rest}>
      {(title || actions) && (
        <div className="ui-card-h">
          {title}
          <span className="ui-sp" />
          {actions}
        </div>
      )}
      {children}
    </div>
  );
}

/** Chip (.chip). Props: tone? ok|warn|bad|info, onClick? (vira botão), title?. */
export function Chip({ tone, className, children, onClick, title }: { tone?: Tone; className?: string; children: ReactNode; onClick?: () => void; title?: string }) {
  const cls = cx("ui-chip", tone, className);
  return onClick ? (
    <button type="button" className={cls} onClick={onClick} title={title}>
      {children}
    </button>
  ) : (
    <span className={cls} title={title}>
      {children}
    </span>
  );
}

/** Faixa de abas (.tabs). Props: label? (acessível). Filhos: <Tab>. */
/**
 * Faixa de abas (.ui-tabs). Quando não cabe, rola na horizontal: a roda do
 * mouse (vertical) vira rolagem lateral, e `data-mais-esq`/`data-mais-dir`
 * dizem ao CSS de que lado há aba escondida, para esmaecer a borda.
 */
export function Tabs({ children, className, label }: { children: ReactNode; className?: string; label?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const marcar = () => {
      const sobra = el.scrollWidth - el.clientWidth;
      el.toggleAttribute("data-mais-esq", sobra > 1 && el.scrollLeft > 1);
      el.toggleAttribute("data-mais-dir", sobra > 1 && el.scrollLeft < sobra - 1);
    };
    // Roda vertical → lateral, só quando há o que rolar e o gesto não já é lateral (trackpad).
    const roda = (e: WheelEvent) => {
      if (el.scrollWidth <= el.clientWidth || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
      e.preventDefault();
      el.scrollLeft += e.deltaY;
    };
    // Segurar e arrastar a faixa também move: a barra de rolagem fica escondida.
    // Só mouse/caneta; no toque o navegador já rola sozinho.
    let arrasto: { x: number; esquerda: number; id: number; moveu: boolean } | null = null;
    let suprimir = false;
    const apertar = (e: PointerEvent) => {
      if (e.button !== 0 || e.pointerType === "touch" || el.scrollWidth <= el.clientWidth) return;
      // Sem captura no aperto: com ela o pointerup vai para a faixa e o click
      // deixa de chegar no botão da aba. A captura entra só quando vira arrasto.
      suprimir = false;
      arrasto = { x: e.clientX, esquerda: el.scrollLeft, id: e.pointerId, moveu: false };
    };
    const mover = (e: PointerEvent) => {
      if (!arrasto || e.pointerId !== arrasto.id) return;
      const dx = e.clientX - arrasto.x;
      if (!arrasto.moveu && Math.abs(dx) < 4) return;
      if (!arrasto.moveu) el.setPointerCapture(e.pointerId);
      arrasto.moveu = true;
      el.setAttribute("data-arrastando", "");
      el.scrollLeft = arrasto.esquerda - dx;
      e.preventDefault();
    };
    const soltar = (e: PointerEvent) => {
      if (!arrasto || e.pointerId !== arrasto.id) return;
      const moveu = arrasto.moveu;
      arrasto = null;
      el.removeAttribute("data-arrastando");
      if (el.hasPointerCapture(e.pointerId)) el.releasePointerCapture(e.pointerId);
      // O clique que vem depois de um arrasto não pode trocar de aba.
      if (moveu) {
        suprimir = true;
        setTimeout(() => { suprimir = false; }, 0);
      }
    };
    const barrar = (e: MouseEvent) => {
      if (!suprimir) return;
      suprimir = false;
      e.stopPropagation();
      e.preventDefault();
    };
    marcar();
    el.addEventListener("scroll", marcar, { passive: true });
    el.addEventListener("wheel", roda, { passive: false });
    el.addEventListener("pointerdown", apertar);
    el.addEventListener("pointermove", mover);
    el.addEventListener("pointerup", soltar);
    el.addEventListener("pointercancel", soltar);
    el.addEventListener("click", barrar, true);
    const obs = new ResizeObserver(marcar);
    obs.observe(el);
    for (const filho of Array.from(el.children)) obs.observe(filho);
    return () => {
      el.removeEventListener("scroll", marcar);
      el.removeEventListener("wheel", roda);
      el.removeEventListener("pointerdown", apertar);
      el.removeEventListener("pointermove", mover);
      el.removeEventListener("pointerup", soltar);
      el.removeEventListener("pointercancel", soltar);
      el.removeEventListener("click", barrar, true);
      obs.disconnect();
    };
  }, []);
  return (
    <div ref={ref} className={cx("ui-tabs", className)} role="tablist" aria-label={label}>
      {children}
    </div>
  );
}

/** Aba (.tab). Props: on (ativa), onClick, count? (número ao lado, some se 0), icon?, title?. */
export function Tab({ on, onClick, count, icon, children, title }: { on?: boolean; onClick?: () => void; count?: number; icon?: ReactNode; children: ReactNode; title?: string }) {
  return (
    <button type="button" role="tab" aria-selected={!!on} className={cx("ui-tab", on && "on")} onClick={onClick} title={title}>
      {icon}
      {children}
      {count != null && count > 0 && <span className="ui-count">{count}</span>}
    </button>
  );
}

export interface SegOption<T extends string> {
  value: T;
  label: string;
  tone?: Exclude<Tone, "info">;
}

/**
 * Segmentado (.seg). Props: value, options [{value,label,tone?}], onChange?, label?.
 * A opção ativa usa on-<tone> (ok/warn/bad) ou "on" sem tom.
 * Para política use POLICY_OPTIONS (Permitir/Perguntar/Bloquear).
 */
export function Seg<T extends string>({ value, options, onChange, label }: { value: T; options: SegOption<T>[]; onChange?: (v: T) => void; label?: string }) {
  return (
    <div className="ui-seg" role="radiogroup" aria-label={label}>
      {options.map((o) => {
        const on = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={on}
            className={on ? (o.tone ? `on-${o.tone}` : "on") : undefined}
            onClick={() => onChange?.(o.value)}
          >
            {o.label}
          </button>
        );
      })}
    </div>
  );
}

export type PolicyValue = "allow" | "ask" | "deny";
export const POLICY_OPTIONS: SegOption<PolicyValue>[] = [
  { value: "allow", label: "Permitir", tone: "ok" },
  { value: "ask", label: "Perguntar", tone: "warn" },
  { value: "deny", label: "Bloquear", tone: "bad" },
];

/** Botão (.btn). Props: variant? "primary" (padrão) | "ghost" (.btn.g) | "bad", small?, + atributos de button. */
export function Btn({ variant = "primary", small, className, type = "button", ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: "primary" | "ghost" | "bad"; small?: boolean }) {
  return <button type={type} className={cx("ui-btn", variant === "ghost" && "g", variant === "bad" && "bad", small && "sm", className)} {...rest} />;
}

export interface Column<R> {
  key: string;
  header: ReactNode;
  render: (row: R) => ReactNode;
  /** Alinha à direita (números). */
  right?: boolean;
  width?: number | string;
}

/**
 * Tabela (.t). Props: columns [{key,header,render,right?,width?}], rows, rowKey,
 * selected? (chave da linha marcada), onRowClick?, empty? (estado vazio).
 *
 * **Sem linha, sem cabeçalho**: a tabela vazia devolve só o `empty`, no lugar
 * dela inteira. Sete rótulos em versalete anunciando zero linhas é a tabela
 * fingindo que tem conteúdo — e empurrava o estado vazio para dentro de uma
 * célula, onde ele não cabe. Passe um <Empty> aqui e ele ocupa o espaço todo.
 *
 * **Filtro** (opcional): `filterText` devolve o texto pesquisável de cada linha
 * e liga um campo acima da tabela, sem diferenciar maiúsculas nem acentos. O
 * campo só aparece quando há linhas; filtro sem resultado mantém o campo e
 * mostra o que limpar, em vez do `empty` (que fala da lista sem filtro).
 */
export function DataTable<R>({
  columns,
  rows,
  rowKey,
  selected,
  onRowClick,
  empty = "Nada para mostrar.",
  filterText,
  filterLabel = "Filtrar",
}: {
  columns: Column<R>[];
  rows: R[];
  rowKey: (r: R) => string | number;
  selected?: string | number | null;
  onRowClick?: (r: R) => void;
  empty?: ReactNode;
  filterText?: (r: R) => string;
  filterLabel?: string;
}) {
  const [q, setQ] = useState("");
  const termo = semAcento(q.trim());
  const visiveis = useMemo(
    () => (filterText && termo ? rows.filter((r) => semAcento(filterText(r)).includes(termo)) : rows),
    [rows, filterText, termo],
  );
  if (rows.length === 0) return <>{empty}</>;
  const campo = filterText && (
    <div className="ui-t-filtro">
      <input
        type="search"
        className="ui-t-q"
        value={q}
        placeholder={filterLabel}
        aria-label={filterLabel}
        onChange={(e) => setQ(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape" && q) {
            e.stopPropagation();
            setQ("");
          }
        }}
      />
      {termo && (
        <span className="ui-t-conta" role="status">
          {visiveis.length} de {rows.length}
        </span>
      )}
    </div>
  );
  if (visiveis.length === 0) {
    return (
      <>
        {campo}
        <Empty icon={<Search size={20} aria-hidden="true" />} title={`Nada com “${q.trim()}”`} action={<Btn variant="ghost" onClick={() => setQ("")}>Limpar filtro</Btn>}>
          O filtro procura em todas as colunas da lista.
        </Empty>
      </>
    );
  }
  return (
    <>
    {campo}
    <table className="ui-t">
      <thead>
        <tr>
          {columns.map((c) => (
            <th key={c.key} className={c.right ? "r" : undefined} style={c.width != null ? { width: c.width } : undefined}>
              {c.header}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {
          visiveis.map((r) => {
            const k = rowKey(r);
            const clickable = !!onRowClick;
            return (
              <tr
                key={k}
                className={cx(clickable && "click", selected === k && "sel") || undefined}
                onClick={clickable ? () => onRowClick(r) : undefined}
                onKeyDown={clickable ? (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); onRowClick(r); } } : undefined}
                tabIndex={clickable ? 0 : undefined}
                aria-selected={clickable ? selected === k : undefined}
              >
                {columns.map((c) => (
                  <td key={c.key} className={c.right ? "r" : undefined}>
                    {c.render(r)}
                  </td>
                ))}
              </tr>
            );
          })
        }
      </tbody>
    </table>
    </>
  );
}

/** Minúsculas e sem acento, para o filtro achar "acao" em "Ação". */
function semAcento(t: string): string {
  return t.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
}

/**
 * Estado vazio (.ui-vazio): ícone, o que é, o que fazer.
 *
 * Havia cinco desenhos diferentes disto no app e dois não ofereciam saída
 * nenhuma — a tela diagnosticava ("nenhum projeto com git na pasta raiz") e
 * parava, com a ação a uma tela de distância. O modelo é o de Tarefas
 * agendadas, a melhor das nove: a frase **explica o que a função faz** em vez
 * de constatar a ausência, e o botão vem logo abaixo.
 *
 * `acao` é opcional só porque há vazios sem saída de verdade (lista filtrada,
 * busca sem resultado). Quando houver o que fazer, ponha aqui: é o ponto do
 * estado vazio.
 */
export function Empty({
  icon,
  title,
  children,
  action,
  compact,
}: {
  icon?: ReactNode;
  title: ReactNode;
  /** O que a função faz, em uma ou duas linhas. */
  children?: ReactNode;
  action?: ReactNode;
  /** Dentro de um cartão ou de uma coluna estreita: sem altura mínima. */
  compact?: boolean;
}) {
  return (
    <div className={cx("ui-vazio", compact && "compact")} data-ponte="vazio">
      {icon && <div className="ui-vazio-ic">{icon}</div>}
      <h3>{title}</h3>
      {children && <p>{children}</p>}
      {action && <div className="ui-vazio-acao">{action}</div>}
    </div>
  );
}

/** Ponto de estado (.dot). Props: tone? ok|warn|bad|info, title? (também vira rótulo acessível). */
export function StatusDot({ tone, title }: { tone?: Tone; title?: string }) {
  return <span className={cx("ui-dot", tone)} title={title} aria-label={title} role={title ? "img" : undefined} />;
}

/** Barra de progresso (.bar). Props: value 0..1 (limitado), tone? ok|warn|bad, label? (acessível). */
export function Bar({ value, tone, label }: { value: number; tone?: Exclude<Tone, "info">; label?: string }) {
  const pct = Math.max(0, Math.min(1, Number.isFinite(value) ? value : 0)) * 100;
  return (
    <div className={cx("ui-bar", tone)} role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(pct)} aria-label={label}>
      <i style={{ width: `${pct}%` }} />
    </div>
  );
}

/** Coluna lateral (.side). Props: width? (px, padrão 230), label? (acessível). Filhos: SideHeading/SideItem. */
export function SideList({ children, width, label }: { children: ReactNode; width?: number; label?: string }) {
  return (
    <nav className="ui-side" aria-label={label} style={width ? { width } : undefined}>
      {children}
    </nav>
  );
}

/** Título de grupo da coluna lateral (.side h4). */
export function SideHeading({ children }: { children: ReactNode }) {
  return <h4>{children}</h4>;
}

/** Item da coluna lateral (.it). Props: on?, onClick?, icon? (ícone ou StatusDot à esquerda), meta? (à direita), title?. */
export function SideItem({ on, onClick, icon, meta, children, title }: { on?: boolean; onClick?: () => void; icon?: ReactNode; meta?: ReactNode; children: ReactNode; title?: string }) {
  return (
    <button type="button" className={cx("ui-it", on && "on")} aria-current={on ? "true" : undefined} onClick={onClick} title={title}>
      {icon}
      <span className="grow">{children}</span>
      {meta != null && <span className="meta">{meta}</span>}
    </button>
  );
}

/**
 * Cabeçalho de área (.ui-ah). Props: title, sub? (contagem ou texto
 * secundário), actions? (à direita), children? (chips ao lado do título).
 *
 * O título deixou de ser grande de propósito. A trilha do topo da janela já
 * diz o nome da área a 60 px daqui ("Argus / Terminal"), então um título de
 * 16 px logo abaixo é a mesma palavra duas vezes; o que carrega informação é
 * o `sub` — a contagem. Usar este componente em **todas** as áreas é o que
 * acaba com os quatro dialetos de cabeçalho e com os paddings de topo
 * diferentes (eram 51, 62 e 63 px conforme a tela).
 */
export function AreaHeader({ title, sub, actions, children }: { title: ReactNode; sub?: ReactNode; actions?: ReactNode; children?: ReactNode }) {
  return (
    <header className="ui-ah">
      <h1>{title}</h1>
      {sub && <span className="sub">{sub}</span>}
      {children}
      <span className="ui-sp" />
      {actions}
    </header>
  );
}
