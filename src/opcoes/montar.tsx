import React from "react";
import type { Root } from "react-dom/client";
import "@/styles/index.css";
import "@/ui/ui.css";
import "@/views/session/session.css";
import "./opcoes.css";
// Aplica tema, acento e escala na importação, como na principal.
import "@/store/theme";
import { syncThemeFromStorage } from "@/store/theme";
import { ErrorBoundary } from "@/shell/ErrorBoundary";
import Janela from "./Janela";

/** Chaves do tema no localStorage: mudou na principal, esta janela reaplica ao vivo. */
const CHAVES_DO_TEMA = new Set([
  "argus.tema",
  "argus.acento",
  "argus.vidro.cor",
  "argus.escala",
  "argus.fonteCodigo",
]);

/**
 * Janela flutuante "Opções da conversa". As janelas têm a mesma origem: a
 * troca de tema na principal chega aqui pelo evento `storage`.
 */
export function montarOpcoes(root: Root): void {
  document.title = "Opções da conversa";
  window.addEventListener("storage", (e) => {
    if (e.key === null || CHAVES_DO_TEMA.has(e.key)) syncThemeFromStorage();
  });
  root.render(
    <React.StrictMode>
      <ErrorBoundary>
        <Janela />
      </ErrorBoundary>
    </React.StrictMode>,
  );
}
