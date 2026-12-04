import { fileURLToPath, URL } from "node:url";
import { relative } from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const RAIZ = fileURLToPath(new URL(".", import.meta.url));

/**
 * Plugin de Babel do modo "Apontar na tela" (`src/views/chat/apontar.ts`).
 *
 * Grava em cada elemento HTML do JSX de `src/` de onde ele veio:
 * `data-argus-src="src/areas/git/index.tsx:120:7"` e `data-argus-comp` com o
 * componente que o escreveu. É a ponte do elemento clicado para o código.
 *
 * Por que no build e não pelo fiber do React: o `_debugSource` só existe em
 * desenvolvimento e saiu no React 19, e o app instalado é o build de produção.
 * O atributo vale nos dois e não depende da versão do React.
 *
 * Só elementos de HTML/SVG (nome minúsculo): um componente recebe a prop e
 * nem sempre a repassa, o que encheria o console de aviso.
 */
function argusSrc({ types: t }: { types: any }) {
  const nomeDe = (p: any): string | null => {
    if (p.isFunctionDeclaration() || p.isFunctionExpression()) {
      if (p.node.id?.name) return p.node.id.name;
    }
    const pai = p.parentPath;
    if (pai?.isVariableDeclarator() && pai.node.id.type === "Identifier") return pai.node.id.name;
    // memo(function X() {}) / forwardRef((props, ref) => …) numa const
    if (pai?.isCallExpression()) {
      const decl = pai.parentPath;
      if (decl?.isVariableDeclarator() && decl.node.id.type === "Identifier") return decl.node.id.name;
    }
    return null;
  };
  return {
    name: "argus-src",
    visitor: {
      JSXOpeningElement(path: any, state: any) {
        const el = path.node;
        if (el.name.type !== "JSXIdentifier" || !/^[a-z]/.test(el.name.name) || !el.loc) return;
        const arquivo: string | undefined = state.filename;
        if (!arquivo) return;
        const rel = relative(RAIZ, arquivo).replace(/\\/g, "/");
        if (!rel.startsWith("src/")) return;
        if (el.attributes.some((a: any) => a.type === "JSXAttribute" && a.name?.name === "data-argus-src")) return;
        let comp: string | null = null;
        let fn = path.getFunctionParent();
        while (fn && !comp) {
          const n = nomeDe(fn);
          if (n && /^[A-Z]/.test(n)) comp = n;
          fn = fn.parentPath?.getFunctionParent();
        }
        el.attributes.push(t.jsxAttribute(t.jsxIdentifier("data-argus-src"), t.stringLiteral(`${rel}:${el.loc.start.line}:${el.loc.start.column + 1}`)));
        if (comp) el.attributes.push(t.jsxAttribute(t.jsxIdentifier("data-argus-comp"), t.stringLiteral(comp)));
      },
    },
  };
}

// Configuração do Vite para o Tauri: porta fixa (a mesma do `devUrl` em
// src-tauri/tauri.conf.json) e sem observar as pastas do Rust.
export default defineConfig({
  plugins: [react({ babel: { plugins: [argusSrc] } })],
  // "@/..." aponta para src/ (mesmo mapeamento de `paths` no tsconfig.json).
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  clearScreen: false,
  server: {
    // ARGUS_VITE_PORT troca a porta (ex.: duas instâncias de dev ao mesmo
    // tempo); passe o mesmo valor em `devUrl` com `tauri dev --config`.
    port: Number(process.env.ARGUS_VITE_PORT) || 1420,
    strictPort: true,
    host: "127.0.0.1",
    watch: { ignored: ["**/src-tauri/**", "**/crates/**", "**/target/**"] },
  },
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
    // Monaco e xterm são grandes por natureza; o app é local, sem download.
    chunkSizeWarningLimit: 4000,
  },
  worker: { format: "es" },
});
