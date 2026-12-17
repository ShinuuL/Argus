/**
 * Área "Lixeira": acha saída de build, caches de ferramentas e logs da pasta
 * e apaga o que o usuário marcar. A regra de quem é lixo mora no core
 * (`argus_core::limpeza`), que também reconfere cada caminho antes de apagar.
 * Apagar é definitivo (não vai para a lixeira do sistema): por isso o botão
 * pede um segundo clique com o tamanho na frente.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { Trash2 } from "lucide-react";
import { api, baseName, errorMessage, formatBytesPt, formatIntPt, type Limpo, type Lixo, type LixoItem, type Path } from "@/api";
import { useActiveContext } from "@/shell/useActiveContext";
import { AreaHeader, Btn, Empty } from "@/ui";
import { SeletorPasta } from "@/views/qualidade";
import "./lixeira.css";

const ROTULO: Record<LixoItem["tipo"], string> = { build: "Build", cache: "Cache", log: "Log" };

export default function LixeiraArea() {
  const { project: ativo } = useActiveContext();
  const [escolhida, setEscolhida] = useState<Path | null>(null);
  const [ativoVisto, setAtivoVisto] = useState(ativo);
  if (ativoVisto !== ativo) {
    setAtivoVisto(ativo);
    setEscolhida(null);
  }
  const pasta = escolhida ?? ativo;

  const [lixo, setLixo] = useState<Lixo | null>(null);
  const [marcados, setMarcados] = useState<ReadonlySet<string>>(() => new Set());
  const [rodando, setRodando] = useState(false);
  const [confirmar, setConfirmar] = useState(false);
  const [erro, setErro] = useState<string | null>(null);
  const [feito, setFeito] = useState<Limpo | null>(null);
  const atual = useRef(pasta);
  atual.current = pasta;

  const varrer = async (alvo: Path | null = pasta) => {
    if (!alvo) return;
    setRodando(true);
    setErro(null);
    setConfirmar(false);
    try {
      const l = await api.lixeiraVarrer(alvo);
      if (atual.current !== alvo) return;
      setLixo(l);
      // Vem tudo marcado: a lista já é só o que pode sair.
      setMarcados(new Set(l.itens.map((i) => i.caminho)));
    } catch (e) {
      if (atual.current === alvo) setErro(errorMessage(e));
    } finally {
      setRodando(false);
    }
  };

  // Trocou de pasta: lista de novo (a procura só lê, é barata).
  useEffect(() => {
    setLixo(null);
    setFeito(null);
    void varrer(pasta);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pasta]);

  // O segundo clique vale por 5 s.
  useEffect(() => {
    if (!confirmar) return;
    const t = setTimeout(() => setConfirmar(false), 5000);
    return () => clearTimeout(t);
  }, [confirmar]);

  const escolhidos = useMemo(() => (lixo ? lixo.itens.filter((i) => marcados.has(i.caminho)) : []), [lixo, marcados]);
  const total = escolhidos.reduce((s, i) => s + i.bytes, 0);

  const limpar = async () => {
    if (!pasta || escolhidos.length === 0) return;
    if (!confirmar) return setConfirmar(true);
    setConfirmar(false);
    setRodando(true);
    setErro(null);
    try {
      const r = await api.lixeiraLimpar(
        pasta,
        escolhidos.map((i) => i.caminho),
      );
      setFeito(r);
    } catch (e) {
      setErro(errorMessage(e));
    } finally {
      setRodando(false);
    }
    await varrer(pasta);
  };

  const alternar = (c: string) =>
    setMarcados((s) => {
      const n = new Set(s);
      if (n.has(c)) n.delete(c);
      else n.add(c);
      return n;
    });
  const todos = !!lixo && lixo.itens.length > 0 && escolhidos.length === lixo.itens.length;
  const seletor = <SeletorPasta pasta={pasta} ativo={ativo} onEscolher={setEscolhida} />;

  return (
    <div className="lx-page" data-area="lixeira">
      <AreaHeader
        title="Lixeira"
        sub={lixo && lixo.itens.length > 0 ? `${formatIntPt(lixo.itens.length)} itens · ${formatBytesPt(lixo.bytes)}` : undefined}
        actions={
          <>
            {seletor}
            <Btn variant="ghost" small disabled={rodando || !pasta} onClick={() => void varrer()}>
              {rodando ? "Procurando…" : "Procurar de novo"}
            </Btn>
            <Btn variant="bad" small disabled={rodando || escolhidos.length === 0} onClick={() => void limpar()} data-ponte="lixeira-limpar">
              {confirmar ? `Apagar ${formatBytesPt(total)} de vez?` : `Limpar ${formatIntPt(escolhidos.length)}`}
            </Btn>
          </>
        }
      />
      {(erro || feito) && (
        <p className={`lx-faixa${erro ? " err" : ""}`} role={erro ? "alert" : "status"}>
          {erro ??
            `${formatIntPt(feito!.removidos)} itens apagados, ${formatBytesPt(feito!.bytes)} liberados.` +
              (feito!.erros.length ? ` Ficaram ${formatIntPt(feito!.erros.length)}: ${feito!.erros.join("; ")}` : "")}
        </p>
      )}
      <div className="lx-corpo">
        {!pasta ? (
          <Empty icon={<Trash2 size={22} aria-hidden="true" />} title="Nenhum projeto aberto" action={seletor}>
            Escolha uma pasta para procurar build, caches e logs.
          </Empty>
        ) : lixo && lixo.itens.length === 0 ? (
          <Empty icon={<Trash2 size={22} aria-hidden="true" />} title={`${baseName(pasta)} está limpo`}>
            Nenhuma pasta de build, cache ou arquivo .log fora do git.
          </Empty>
        ) : lixo ? (
          <table className="lx-tabela">
            <thead>
              <tr>
                <th className="lx-ck">
                  <input
                    type="checkbox"
                    aria-label="Marcar todos"
                    checked={todos}
                    onChange={() => setMarcados(todos ? new Set() : new Set(lixo.itens.map((i) => i.caminho)))}
                  />
                </th>
                <th>Caminho</th>
                <th>Tipo</th>
                <th className="num">Arquivos</th>
                <th className="num">Tamanho</th>
              </tr>
            </thead>
            <tbody>
              {lixo.itens.map((i) => (
                <tr key={i.caminho} className={marcados.has(i.caminho) ? "on" : undefined} onClick={() => alternar(i.caminho)}>
                  <td className="lx-ck">
                    <input
                      type="checkbox"
                      aria-label={`Marcar ${i.rel}`}
                      checked={marcados.has(i.caminho)}
                      onChange={() => alternar(i.caminho)}
                      onClick={(e) => e.stopPropagation()}
                    />
                  </td>
                  <td className="lx-rel" title={i.caminho}>
                    {i.rel}
                  </td>
                  <td>
                    <span className={`lx-tipo ${i.tipo}`}>{ROTULO[i.tipo]}</span>
                  </td>
                  <td className="num">{formatIntPt(i.arquivos)}</td>
                  <td className="num">{formatBytesPt(i.bytes)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <Empty icon={<Trash2 size={22} aria-hidden="true" />} title="Procurando…" compact />
        )}
        {lixo?.cortado && <p className="lx-nota">A lista parou em 500 itens. Limpe e procure de novo para ver o resto.</p>}
        <p className="lx-nota">
          Entram pastas de build com o manifesto ao lado (target com Cargo.toml, dist e build com package.json…), caches de ferramentas e
          arquivos .log. O que o git rastreia fica de fora. Apagar é definitivo.
        </p>
      </div>
    </div>
  );
}
