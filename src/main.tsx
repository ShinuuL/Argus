import React from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "@fontsource-variable/geist/wght.css";

/*
 * A ilha flutuante carrega este mesmo bundle numa janela própria (rótulo
 * "ilha", ver src-tauri/src/commands/ilha.rs). Cada janela importa só o seu
 * CSS: o do shell pintaria o fundo da janela transparente da ilha.
 */
function rotulo(): string {
  try {
    return getCurrentWindow().label;
  } catch {
    return "main"; // fora do Tauri (vite puro, galeria)
  }
}

const root = ReactDOM.createRoot(document.getElementById("root") as HTMLElement);

if (rotulo() === "ilha") {
  void import("./ilha/montar").then(({ montarIlha }) => montarIlha(root));
} else if (rotulo() === "opcoes") {
  // Janela flutuante "Opções da conversa" (src-tauri/src/commands/opcoes.rs).
  void import("./opcoes/montar").then(({ montarOpcoes }) => montarOpcoes(root));
} else {
  void Promise.all([import("./App"), import("./dev/galeria"), import("./styles/index.css"), import("./ui/ui.css")]).then(
    ([{ default: App }, { instalarGaleria }]) => {
      // Antes do primeiro render, de propósito: as áreas disparam seus comandos no
      // efeito de montagem, e a galeria precisa já estar no caminho. Sem um cenário
      // escolhido pela ponte, esta linha não faz nada (ver src/dev/galeria.ts).
      instalarGaleria();
      root.render(
        <React.StrictMode>
          <App />
        </React.StrictMode>,
      );
    },
  );
}
