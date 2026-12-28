/**
 * Subagentes disponíveis: os definidos em arquivo (`.claude/agents`) e, em CLI
 * antiga, os embutidos que `claude agents --json` ainda lista.
 *
 * A partir da CLI 2.1.358 esse comando devolve sessões, não subagentes — essas
 * vão para `SessoesCLI.tsx` e nunca entram aqui. É listagem local, sem token.
 *
 * Aparece na vista "Elenco", abaixo dos papéis que o Argus define (`Elenco.tsx`).
 */
import { useEffect, useState } from "react";
import { api, type CliAgent } from "@/api";
import { Card, Chip } from "@/ui";

export default function Disponiveis({ project }: { project?: string }) {
  const [lista, setLista] = useState<CliAgent[] | null>(null);
  const [erro, setErro] = useState<string | null>(null);

  useEffect(() => {
    let vivo = true;
    api.claudeAgentsList(project).then(
      (v) => vivo && setLista(v),
      (e: unknown) => vivo && setErro(String(e)),
    );
    return () => {
      vivo = false;
    };
  }, [project]);

  if (erro) return <p className="ui-empty">{erro}</p>;
  if (lista == null) return <p className="ui-empty">Perguntando à CLI…</p>;
  if (lista.length === 0) {
    return <p className="ui-empty">Nenhum subagente em arquivo (.claude/agents). A CLI atual lista sessões em `claude agents`, não subagentes.</p>;
  }

  return (
    <div className="sp">
      <Card title={<span className="sp-ct">Subagentes da CLI<em className="sp-sub">{lista.length} disponíveis</em></span>}>
        {lista.map((a) => (
          <div key={a.nome} className="sp-linha">
            <span className="sp-tipo ui-mono">{a.nome}</span>
            <span className="sp-resumo ellipsis" title={a.descricao}>
              {a.descricao || "sem descrição"}
            </span>
            <Chip title={a.de_arquivo ? "Definido num arquivo .claude/agents" : "Embutido na CLI"}>
              {a.de_arquivo ? "arquivo" : "embutido"}
            </Chip>
          </div>
        ))}
      </Card>
    </div>
  );
}
