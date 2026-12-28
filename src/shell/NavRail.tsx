/**
 * Barra lateral agrupada (mockup `argus-inicio.html`): Início no topo e três
 * grupos — Trabalho, Ambiente e Controle — com Configurações no rodapé.
 *
 * Larga (200 px, com nomes) ou estreita (48 px, só ícones); a escolha fica em
 * `useLayout.railWide` e é lembrada ao reabrir. O aviso de pendência aparece
 * nos dois modos (número na larga, ponto na estreita).
 */
import type { LucideIcon } from "lucide-react";
import {
  CalendarClock,
  Layers,
  ChartColumn,
  ScrollText,
  GitPullRequestArrow,
  MessageSquare,
  Server,
  Settings,
  Bot,
  Crosshair,
  Smartphone,
  SquareTerminal,
  Trash2,
  KeyRound,
  House,
  PanelLeftClose,
  PanelLeftOpen,
} from "lucide-react";
import { useApp, useLayout, type Area } from "@/store";

export interface NavItem {
  id: Area;
  label: string;
  icon: LucideIcon;
}

export const NAV_GROUPS: { titulo: string | null; itens: NavItem[] }[] = [
  { titulo: null, itens: [{ id: "home", label: "Início", icon: House }] },
  {
    titulo: "Trabalho",
    itens: [
      { id: "chat", label: "Conversas", icon: MessageSquare },
      { id: "git", label: "Git", icon: GitPullRequestArrow },
      { id: "tasks", label: "Rotinas", icon: CalendarClock },
      { id: "background", label: "Segundo plano", icon: Layers },
    ],
  },
  {
    titulo: "Ambiente",
    itens: [
      { id: "servers", label: "Servidores", icon: Server },
      { id: "terminal", label: "Terminal", icon: SquareTerminal },
      { id: "devices", label: "Dispositivos", icon: Smartphone },
    ],
  },
  {
    titulo: "Controle",
    itens: [
      { id: "metrics", label: "Métricas", icon: ChartColumn },
      { id: "audit", label: "Auditoria", icon: ScrollText },
      { id: "cofre", label: "Cofre", icon: KeyRound },
      { id: "qualidade", label: "Mapa de qualidade", icon: Crosshair },
      { id: "lixeira", label: "Lixeira", icon: Trash2 },
    ],
  },
];

/** Lista plana, para a paleta e os ícones de aba. */
export const TOP: NavItem[] = NAV_GROUPS.flatMap((g) => g.itens);

/** Ícone de cada área (o mesmo da barra), para a paleta Ctrl+K. */
export function areaIcon(id: Area): LucideIcon | undefined {
  if (id === "settings") return Settings;
  if (id === "agents") return Bot;
  return TOP.find((t) => t.id === id)?.icon;
}

/** Pendências por área: conversas que esperam resposta ou falharam, e rotinas atrasadas. */
function useAvisos(): Partial<Record<Area, number>> {
  const tasks = useApp((s) => s.tasks);
  const attention = useApp((s) => s.attention);
  const pendentes = tasks.filter(
    (t) => !t.archived && ((typeof t.state === "object" && "Failed" in t.state) || attention[t.id] != null),
  ).length;
  return pendentes > 0 ? { home: pendentes, chat: pendentes } : {};
}

function RailItem({ id, label, icon: I, aviso, wide }: NavItem & { aviso?: number; wide: boolean }) {
  const on = useLayout((s) => s.area === id || (id === "chat" && s.area === "agents"));
  return (
    <button
      className={["ri", on && "on", aviso && "avisa"].filter(Boolean).join(" ")}
      aria-current={on ? "page" : undefined}
      aria-label={aviso ? `${label}, ${aviso} ${aviso === 1 ? "pendência" : "pendências"}` : label}
      data-ponte={`nav-${id}`}
      title={aviso ? `${label} · ${aviso} ${aviso === 1 ? "pendência" : "pendências"}` : label}
      onClick={() => useLayout.getState().setArea(id)}
    >
      <I size={17} strokeWidth={1.7} aria-hidden="true" />
      {wide && <span className="r-texto">{label}</span>}
      {wide && aviso ? <em>{aviso}</em> : null}
    </button>
  );
}

export function NavRail() {
  const wide = useLayout((s) => s.railWide);
  const avisos = useAvisos();
  return (
    <nav className={`rail ${wide ? "rail-larga" : "rail-estreita"}`} aria-label="Áreas">
      {NAV_GROUPS.map((g, i) => (
        <div key={i} className="rail-grupo">
          {g.titulo && <h3 className="rail-titulo" aria-hidden={!wide}>{g.titulo}</h3>}
          {g.itens.map((a) => (
            <RailItem key={a.id} {...a} aviso={avisos[a.id]} wide={wide} />
          ))}
        </div>
      ))}
      <span className="rail-gap" />
      <button
        className="ri rail-largura"
        aria-label={wide ? "Recolher barra lateral" : "Expandir barra lateral"}
        title={wide ? "Só ícones" : "Com nomes"}
        onClick={() => useLayout.getState().toggleRailWide()}
      >
        {wide ? <PanelLeftClose size={17} strokeWidth={1.7} aria-hidden="true" /> : <PanelLeftOpen size={17} strokeWidth={1.7} aria-hidden="true" />}
        {wide && <span className="r-texto">Só ícones</span>}
      </button>
      <RailItem id="settings" label="Configurações" icon={Settings} wide={wide} />
    </nav>
  );
}
