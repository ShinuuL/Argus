/**
 * Ícones da interface: Lucide (lucide-react, licença ISC), importados um a um
 * para o tree-shaking. A API (Icon, IconName, toolIcon) é a mesma de quando os
 * ícones eram SVGs próprios: os arquivos que usam não mudam.
 */
import type { LucideIcon } from "lucide-react";
import { Clock,
  History,
  Archive,
  ArrowUp,
  AtSign,
  SquareSlash,
  TabletSmartphone,
  Bot,
  Brain,
  Circle,
  ChartColumn,
  Check,
  ChevronDown,
  ChevronRight,
  CircleAlert,
  CircleCheck,
  CircleDashed,
  CircleDot,
  Crosshair,
  CircleSlash,
  FoldVertical,
  Columns2,
  Eye,
  File,
  FileText,
  Folder,
  FolderOpen,
  FolderSearch,
  GitCompare,
  Globe,
  Hammer,
  LayoutGrid,
  ListChecks,
  ListFilter,
  ListTree,
  LoaderCircle,
  Minus,
  Copy,
  MessageSquare,
  Package,
  PanelLeft,
  PanelRight,
  Palette,
  Paperclip,
  Pencil,
  Play,
  Plus,
  RefreshCw,
  Repeat,
  Rows2,
  Search,
  Server,
  Settings,
  Shield,
  ShieldAlert,
  SlidersHorizontal,
  Smartphone,
  Square,
  SquareTerminal,
  TriangleAlert,
  User,
  Trash2,
  Maximize2,
  Wrench,
  X,
  Undo2,
  Quote,
  Sparkles,
  MessagesSquare,
  Bell,
} from "lucide-react";

const ICONS = {
  undo: Undo2,
  quote: Quote,
  sidebarLeft: PanelLeft,
  sidebarRight: PanelRight,
  terminal: SquareTerminal,
  plus: Plus,
  search: Search,
  folder: Folder,
  folderOpen: FolderOpen,
  collapse: FoldVertical,
  filter: ListFilter,
  sliders: SlidersHorizontal,
  chevronRight: ChevronRight,
  chevronDown: ChevronDown,
  chat: MessageSquare,
  grid: LayoutGrid,
  user: User,
  box: Package,
  chart: ChartColumn,
  phone: Smartphone,
  devices: TabletSmartphone,
  gear: Settings,
  clip: Paperclip,
  /** Botões da caixa de composição: comandos de barra e menção. */
  slash: SquareSlash,
  at: AtSign,
  /** "Melhorar pedido" (reescrita do rascunho) e a entrevista de briefing. */
  sparkles: Sparkles,
  interview: MessagesSquare,
  send: ArrowUp,
  stop: Square,
  file: File,
  diff: GitCompare,
  tree: ListTree,
  server: Server,
  wrench: Wrench,
  pencil: Pencil,
  eye: Eye,
  globe: Globe,
  bot: Bot,
  alert: TriangleAlert,
  check: Check,
  close: X,
  splitH: Columns2,
  splitV: Rows2,
  refresh: RefreshCw,
  shield: Shield,
  loop: Repeat,
  play: Play,
  hammer: Hammer,
  palette: Palette,
  // Botões da janela (barra de título própria)
  minus: Minus,
  maximize: Square,
  restore: Copy,
  // Conversa (linhas de ferramenta, raciocínio e tarefas)
  fileText: FileText,
  folderSearch: FolderSearch,
  listChecks: ListChecks,
  brain: Brain,
  circle: Circle,
  clock: Clock,
  bell: Bell,
  history: History,
  // Estados do agente (AgentState)
  spinner: LoaderCircle,
  circleCheck: CircleCheck,
  circleAlert: CircleAlert,
  circleDashed: CircleDashed,
  circleSlash: CircleSlash,
  circleDot: CircleDot,
  crosshair: Crosshair,
  shieldAlert: ShieldAlert,
  // Painel de agentes (tarefas em segundo plano)
  trash: Trash2,
  archive: Archive,
  expand: Maximize2,
} as const satisfies Record<string, LucideIcon>;

export type IconName = keyof typeof ICONS;

export interface IconProps {
  name: IconName;
  size?: number;
  /** Preenche em vez de traçar (ex.: botão Parar). */
  filled?: boolean;
  className?: string;
}

export function Icon({ name, size = 16, filled = false, className }: IconProps) {
  const Svg = ICONS[name];
  return (
    <Svg
      className={className ? `ic ${className}` : "ic"}
      size={size}
      strokeWidth={1.75}
      fill={filled ? "currentColor" : "none"}
      aria-hidden="true"
    />
  );
}

/**
 * Marca do Argus (o obturador de docs/icone/argus.svg) desenhada com
 * `currentColor`, para seguir o tema — inclusive a cor de destaque escolhida.
 *
 * Sem o quadrado de fundo: na barra superior ela está sobre a superfície do
 * app, e a moldura só engrossaria o desenho em 16 px. O arco de cima fica
 * opaco e os outros dois a 45%, que é a mesma hierarquia do ícone colorido.
 */
export function ArgusMark({ size = 16, className }: { size?: number; className?: string }) {
  return (
    <svg
      className={className ? `ic ${className}` : "ic"}
      width={size}
      height={size}
      viewBox="0 0 1024 1024"
      fill="none"
      aria-hidden="true"
    >
      <g stroke="currentColor" strokeWidth="120" strokeLinecap="round" strokeDasharray="400 1490">
        <circle cx="512" cy="512" r="300" strokeOpacity=".45" />
        <circle cx="512" cy="512" r="300" strokeOpacity=".45" transform="rotate(120 512 512)" />
        <circle cx="512" cy="512" r="300" transform="rotate(240 512 512)" />
      </g>
      <circle cx="512" cy="512" r="142" fill="currentColor" />
    </svg>
  );
}

/** Ícone de uma ferramenta do agente, pelo nome (Read, Edit, Bash, Grep, WebFetch, Agent...). */
export function toolIcon(tool: string): IconName {
  const t = tool.toLowerCase();
  if (/bash|shell|exec|command|terminal/.test(t)) return "terminal";
  if (/web|fetch|url|http/.test(t)) return "globe";
  if (/todo/.test(t)) return "listChecks";
  if (/edit|write|patch|apply|notebook/.test(t)) return "pencil";
  if (/read|view|cat|open/.test(t)) return "fileText";
  if (/glob|^ls$|list/.test(t)) return "folderSearch";
  if (/grep|search|find/.test(t)) return "search";
  if (/agent|task/.test(t)) return "bot";
  return "wrench";
}
