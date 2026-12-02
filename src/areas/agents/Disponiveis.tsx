/**
 * Subagentes que a CLI oferece.
 *
 * Os que vêm de arquivo (`.claude/agents`) o Argus já lê sozinho; os embutidos
 * só a CLI conhece, e sem perguntar a ela o elenco do Enxame parecia ser tudo
 * o que existe. É uma listagem local: nenhum token é gasto.
 *
 * Esta é a casa provisória da lista. Ela nasceu para o editor de elenco, que
 * ainda não existe — quando existir, é lá que ela deve aparecer ao lado dos
 * papéis que o Argus define.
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
    return <p className="ui-empty">A CLI instalada não informou subagentes.</p>;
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
