import React from "react";
import type { Root } from "react-dom/client";
import "@/styles/tokens.css";
import "./ilha.css";
import { applyVidro, storedVidro, VIDRO_KEY } from "@/store/vidro";
import Ilha from "./Ilha";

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
  root.render(
    <React.StrictMode>
      <Ilha />
    </React.StrictMode>,
  );
}
