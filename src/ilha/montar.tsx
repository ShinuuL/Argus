import React from "react";
import type { Root } from "react-dom/client";
import "@/styles/tokens.css";
import "./ilha.css";
import "./materiais.css";
import { applyVidro, storedVidro, VIDRO_KEY } from "@/store/vidro";
import Ilha from "./Ilha";
import { onIlhaQuadro } from "@/api/events";
import { ALFA_NEBULOSA, ILHA_KEY, lerConfig, TEMA_KEY, temaDoArgus } from "./config";

const LIVRES = ["--ilha-neb-1", "--ilha-neb-2", "--ilha-neb-fundo"] as const;

/**
 * Tokens da ilha. Vidro e Nebulosa seguem o tema do Argus, o VS Code (sempre)
 * ou as cores livres; o OLED tem tokens próprios e fica nos do Vidro. A principal grava no localStorage e esta janela
 * repinta pelo evento `storage`.
 */
function pintar(): void {
  const cfg = lerConfig();
  const raiz = document.documentElement;
  const tema = cfg.aparencia === "oled" ? "vidro" : cfg.cores === "vscode" ? "vscode" : temaDoArgus();
  raiz.dataset.theme = tema;
  applyVidro(tema, storedVidro());
  const [a1, a2, a3] = ALFA_NEBULOSA[cfg.intensidade];
  raiz.style.setProperty("--ilha-neb-a1", a1);
  raiz.style.setProperty("--ilha-neb-a2", a2);
  raiz.style.setProperty("--ilha-neb-a3", a3);
  for (const v of LIVRES) raiz.style.removeProperty(v);
  if (cfg.aparencia !== "oled" && cfg.cores === "livre") {
    raiz.style.setProperty("--ilha-neb-1", cfg.livres.c1);
    raiz.style.setProperty("--ilha-neb-2", cfg.livres.c2);
    // Fundo sempre escuro: o texto do tema continua com contraste AA.
    raiz.style.setProperty("--ilha-neb-fundo", `color-mix(in srgb, ${cfg.livres.fundo} 18%, var(--ilha-neb-escuro))`);
  }
}

export function montarIlha(root: Root): void {
  document.title = "Argus Ilha";
  pintar();
  window.addEventListener("storage", (e) => {
    if (e.key === VIDRO_KEY || e.key === TEMA_KEY || e.key === ILHA_KEY || e.key === null) pintar();
  });
  window.addEventListener("argus-ilha-config", pintar);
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
