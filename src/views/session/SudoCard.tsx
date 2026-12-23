/**
 * Comandos que precisam de `sudo` ou de administrador.
 *
 * O agente não roda esses comandos: `sudo` está na lista de nocivos e, num
 * turno sem terminal, não teria quem digitasse a senha. O aviso de sistema
 * (`SUDO_NOTE` no core) pede que ele escreva o comando num bloco
 * ```argus-sudo. Aqui o bloco vira um cartão: o usuário copia ou abre o comando
 * no terminal integrado, digita a senha lá e avisa o agente quando terminar.
 */
import { useState } from "react";
import type { Path } from "@/api";
import { useTerminals } from "@/store/terminals";
import { Icon } from "@/shell/icons";

const BLOCO = /```argus-sudo[^\n]*\n([\s\S]*?)\n?```/g;

/** Separa os blocos ```argus-sudo do texto. Cada bloco vira uma lista de comandos. */
export function splitSudoBlocks(text: string): { text: string; comandos: string[] } {
  const comandos: string[] = [];
  const sem = text.replace(BLOCO, (_, corpo: string) => {
    for (const linha of corpo.split("\n")) {
      const c = linha.trim();
      if (c && !c.startsWith("#")) comandos.push(c);
    }
    return "";
  });
  return comandos.length ? { text: sem.replace(/\n{3,}/g, "\n\n").trim(), comandos } : { text, comandos };
}

const NO_WINDOWS = typeof navigator !== "undefined" && /windows/i.test(navigator.userAgent);

/**
 * Comando para a aba de terminal: roda os comandos e deixa o shell aberto,
 * para o usuário ver a saída e responder ao que for perguntado.
 */
export function terminalCommand(comandos: string[]): { program: string; args: string[] } {
  const junto = comandos.map(comSudo).join(NO_WINDOWS ? "; " : " && ");
  if (NO_WINDOWS) return { program: "powershell.exe", args: ["-NoExit", "-Command", junto] };
  return { program: "bash", args: ["-c", `${junto}; echo; exec "\${SHELL:-bash}"`] };
}

/**
 * O bloco existe porque o comando precisa de sudo, mas o agente às vezes
 * escreve só `pacman -S htop` (visto num turno real em 03/12/2026). Sem o
 * prefixo, a aba de terminal falharia por permissão. No Windows não há sudo:
 * o comando vai como veio.
 */
export function comSudo(comando: string): string {
  if (NO_WINDOWS || /^(sudo|doas|pkexec|su)\b/.test(comando)) return comando;
  return `sudo ${comando}`;
}

async function copiar(texto: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(texto);
    return true;
  } catch {
    // sem permissão (ou sem a API) de área de transferência: cai no jeito antigo
    const ta = document.createElement("textarea");
    ta.value = texto;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    const ok = document.execCommand("copy");
    ta.remove();
    return ok;
  }
}

export function SudoCard({
  comandos,
  project,
  onDone,
}: {
  comandos: string[];
  project: Path | null;
  /** Avisa o agente que o usuário rodou. Ausente com o turno em andamento. */
  onDone?: (text: string) => Promise<void>;
}) {
  const [copiado, setCopiado] = useState<"ok" | "falha" | null>(null);
  const [aberto, setAberto] = useState(false);
  const [avisado, setAvisado] = useState(false);
  const texto = comandos.map(comSudo).join("\n");

  const abrir = () => {
    useTerminals.getState().open({ title: "sudo", cwd: project, command: { ...terminalCommand(comandos), cwd: project } });
    setAberto(true);
  };

  return (
    <div className="ses-sudo" role="group" aria-label="Comando para rodar no terminal">
      <div className="ses-sudo-head">
        <Icon name="terminal" size={13} />
        <span>{NO_WINDOWS ? "Precisa de administrador: rode você no terminal" : "Precisa de sudo: rode você no terminal"}</span>
      </div>
      <pre className="ses-sudo-cmd">{texto}</pre>
      <div className="ses-sudo-acts">
        <button type="button" className="primary" onClick={abrir}>
          {aberto ? "Abrir de novo no terminal" : "Abrir no terminal"}
        </button>
        <button
          type="button"
          onClick={() =>
            void copiar(texto).then((ok) => {
              setCopiado(ok ? "ok" : "falha");
              setTimeout(() => setCopiado(null), 1500);
            })
          }
        >
          {copiado === "ok" ? "Copiado" : copiado === "falha" ? "Falhou" : "Copiar"}
        </button>
        {onDone && (
          <button
            type="button"
            disabled={avisado}
            onClick={() => {
              setAvisado(true);
              void onDone("Rodei no terminal o comando com sudo que você pediu. Confira o resultado.").catch(() => setAvisado(false));
            }}
          >
            {avisado ? "Avisado" : "Já rodei"}
          </button>
        )}
      </div>
    </div>
  );
}
