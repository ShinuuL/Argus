/**
 * Registry das áreas em tela cheia.
 *
 * A Shell usa este mapa para montar a área visível; as abas do workbench usam
 * o mesmo mapa para abrir a tela inteira ao lado de uma conversa. Assim a lista
 * de áreas não fica duplicada e uma área nova só precisa ser registrada aqui.
 */
import type { ComponentType } from "react";
import type { Area } from "@/store/layout";
import Home from "./home";
import GitArea from "./git";
import ServersArea from "./servers";
import DevicesArea from "./devices";
import MetricsArea from "./metrics";
import TasksArea from "./tasks";
import AgentsArea from "./agents";
import AuditArea from "./audit";
import BackgroundArea from "./background";
import CofreArea from "./cofre";
import { QualidadePage } from "@/views/qualidade";
import LixeiraArea from "./lixeira";

/** "chat" e "terminal" têm layout próprio e não entram aqui. */
export const AREA_VIEWS: Partial<Record<Area, ComponentType>> = {
  home: Home,
  git: GitArea,
  servers: ServersArea,
  devices: DevicesArea,
  metrics: MetricsArea,
  tasks: TasksArea,
  background: BackgroundArea,
  audit: AuditArea,
  cofre: CofreArea,
  qualidade: QualidadePage,
  lixeira: LixeiraArea,
  // Configurações abre como janela flutuante (Shell › SettingsDialog), não como área.
  agents: AgentsArea,
};
