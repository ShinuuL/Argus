/**
 * Mapa de qualidade do código (item 3.1 do pedido de melhorias).
 *
 * A varredura é determinística e roda no core (`argus_core::qualidade`): mesmo
 * código, mesmo mapa, sem opinião de IA. O desenho segue o visualizador de
 * referência (`visualizador.html`, cidade de blocos: base = tamanho, altura e
 * cor = quanto há de ruim), que roda isolado num `iframe` com os dados
 * injetados em `window.MAPA`.
 */
import { useMemo, useRef, useState, type ReactNode } from "react";
import { api, baseName, errorMessage, formatIntPt, samePath, type Path, type QualidadeAchado, type QualidadeArquitetura, type QualidadeMapa } from "@/api";
import { useApp } from "@/store";
import { useActiveContext } from "@/shell/useActiveContext";
import { Icon } from "@/shell/icons";
import { Empty } from "@/ui/components";
import visualizador from "./visualizador.html?raw";
import modelos from "./modelos-kenney.js?raw";
import "./qualidade.css";

/** Último mapa de cada pasta enquanto o app está aberto (trocar de aba não perde). */
const memoria = new Map<string, Varredura>();

/** O HTML do visualizador com os modelos e os dados embutidos. `<` vira `\u003c` no JSON para não fechar o script. */
export function htmlDoMapa(mapa: QualidadeMapa): string {
  const json = JSON.stringify(mapa).replace(/</g, "\\u003c");
  // Função no lugar do texto: `$&`, `$'` e `$$` num nome de arquivo ou rotina
  // seriam lidos como padrões de substituição e corromperiam o script.
  return visualizador
    .replace("<!--ARGUS:MODELOS-->", () => `<script>${modelos}</script>`)
    .replace("<!--ARGUS:DADOS-->", () => `<script>window.MAPA = ${json};</script>`);
}

function hora(ms: number): string {
  return new Date(ms).toLocaleTimeString("pt-BR", { hour: "2-digit", minute: "2-digit" });
}

type Varredura = { mapa: QualidadeMapa; quando: number };

/**
 * Estado da varredura do projeto aberto: o último mapa dele, se há varredura
 * em curso, erro e aviso. Trocar de projeto mostra o mapa guardado do outro.
 */
function useVarredura(project: string | null) {
  const [estado, setEstado] = useState<Varredura | null>(() => (project ? memoria.get(project) ?? null : null));
  // Varreduras em andamento, por pasta: trocar de projeto no meio não trava o botão do outro.
  const [emCurso, setEmCurso] = useState<ReadonlySet<string>>(() => new Set());
  const rodando = !!project && emCurso.has(project);
  const atual = useRef(project);
  atual.current = project;
  const [erro, setErro] = useState<string | null>(null);
  const [aviso, setAviso] = useState<string | null>(null);

  // Trocou de projeto: mostra o mapa dele, se já houver.
  const [visto, setVisto] = useState(project);
  if (visto !== project) {
    setVisto(project);
    setEstado(project ? memoria.get(project) ?? null : null);
    setErro(null);
    setAviso(null);
  }

  const varrer = async () => {
    if (!project) return;
    const alvo = project;
    setEmCurso((s) => new Set(s).add(alvo));
    setErro(null);
    setAviso(null);
    try {
      const mapa = await api.qualidadeVarrer(alvo);
      const novo = { mapa, quando: Date.now() };
      memoria.set(alvo, novo);
      // Só mostra se o usuário ainda está no mesmo projeto; senão fica guardado para quando voltar.
      if (atual.current === alvo) setEstado(novo);
    } catch (e) {
      if (atual.current === alvo) setErro(errorMessage(e));
    } finally {
      setEmCurso((s) => {
        const n = new Set(s);
        n.delete(alvo);
        return n;
      });
    }
  };

  const exportar = async () => {
    if (!estado || !project) return;
    try {
      const caminho = await api.htmlSalvar("Exportar o mapa de qualidade", `mapa-qualidade-${baseName(project)}.html`, htmlDoMapa(estado.mapa));
      if (caminho) setAviso(`Mapa salvo em ${caminho}`);
    } catch (e) {
      setErro(errorMessage(e));
    }
  };

  return { estado, rodando, erro, aviso, varrer, exportar };
}

/** Valor do seletor que abre o diálogo de pasta. */
const OUTRA = "\u0000outra";

/**
 * Qual pasta varrer: por padrão a do projeto ativo; o seletor troca para
 * qualquer projeto da raiz ou qualquer pasta do disco. A escolha vale até o
 * usuário voltar ao projeto ativo.
 */
export function SeletorPasta({ pasta, ativo, onEscolher }: { pasta: Path | null; ativo: Path | null; onEscolher: (p: Path | null) => void }) {
  const projetos = useApp((s) => s.projects);
  const [erro, setErro] = useState<string | null>(null);
  const foraDaLista = pasta && !projetos.some((p) => samePath(p.path, pasta)) ? pasta : null;
  const escolher = (v: string) => {
    if (v !== OUTRA) return onEscolher(ativo && samePath(v, ativo) ? null : v);
    api.qualidadeEscolherPasta().then(
      (p) => {
        setErro(null);
        if (p) onEscolher(ativo && samePath(p, ativo) ? null : p);
      },
      (e) => setErro(errorMessage(e)),
    );
  };
  return (
    <select
      className="qm-pasta"
      value={pasta ?? ""}
      onChange={(e) => escolher(e.target.value)}
      aria-label="Pasta a varrer"
      title={erro ?? pasta ?? "Escolha a pasta a varrer"}
    >
      {!pasta && <option value="">Escolha uma pasta</option>}
      {foraDaLista && <option value={foraDaLista}>{baseName(foraDaLista)} (outra pasta)</option>}
      {projetos.map((p) => (
        <option key={p.path} value={p.path}>
          {baseName(p.path)}
          {ativo && samePath(p.path, ativo) ? " (ativo)" : ""}
        </option>
      ))}
      <option value={OUTRA}>Outra pasta…</option>
    </select>
  );
}

export function QualidadePage() {
  const { project: ativo } = useActiveContext();
  const [escolhida, setEscolhida] = useState<Path | null>(null);
  // Trocar o projeto ativo (na barra lateral ou pelo menu "Mapa de qualidade")
  // desfaz a escolha manual: quem pediu o mapa de um projeto quer ver aquele.
  const [ativoVisto, setAtivoVisto] = useState(ativo);
  if (ativoVisto !== ativo) {
    setAtivoVisto(ativo);
    setEscolhida(null);
  }
  const project = escolhida ?? ativo;
  const [arqAberta, setArqAberta] = useState(false);
  const { estado, rodando, erro, aviso, varrer, exportar } = useVarredura(project);
  const html = useMemo(() => (estado ? htmlDoMapa(estado.mapa) : ""), [estado]);
  const r = estado?.mapa.resumo;
  const arq = estado?.mapa.arquitetura;
  const seletor = <SeletorPasta pasta={project} ativo={ativo} onEscolher={setEscolhida} />;
  const info =
    r && estado
      ? `${formatIntPt(r.arquivos)} arquivos · ${formatIntPt(r.linhas)} linhas · varrido às ${hora(estado.quando)}`
      : null;

  if (!project) {
    return (
      <div className="qm-page" data-area="qualidade">
        <div className="qm-palco">
          <Empty icon={<Icon name="chart" size={22} />} title="Nenhum projeto aberto" action={seletor}>
            Escolha uma pasta para varrer o código dela. A varredura roda aqui mesmo, sem IA.
          </Empty>
        </div>
      </div>
    );
  }

  return (
    <div className="qm-page" data-area="qualidade">
      <div className="qm-palco">
        <Corpo estado={estado} html={html} nome={baseName(project)} rodando={rodando} onVarrer={() => void varrer()} seletor={seletor} />
        {estado && (
          <div className="qm-barra" role="toolbar" aria-label="Mapa de qualidade">
            {seletor}
            {info && (
              <span className="qm-info" title={info}>
                {info}
              </span>
            )}
            {arq && (
              <button
                type="button"
                className={`ui-btn g sm${arqAberta ? " on" : ""}`}
                aria-pressed={arqAberta}
                onClick={() => setArqAberta((v) => !v)}
                title="Documentos, skills, frontmatter e memória que faltam na arquitetura de pastas"
              >
                Arquitetura{arq.resumo.achados > 0 ? ` (${formatIntPt(arq.resumo.achados)})` : ""}
              </button>
            )}
            <button
              type="button"
              className="ui-btn g sm"
              onClick={() => void exportar()}
              title="Salva o mapa como um HTML que abre sozinho no navegador"
            >
              Exportar HTML
            </button>
            <button type="button" className="ui-btn sm" disabled={rodando} onClick={() => void varrer()}>
              {rodando ? "Varrendo…" : "Varrer de novo"}
            </button>
          </div>
        )}
        {arq && arqAberta && <PainelArquitetura arq={arq} onFechar={() => setArqAberta(false)} />}
        {(erro || aviso || (r && r.ignorados > 0)) && (
          <p className={`qm-faixa${erro ? " err" : ""}`} role={erro ? "alert" : "status"}>
            {erro ??
              aviso ??
              `${formatIntPt(r!.ignorados)} arquivos ficaram de fora: a varredura lê no máximo 4.000 por vez.`}
          </p>
        )}
      </div>
    </div>
  );
}

/** O mapa, o aviso de pasta sem código ou o convite para a primeira varredura. */
function Corpo({
  estado,
  html,
  nome,
  rodando,
  onVarrer,
  seletor,
}: {
  estado: Varredura | null;
  html: string;
  nome: string;
  rodando: boolean;
  onVarrer: () => void;
  seletor: ReactNode;
}) {
  if (estado && estado.mapa.units.length === 0) {
    return (
      <Empty icon={<Icon name="search" size={22} />} title="Nenhum arquivo de código encontrado" compact>
        A varredura lê Pascal, Python e linguagens de chaves (TypeScript, JavaScript, Rust, Java, C#, Go, C/C++, Kotlin, PHP).
        Pastas de dependência e de build ficam de fora.
      </Empty>
    );
  }
  if (estado) {
    return <iframe className="qm-frame" sandbox="allow-scripts" srcDoc={html} title={`Mapa de qualidade de ${nome}`} />;
  }
  return (
    <Empty
      icon={<Icon name="chart" size={22} />}
      title="Mapa de qualidade do código"
      action={
        <span className="qm-inicio-acoes">
          {seletor}
          <button type="button" className="ui-btn" disabled={rodando} onClick={onVarrer}>
            {rodando ? "Varrendo…" : "Varrer o código"}
          </button>
        </span>
      }
    >
      Mede cada rotina (tamanho, decisões, aninhamento) e procura SQL montado com texto, erro engolido, senha no código e TODOs.
      A conta é sempre a mesma para o mesmo código, sem opinião de IA.
      A varredura é local, sem IA.
    </Empty>
  );
}

const CATEGORIAS: { id: QualidadeAchado["categoria"]; rotulo: string }[] = [
  { id: "documento", rotulo: "Documentos do projeto" },
  { id: "projeto", rotulo: "Mapa do projeto no cofre" },
  { id: "skill", rotulo: "Skills" },
  { id: "frontmatter", rotulo: "Frontmatter" },
  { id: "memoria", rotulo: "Memória" },
];

/** Lista do que falta na arquitetura de pastas, por categoria, sobre o mapa. */
function PainelArquitetura({ arq, onFechar }: { arq: QualidadeArquitetura; onFechar: () => void }) {
  return (
    <aside className="qm-arq" aria-label="Arquitetura de pastas">
      <header>
        <strong>Arquitetura</strong>
        <span>
          {arq.resumo.achados === 0
            ? "nada faltando"
            : `${formatIntPt(arq.resumo.faltas)} faltas · ${formatIntPt(arq.resumo.avisos)} avisos`}
        </span>
        <button type="button" className="ui-btn g sm" onClick={onFechar} aria-label="Fechar painel de arquitetura">
          Fechar
        </button>
      </header>
      {arq.resumo.achados === 0 ? (
        <p className="qm-arq-ok">README, regras para agentes, pendências, skills, nota do projeto e frontmatter da memória estão no lugar.</p>
      ) : (
        CATEGORIAS.map(({ id, rotulo }) => {
          const itens = arq.achados.filter((a) => a.categoria === id);
          if (itens.length === 0) return null;
          return (
            <section key={id}>
              <h4>{rotulo}</h4>
              <ul>
                {itens.map((a) => (
                  <li key={`${a.caminho}|${a.mensagem}`} className={a.nivel}>
                    <span className="qm-arq-msg">{a.mensagem}</span>
                    <code title={a.caminho}>{a.caminho}</code>
                  </li>
                ))}
              </ul>
            </section>
          );
        })
      )}
    </aside>
  );
}
