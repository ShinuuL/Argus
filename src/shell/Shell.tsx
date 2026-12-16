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
import { useEffect, useState } from "react";
import { useApp, useLayout, useWorkbench } from "@/store";
import { AREA_VIEWS } from "@/areas/registry";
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

  // "chat" e "terminal" usam o layout da conversa; as demais vêm do registry.
  const Full = AREA_VIEWS[area];
  const chatVisible = area === "chat" || area === "terminal";
  const termFull = area === "terminal";

  return (
    // `data-area` é a área à vista, para a ponte de validação conferir que a
    // tela trocou de verdade. Sem isso um clique que não navegou passava por
    // bom: o roteiro só via que "algum" texto apareceu (ver src/dev/ponte.ts).
    <div className={booting ? "shell boot" : "shell"} data-area={area}>
      {splashing && <Splash />}
      <TopBar />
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
        <NavRail />
        <div className={termFull ? "sh-chat term-full" : "sh-chat"} hidden={!chatVisible}>
          {termFull && <TerminalArea />}
          <div className="sh-main">
            {leftOpen && !termFull && <ProjectsView />}
            <main className="wb-center">
              <div className="wb-area">
                <WorkbenchView />
              </div>
              <BottomPanel />
            </main>
            {inspectorOpen && !termFull && <RightPanel ctx={ctx} />}
          </div>
        </div>
        {Full && <Full />}
      </div>
      <StatusBar />
      <CommandPalette />
      <EditorSettingsDialog />
      <InstallPrompt />
      <Tooltips />
    </div>
  );
}
