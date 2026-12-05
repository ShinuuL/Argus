/**
 * Editor do elenco do Enxame da conversa (`task_set_elenco`).
 *
 * Cada papel vira um subagente com nome fixo, terreno declarado e a instrução
 * de ler o mural (`crates/core/src/agents/elenco.rs`). O Argus não chama o
 * subagente: quem decide é o agente principal. O que esta tela define é quem
 * existe e o que cada um já sabe ao nascer.
 *
 * O elenco vale do próximo turno em diante (o `--agents` é argumento do
 * processo, então a CLI da conversa é reaberta) e vive enquanto o app está
 * aberto: de propósito, um brief retomado depois de reiniciar seguraria
 * terreno de subagente que não existe mais.
 */
import { useEffect, useMemo, useState } from "react";
import { api, errorMessage, type Papel, type TaskId } from "@/api";
import { Btn, Card, Chip } from "@/ui";
import Disponiveis from "./Disponiveis";

/** Mesma regra de `elenco::normalizar_nome` no core: é o nome que a CLI e o mural vão usar. */
export function normalizarNome(bruto: string): string | null {
  const ACENTOS: Record<string, string> = { á: "a", à: "a", â: "a", ã: "a", ä: "a", é: "e", ê: "e", ë: "e", í: "i", ï: "i", ó: "o", ô: "o", õ: "o", ö: "o", ú: "u", ü: "u", ç: "c" };
  let s = "";
  for (const ch of bruto.trim()) {
    let c = ch;
    if (/[A-Z]/.test(c)) c = c.toLowerCase();
    else if (ACENTOS[c]) c = ACENTOS[c];
    else if (!/[a-z0-9]/.test(c)) c = "-";
    if (c === "-" && (s === "" || s.endsWith("-"))) continue;
    s += c;
  }
  s = s.replace(/-+$/, "").slice(0, 32).replace(/-+$/, "");
  return s && !/^[0-9]/.test(s) ? s : null;
}

const VAZIO: Papel = { nome: "", descricao: "", arquivos: [], criterio: "" };

/** Arquivos digitados um por linha (ou separados por vírgula). */
function lerArquivos(texto: string): string[] {
  return texto
    .split(/[\n,]/)
    .map((s) => s.trim())
    .filter(Boolean);
}

export default function Elenco({ taskId, provider, project, busy }: { taskId: TaskId; provider: string; project?: string; busy: boolean }) {
  const [salvo, setSalvo] = useState<Papel[] | null>(null);
  const [papeis, setPapeis] = useState<Papel[]>([]);
  /** Texto cru dos arquivos por papel, para a vírgula e a quebra de linha não sumirem enquanto se digita. */
  const [arquivosTxt, setArquivosTxt] = useState<string[]>([]);
  const [erro, setErro] = useState<string | null>(null);
  const [gravando, setGravando] = useState(false);

  useEffect(() => {
    let vivo = true;
    api.taskElenco(taskId).then(
      (v) => {
        if (!vivo) return;
        setSalvo(v);
        setPapeis(v);
        setArquivosTxt(v.map((p) => p.arquivos.join("\n")));
      },
      (e: unknown) => vivo && setErro(errorMessage(e)),
    );
    return () => {
      vivo = false;
    };
  }, [taskId]);

  const nomes = papeis.map((p) => normalizarNome(p.nome));
  const problemas = useMemo(() => {
    const out: string[] = [];
    const vistos = new Set<string>();
    papeis.forEach((p, i) => {
      const n = nomes[i];
      const rot = p.nome.trim() || `papel ${i + 1}`;
      if (!n) out.push(`${rot}: o nome precisa ter letras e não pode começar por número.`);
      else if (vistos.has(n)) out.push(`@${n} aparece duas vezes; o segundo seria ignorado.`);
      if (n) vistos.add(n);
      if (!p.descricao.trim()) out.push(`${rot}: sem descrição, o agente principal não sabe quando chamá-lo.`);
    });
    return out;
  }, [papeis, nomes]);

  const mudou = salvo != null && JSON.stringify(salvo) !== JSON.stringify(papeis);
  const ehClaude = provider === "claude";

  const set = (i: number, campo: keyof Papel, valor: string) =>
    setPapeis((ps) => ps.map((p, j) => (j === i ? { ...p, [campo]: campo === "arquivos" ? lerArquivos(valor) : valor } : p)));

  const gravar = async (lista: Papel[]) => {
    setGravando(true);
    setErro(null);
    try {
      // O nome vai já normalizado: é o que a CLI recebe e o que o mural usa como menção.
      const limpa = lista.map((p) => ({ ...p, nome: normalizarNome(p.nome) ?? p.nome, descricao: p.descricao.trim(), criterio: p.criterio.trim() }));
      await api.taskSetElenco(taskId, limpa);
      setSalvo(limpa);
      setPapeis(limpa);
      setArquivosTxt(limpa.map((p) => p.arquivos.join("\n")));
    } catch (e) {
      setErro(errorMessage(e));
    } finally {
      setGravando(false);
    }
  };

  if (salvo == null && !erro) return <p className="ui-empty">Carregando o elenco…</p>;

  return (
    <div className="sp el">
      <Card
        title={
          <span className="sp-ct">
            Elenco do Enxame
            <em className="sp-sub">{salvo && salvo.length > 0 ? `${salvo.length} ${salvo.length === 1 ? "papel ativo" : "papéis ativos"}` : "desligado"}</em>
          </span>
        }
        actions={
          <>
            {salvo && salvo.length > 0 && (
              <Btn variant="ghost" small disabled={gravando} onClick={() => void gravar([])} title="Volta aos subagentes da própria CLI no próximo turno">
                Desligar
              </Btn>
            )}
            <Btn small disabled={!mudou || problemas.length > 0 || gravando} onClick={() => void gravar(papeis)}>
              {gravando ? "Gravando…" : "Aplicar"}
            </Btn>
          </>
        }
      >
        <p className="ui-mut ui-sm el-nota">
          Cada papel vira um subagente com nome fixo, terreno de arquivos e a instrução de usar o mural. Quem decide chamá-lo é o agente principal.
          Vale a partir do próximo turno, reabre o processo da CLI desta conversa e dura enquanto o Argus estiver aberto.
          Cada subagente chamado é uma conversa a mais gastando cota.
        </p>
        {!ehClaude && (
          <p className="el-aviso ui-sm">
            Só o Claude Code recebe o elenco (opção <code>--agents</code>). Esta conversa usa {provider}: o elenco fica guardado, mas não chega à CLI.
          </p>
        )}
        {busy && mudou && <p className="el-aviso ui-sm">O turno atual continua com o elenco de antes; a mudança entra no próximo.</p>}

        {papeis.length === 0 && <p className="ui-empty">Nenhum papel. Sem elenco, a conversa usa os subagentes da CLI.</p>}

        {papeis.map((p, i) => (
          <fieldset key={i} className="el-papel">
            <div className="el-papel-h">
              <span className="el-num">{i + 1}</span>
              <b className={nomes[i] ? "el-mencao" : "el-mencao vazio"}>{nomes[i] ? `@${nomes[i]}` : "Papel sem nome"}</b>
              <Btn
                variant="ghost"
                small
                className="el-remover"
                title="Remover o papel"
                onClick={() => {
                  setPapeis((ps) => ps.filter((_, j) => j !== i));
                  setArquivosTxt((ts) => ts.filter((_, j) => j !== i));
                }}
              >
                Remover
              </Btn>
            </div>
            <div className="el-linha">
              <label className="el-campo el-nome">
                <span className="ui-sm">Nome</span>
                <input value={p.nome} placeholder="mural-core" onChange={(e) => set(i, "nome", e.target.value)} />
                <span className="ui-mut ui-sm">Letras, números e hífen</span>
              </label>
              <label className="el-campo">
                <span className="ui-sm">Quando chamar</span>
                <input value={p.descricao} placeholder="Mexe no mural e nos recados. Use quando a mudança tocar crates/core/src/mural.rs." onChange={(e) => set(i, "descricao", e.target.value)} />
              </label>
            </div>
            <div className="el-linha">
              <label className="el-campo">
                <span className="ui-sm">Terreno (um padrão por linha)</span>
                <textarea
                  rows={2}
                  className="ui-mono"
                  value={arquivosTxt[i] ?? ""}
                  placeholder={"crates/core/src/mural.rs\nsrc/views/agentmap/**"}
                  onChange={(e) => {
                    const v = e.target.value;
                    setArquivosTxt((ts) => ts.map((t, j) => (j === i ? v : t)));
                    set(i, "arquivos", v);
                  }}
                />
                <span className="ui-mut ui-sm">Vira o brief quando o subagente nasce: outro papel que declarar o mesmo terreno recebe o choque no mural.</span>
              </label>
              <label className="el-campo">
                <span className="ui-sm">Terminou quando</span>
                <textarea rows={2} value={p.criterio} placeholder="Testes do mural passam e o recado foi postado." onChange={(e) => set(i, "criterio", e.target.value)} />
              </label>
            </div>
          </fieldset>
        ))}

        <div className="el-rodape">
          <Btn
            variant="ghost"
            className="el-add"
            onClick={() => {
              setPapeis((ps) => [...ps, { ...VAZIO }]);
              setArquivosTxt((ts) => [...ts, ""]);
            }}
          >
            Adicionar papel
          </Btn>
          {mudou && <Chip tone="warn">não aplicado</Chip>}
        </div>
        {problemas.length > 0 && (
          <ul className="el-problemas ui-sm">
            {problemas.map((t) => (
              <li key={t}>{t}</li>
            ))}
          </ul>
        )}
        {erro && <p className="el-aviso ui-sm">{erro}</p>}
      </Card>
      <Disponiveis project={project} />
    </div>
  );
}
