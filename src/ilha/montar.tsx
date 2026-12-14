import React from "react";
import type { Root } from "react-dom/client";
import "@/styles/tokens.css";
import "./ilha.css";
import { applyVidro, storedVidro, VIDRO_KEY } from "@/store/vidro";
import Ilha from "./Ilha";
import { onIlhaQuadro } from "@/api/events";

/**
 * A ilha usa sempre os tokens do Vidro (a aparência OLED sobrescreve os seus),
 * com a cor de fundo escolhida em Aparência. A principal grava a cor no
 * localStorage e esta janela repinta pelo evento `storage`.
 */
export function montarIlha(root: Root): void {
  document.documentElement.dataset.theme = "vidro";
  document.title = "Argus Ilha";
  const pintar = () => applyVidro("vidro", storedVidro());
  pintar();
  window.addEventListener("storage", (e) => {
    if (e.key === VIDRO_KEY || e.key === null) pintar();
  });
  seguirQuadro();
  root.render(
    <React.StrictMode>
      <Ilha />
    </React.StrictMode>,
  );
}

/**
 * Superfície de camada do Wayland (ver `camada.rs`): a janela cobre o monitor
 * e não se move; a "janela" da ilha vira o `#root`, posicionado e dimensionado
 * aqui. Fora da camada o evento nunca chega e o `#root` ocupa a janela.
 */
function seguirQuadro(): void {
  const raiz = document.getElementById("root");
  if (!raiz) return;
  void onIlhaQuadro((q) => {
    Object.assign(raiz.style, {
      position: "absolute",
      left: `${q.x}px`,
      top: `${q.y}px`,
      width: `${q.largura}px`,
      height: `${q.altura}px`,
    });
  });
}
