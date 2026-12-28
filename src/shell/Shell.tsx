/**
 * Layout do app (docs/mockups/argus-telas.html):
 *
 *   barra superior (.tb)
 *   barra de ícones (48px) | área
 *   barra de status (.sb)
 *
 * A área "chat" (lista de sessões | workbench + terminal inferior | inspetor)
 * fica SEMPRE montada (escondida nas outras áreas) para preservar abas,
 * editores e processos dos terminais. Na área "terminal" o mesmo painel
 * inferior é expandido em tela cheia. As demais áreas montam
 * src/areas/<area>/index.tsx.
 */
import { useEffect, useRef, useState } from "react";
import { useApp, useLayout, useWorkbench } from "@/store";
import { AREA_VIEWS } from "@/areas/registry";
import SettingsArea from "@/areas/settings";
import TerminalArea from "@/areas/terminal";
import { InstallPrompt } from "@/views/deps";
import ProjectsView from "@/views/projects";
import WorkbenchView from "@/views/workbench";
import { Tooltips } from "./Tooltips";
import { BottomPanel } from "./BottomPanel";
import { CommandPalette } from "./CommandPalette";
import { EditorSettingsDialog } from "@/views/workbench/EditorSettings";
import { Icon } from "./icons";
import { NavRail } from "./NavRail";
import FocusStrip from "./FocusStrip";
import { RightPanel } from "./RightPanel";
import { Splash } from "./Splash";
import { StatusBar } from "./StatusBar";
import { TopBar } from "./TopBar";
import { useSyncActiveProject } from "./useActiveContext";
import { useGlobalShortcuts } from "./useGlobalShortcuts";

export function Shell() {
  const error = useApp((s) => s.error);
  const setError = useApp((s) => s.setError);
  const ready = useApp((s) => s.ready);
  const area = useLayout((s) => s.area);
  const leftOpen = useLayout((s) => s.leftOpen);
  const inspectorOpen = useLayout((s) => s.inspectorOpen);
  const ctx = useSyncActiveProject();
  useGlobalShortcuts();

  /*
   * Abertura: a janela do Tauri aparece com o shell já pintado, e antes ele
   * simplesmente estava lá — do preto para a interface inteira, num quadro.
   * Agora abre em dois tempos: o obturador em tela cheia (Splash) e, por baixo
   * do véu que some, o shell se montando (classe `boot`). Os marcos são os
   * mesmos do CSS em styles/shell.css. Tudo cai sozinho por tempo para que
   * montar uma área nova (trocar de tela) não reanime nada.
   */
  const [splashing, setSplashing] = useState(true);
  const [booting, setBooting] = useState(false);
  useEffect(() => {
    const ts = [
      window.setTimeout(() => setBooting(true), 820),
      window.setTimeout(() => setSplashing(false), 1140),
      window.setTimeout(() => setBooting(false), 1720),
    ];
    return () => ts.forEach(window.clearTimeout);
  }, []);

  // O app abre numa conversa nova: o chat é o lugar principal.
  useEffect(() => {
    if (!ready) return;
    const wb = useWorkbench.getState();
    if (wb.groups.every((g) => g.tabs.length === 0)) wb.openNewChat(useApp.getState().selected);
  }, [ready]);

  // Configurações não é mais uma área de tela cheia: ela abre como janela
  // flutuante por cima do que estava à vista (a área continua sendo o gatilho,
  // então barra de ícones, paleta e atalhos seguem funcionando).
  const foco = useLayout((s) => s.foco);
  const emConfig = area === "settings";
  // "chat" e "terminal" usam o layout da conversa; as demais vêm do registry.
  const Full = emConfig ? null : AREA_VIEWS[area];
  const chatVisible = area === "chat" || area === "terminal" || emConfig;
  const termFull = area === "terminal";

  return (
    // `data-area` é a área à vista, para a ponte de validação conferir que a
    // tela trocou de verdade. Sem isso um clique que não navegou passava por
    // bom: o roteiro só via que "algum" texto apareceu (ver src/dev/ponte.ts).
    <div className={[booting ? "shell boot" : "shell", foco && "foco"].filter(Boolean).join(" ")} data-area={area}>
      {splashing && <Splash />}
      <TopBar />
      {foco && <FocusStrip />}
      {error && (
        <div className="banner" role="alert">
          <Icon name="alert" size={15} />
          <span>
            <b>Erro: </b>
            {error}
          </span>
          <button title="Fechar aviso" aria-label="Fechar aviso" onClick={() => setError(null)}>
            <Icon name="close" size={13} />
          </button>
        </div>
      )}
      <div className="sh-body">
        {!foco && <NavRail />}
        <div className={termFull ? "sh-chat term-full" : "sh-chat"} hidden={!chatVisible}>
          {termFull && <TerminalArea />}
          <div className="sh-main">
            {!foco && leftOpen && !termFull && <ProjectsView />}
            <main className="wb-center">
              <div className="wb-area">
                <WorkbenchView />
              </div>
              {!foco && <BottomPanel />}
            </main>
            {!foco && inspectorOpen && !termFull && <RightPanel ctx={ctx} />}
          </div>
        </div>
        {Full && <Full />}
      </div>
      <StatusBar />
      <CommandPalette />
      <SettingsDialog />
      <EditorSettingsDialog />
      <InstallPrompt />
      <Tooltips />
    </div>
  );
}

/**
 * Configurações como janela flutuante: a área "settings" só a liga. Fechar
 * volta para a área que estava à vista antes (o app de trás não muda).
 */
function SettingsDialog() {
  const area = useLayout((s) => s.area);
  const aberto = area === "settings";
  const antes = useRef(area === "settings" ? "chat" : area);
  useEffect(() => {
    if (area !== "settings") antes.current = area;
  }, [area]);
  if (!aberto) return null;
  return <SettingsArea onClose={() => useLayout.getState().setArea(antes.current)} />;
}
