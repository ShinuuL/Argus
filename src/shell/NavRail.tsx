/**
 * Barra de ícones fixa (48 px, .rail do mockup): troca a área visível.
 * Configurações fica embaixo. "Agentes" não tem ícone próprio: abre pelo
 * inspetor da conversa ou pela paleta.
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
} from "lucide-react";
import { useLayout, type Area } from "@/store";

export const TOP: { id: Area; label: string; icon: LucideIcon }[] = [
  { id: "chat", label: "Conversas", icon: MessageSquare },
  // Pull requests abre a área; o git-branch ficava pesado embaixo e à esquerda,
  // torto ao lado dos ícones simétricos da barra.
  { id: "git", label: "Git", icon: GitPullRequestArrow },
  { id: "servers", label: "Servidores", icon: Server },
  { id: "devices", label: "Dispositivos", icon: Smartphone },
  { id: "metrics", label: "Métricas", icon: ChartColumn },
  { id: "terminal", label: "Terminal", icon: SquareTerminal },
  { id: "tasks", label: "Rotinas", icon: CalendarClock },
  // Pilha: trabalho que corre por baixo do que se vê.
  { id: "background", label: "Segundo plano", icon: Layers },
  // Rolo de registro: a trilha é cronológica e se lê de cima para baixo.
  { id: "audit", label: "Auditoria", icon: ScrollText },
  // Chave: credenciais num lugar só, trancadas.
  { id: "cofre", label: "Cofre", icon: KeyRound },
  // Mira: a varredura aponta onde olhar primeiro (mesmo ícone da aba antiga).
  { id: "qualidade", label: "Mapa de qualidade", icon: Crosshair },
  // Lixeira: apaga build, caches e logs do projeto.
  { id: "lixeira", label: "Lixeira", icon: Trash2 },
];

/** Ícone de cada área (o mesmo da barra), para a paleta Ctrl+K. */
export function areaIcon(id: Area): LucideIcon | undefined {
  if (id === "settings") return Settings;
  if (id === "agents") return Bot;
  return TOP.find((t) => t.id === id)?.icon;
}

function RailItem({ id, label, icon: I }: { id: Area; label: string; icon: LucideIcon }) {
  const on = useLayout((s) => s.area === id || (id === "chat" && s.area === "agents"));
  return (
    <button
      className={on ? "ri on" : "ri"}
      aria-current={on ? "page" : undefined}
      aria-label={label}
      data-ponte={`nav-${id}`}
      title={label}
      onClick={() => useLayout.getState().setArea(id)}
    >
      {/* 17 px abre o miolo dos anéis e das fendas (servidor, PR) sem engordar o traço. */}
      <I size={17} strokeWidth={1.7} aria-hidden="true" />
    </button>
  );
}

export function NavRail() {
  return (
    <nav className="rail" aria-label="Áreas">
      {TOP.map((a) => (
        <RailItem key={a.id} {...a} />
      ))}
      <span className="rail-gap" />
      <RailItem id="settings" label="Configurações" icon={Settings} />
    </nav>
  );
}
