import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Icon } from "@/shell/icons";
import { Seg } from "@/ui/components";
import {
  EDITOR_DEFAULTS,
  EDITOR_LIMITS,
  effectiveEditor,
  projectLayer,
  useApp,
  useEditorSettings,
  useTheme,
  useWorkbench,
  type EditorKey,
  type EditorSettings,
} from "@/store";
import "./editorSettings.css";

/**
 * Configurações do editor numa janela sobre o editor (Ctrl+,). Duas camadas:
 * "Todos os projetos" (global) e "Este projeto" (`.argus/editor.json`, vence o
 * global). Cada mudança grava na hora; "Restaurar padrão" tira o valor da camada.
 */

type CatId = "uso" | "texto" | "arquivos" | "format" | "visual" | "cursor";

const CATS: { id: CatId; nome: string }[] = [
  { id: "uso", nome: "Mais usadas" },
  { id: "texto", nome: "Texto" },
  { id: "arquivos", nome: "Arquivos" },
  { id: "format", nome: "Formatação" },
  { id: "visual", nome: "Aparência" },
  { id: "cursor", nome: "Cursor e rolagem" },
];

type Opt = [string, string];

interface Def {
  key: EditorKey;
  cats: CatId[];
  grupo: string;
  nome: string;
  desc: ReactNode;
  /** Texto pesquisável (descrição sem marcação e o nome no VS Code). */
  busca: string;
  tipo: "num" | "txt" | "sel" | "chk";
  opts?: Opt[];
  /** Só vale quando outra configuração tem este valor (aparece apagada fora disso). */
  dep?: [EditorKey, string];
  placeholder?: string;
}

const DEFS: Def[] = [
  {
    key: "fontSize",
    cats: ["uso", "texto"],
    grupo: "Editor",
    nome: "Tamanho da fonte",
    desc: "Tamanho da fonte do código, em pixels. Vazio segue a fonte do código escolhida em Aparência.",
    busca: "font size fonte pixels",
    tipo: "num",
  },
  {
    key: "fontFamily",
    cats: ["uso", "texto"],
    grupo: "Editor",
    nome: "Família da fonte",
    desc: "Fontes em ordem de preferência, separadas por vírgula. Vazio usa a fonte padrão do editor.",
    busca: "font family fonte",
    tipo: "txt",
    placeholder: "Cascadia Mono, Consolas, monospace",
  },
  {
    key: "autoSave",
    cats: ["uso", "arquivos"],
    grupo: "Arquivos",
    nome: "Salvar automaticamente",
    desc: "Quando os arquivos alterados são gravados sem Ctrl+S.",
    busca: "auto save salvar automatico gravar",
    tipo: "sel",
    opts: [
      ["off", "Desligado"],
      ["afterDelay", "Depois de uma pausa"],
      ["onFocusChange", "Ao trocar de aba ou de painel"],
      ["onWindowChange", "Ao sair da janela"],
    ],
  },
  {
    key: "autoSaveDelay",
    cats: ["arquivos"],
    grupo: "Arquivos",
    nome: "Pausa do salvamento automático",
    desc: (
      <>
        Milissegundos sem digitar antes de gravar. Só vale com <code>Depois de uma pausa</code>.
      </>
    ),
    busca: "auto save delay pausa milissegundos",
    tipo: "num",
    dep: ["autoSave", "afterDelay"],
  },
  {
    key: "formatOnSave",
    cats: ["uso", "format"],
    grupo: "Formatação",
    nome: "Formatar ao salvar",
    desc: (
      <>
        Formata o arquivo ao gravar com Ctrl+S ou quando o editor perde o foco. Usa o formatador embutido do editor (TypeScript, JavaScript,
        JSON, CSS e HTML); outras linguagens são gravadas como estão. Gravar por pausa, ao trocar de arquivo no mesmo painel ou ao sair da
        janela não formata.
      </>
    ),
    busca: "format on save formatar salvar formatador prettier",
    tipo: "chk",
  },
  {
    key: "tabSize",
    cats: ["texto", "format"],
    grupo: "Editor",
    nome: "Tamanho da tabulação",
    desc: "Quantos espaços uma tabulação ocupa.",
    busca: "tab size tabulacao indentacao espacos",
    tipo: "num",
  },
  {
    key: "insertSpaces",
    cats: ["texto", "format"],
    grupo: "Editor",
    nome: "Inserir espaços",
    desc: "Tab insere espaços em vez do caractere de tabulação.",
    busca: "insert spaces espacos tab",
    tipo: "chk",
  },
  {
    key: "detectIndentation",
    cats: ["texto", "format"],
    grupo: "Editor",
    nome: "Detectar indentação",
    desc: "Usa a indentação do próprio arquivo quando ele já tem uma; as duas de cima valem para arquivo novo ou sem indentação.",
    busca: "detect indentation indentacao detectar",
    tipo: "chk",
  },
  {
    key: "wordWrap",
    cats: ["uso", "texto"],
    grupo: "Editor",
    nome: "Quebra de linha",
    desc: "Como linhas longas aparecem.",
    busca: "word wrap quebra linha longa",
    tipo: "sel",
    opts: [
      ["off", "Sem quebra"],
      ["on", "Na largura da janela"],
      ["wordWrapColumn", "Na coluna 80"],
      ["bounded", "O que vier primeiro"],
    ],
  },
  {
    key: "minimap",
    cats: ["visual"],
    grupo: "Aparência",
    nome: "Minimapa",
    desc: "Mostra a miniatura do arquivo à direita.",
    busca: "minimap minimapa miniatura",
    tipo: "chk",
  },
  {
    key: "lineNumbers",
    cats: ["visual"],
    grupo: "Aparência",
    nome: "Números de linha",
    desc: "Numeração na margem esquerda.",
    busca: "line numbers numeros linha margem relativos",
    tipo: "sel",
    opts: [
      ["on", "Absolutos"],
      ["relative", "Relativos ao cursor"],
      ["off", "Escondidos"],
    ],
  },
  {
    key: "renderWhitespace",
    cats: ["visual"],
    grupo: "Aparência",
    nome: "Espaços visíveis",
    desc: "Desenha pontos e setas nos espaços e tabulações.",
    busca: "render whitespace espacos visiveis tabulacao",
    tipo: "sel",
    opts: [
      ["none", "Nunca"],
      ["selection", "Só na seleção"],
      ["trailing", "Só os do fim da linha"],
      ["all", "Sempre"],
    ],
  },
  {
    key: "bracketGuides",
    cats: ["visual"],
    grupo: "Aparência",
    nome: "Colchetes coloridos e guias",
    desc: "Pinta cada nível de colchetes de uma cor e liga o par do bloco atual com uma linha.",
    busca: "bracket pair colorization guides colchetes guias",
    tipo: "chk",
  },
  {
    key: "fontLigatures",
    cats: ["visual", "texto"],
    grupo: "Aparência",
    nome: "Ligaduras",
    desc: (
      <>
        Junta sequências como <code>=&gt;</code> e <code>!==</code> num só desenho, se a fonte tiver.
      </>
    ),
    busca: "font ligatures ligaduras",
    tipo: "chk",
  },
  {
    key: "cursorStyle",
    cats: ["cursor"],
    grupo: "Cursor",
    nome: "Estilo do cursor",
    desc: "Formato do cursor de texto.",
    busca: "cursor style estilo bloco linha",
    tipo: "sel",
    opts: [
      ["line", "Linha"],
      ["block", "Bloco"],
      ["underline", "Sublinhado"],
    ],
  },
  {
    key: "cursorBlinking",
    cats: ["cursor"],
    grupo: "Cursor",
    nome: "Piscar do cursor",
    desc: "Animação do cursor.",
    busca: "cursor blinking piscar animacao",
    tipo: "sel",
    opts: [
      ["blink", "Pisca"],
      ["smooth", "Suave"],
      ["phase", "Esmaece"],
      ["solid", "Fixo"],
    ],
  },
  {
    key: "smoothScrolling",
    cats: ["cursor"],
    grupo: "Rolagem",
    nome: "Rolagem suave",
    desc: "Anima a rolagem do editor.",
    busca: "smooth scrolling rolagem suave",
    tipo: "chk",
  },
];

const norm = (s: string) =>
  s
    .normalize("NFD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase();

/** Destaca o trecho buscado no nome. */
function Marca({ text, q }: { text: string; q: string }) {
  const i = q ? norm(text).indexOf(norm(q)) : -1;
  if (i < 0) return <>{text}</>;
  return (
    <>
      {text.slice(0, i)}
      <mark>{text.slice(i, i + q.length)}</mark>
      {text.slice(i + q.length)}
    </>
  );
}

const baseName = (p: string) => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? p;

/** Campo de número que só grava ao confirmar (Enter ou sair), dentro da faixa. */
function NumberField({ id, value, placeholder, limits, onCommit }: { id: string; value: number | null; placeholder?: string; limits: [number, number]; onCommit(v: number | undefined): void }) {
  const [text, setText] = useState(value == null ? "" : String(value));
  useEffect(() => setText(value == null ? "" : String(value)), [value]);
  const commit = () => {
    const t = text.trim();
    if (t === "") return onCommit(undefined);
    const n = Number(t);
    if (!Number.isFinite(n) || n < limits[0] || n > limits[1]) {
      setText(value == null ? "" : String(value));
      return;
    }
    onCommit(Math.round(n));
  };
  return (
    <input
      id={id}
      className="es-num"
      type="number"
      inputMode="numeric"
      min={limits[0]}
      max={limits[1]}
      value={text}
      placeholder={placeholder}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
    />
  );
}

/** Campo de texto que grava ao confirmar. */
function TextField({ id, value, placeholder, onCommit }: { id: string; value: string; placeholder?: string; onCommit(v: string | undefined): void }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const commit = () => (text.trim() === value ? undefined : onCommit(text.trim() === "" ? undefined : text.trim()));
  return (
    <input
      id={id}
      className="es-txt"
      type="text"
      spellCheck={false}
      value={text}
      placeholder={placeholder}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
    />
  );
}

type Scope = "global" | "proj";

export function EditorSettingsDialog() {
  const open = useEditorSettings((s) => s.dialogOpen);
  if (!open) return null;
  return <Dialog />;
}

function Dialog() {
  const st = useEditorSettings();
  const codeFont = useTheme((s) => s.codeFont);
  const project = st.dialogProject;
  const projectKnown = useApp((s) => (project ? s.projects.some((p) => p.path === project) : false));
  const [scope, setScope] = useState<Scope>("global");
  const [cat, setCat] = useState<CatId>("uso");
  const [q, setQ] = useState("");
  const [salvo, setSalvo] = useState(false);
  const titleId = useId();
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const boxRef = useRef<HTMLDivElement>(null);

  // Foco na busca ao abrir; ao fechar, volta para onde estava.
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    searchRef.current?.focus();
    return () => before?.focus?.();
  }, []);

  const proj = scope === "proj" && project != null;
  const layer = proj ? projectLayer(project, st) : st.global;
  // Global mostra padrão + global; projeto mostra o valor final, como o editor usa.
  const valores: EditorSettings = proj ? effectiveEditor(project, st) : { ...EDITOR_DEFAULTS, ...st.global };

  const set = <K extends EditorKey>(key: K, value: EditorSettings[K] | undefined) => {
    if (proj) st.setProject(project!, key, value);
    else st.setGlobal(key, value);
    setSalvo(true);
  };
  useEffect(() => {
    if (!salvo) return;
    const t = setTimeout(() => setSalvo(false), 1200);
    return () => clearTimeout(t);
  }, [salvo, st.global, st.projects]);

  const busca = norm(q.trim());
  const casa = (d: Def) => norm(`${d.nome} ${d.grupo} ${d.busca}`).includes(busca);
  const visiveis = busca ? DEFS.filter(casa) : DEFS.filter((d) => d.cats.includes(cat));
  const contagem = useMemo(() => Object.fromEntries(CATS.map((c) => [c.id, DEFS.filter((d) => d.cats.includes(c.id) && (!busca || casa(d))).length])), [busca]); // eslint-disable-line react-hooks/exhaustive-deps
  const alteradas = (c: CatId) => DEFS.some((d) => d.cats.includes(c) && d.key in layer);
  const nAlteradas = Object.keys(layer).length;

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      if (q) setQ("");
      else st.closeDialog();
      return;
    }
    // Tab preso na janela.
    if (e.key === "Tab" && boxRef.current) {
      const f = [...boxRef.current.querySelectorAll<HTMLElement>("button:not([disabled]), input, select, [tabindex='0']")].filter((el) => el.offsetParent !== null);
      if (f.length === 0) return;
      const first = f[0];
      const last = f[f.length - 1];
      if (e.shiftKey && document.activeElement === first) (e.preventDefault(), last.focus());
      else if (!e.shiftKey && document.activeElement === last) (e.preventDefault(), first.focus());
    }
  };

  const abrirJson = () => {
    if (!project) return;
    const sep = project.includes("\\") && !project.includes("/") ? "\\" : "/";
    useWorkbench.getState().openFile(`${project.replace(/[\\/]+$/, "")}${sep}.argus${sep}editor.json`);
    st.closeDialog();
  };

  return (
    <div className="es-scrim" onMouseDown={(e) => e.target === e.currentTarget && st.closeDialog()}>
      <div ref={boxRef} className="es-modal" role="dialog" aria-modal="true" aria-labelledby={titleId} onKeyDown={onKeyDown}>
        <header className="es-head">
          <h2 id={titleId} className="es-title">
            <Icon name="sliders" size={15} />
            Configurações do editor
          </h2>
          <div className="es-actions">
            {proj && nAlteradas > 0 && (
              <button type="button" className="es-ico" title="Abrir .argus/editor.json" aria-label="Abrir .argus/editor.json deste projeto" onClick={abrirJson}>
                <Icon name="fileText" size={15} />
              </button>
            )}
            <button type="button" className="es-ico" title="Fechar (Esc)" aria-label="Fechar" onClick={() => st.closeDialog()}>
              <Icon name="close" size={15} />
            </button>
          </div>
        </header>

        <div className="es-bar">
          <label className="es-search">
            <Icon name="search" size={14} />
            <input ref={searchRef} type="search" value={q} onChange={(e) => setQ(e.target.value)} placeholder="Buscar configuração (também pelo nome no VS Code)" aria-label="Buscar configuração" />
          </label>
          {busca && (
            <span className="es-count" aria-live="polite">
              {visiveis.length} de {DEFS.length}
            </span>
          )}
          {project && projectKnown ? (
            <Seg<Scope>
              label="Onde vale"
              value={scope}
              onChange={setScope}
              options={[
                { value: "global", label: "Todos os projetos" },
                { value: "proj", label: `Este projeto (${baseName(project)})` },
              ]}
            />
          ) : (
            <span className="es-count" title="Abra um arquivo de um projeto ou selecione um projeto para configurar só ele">
              Todos os projetos
            </span>
          )}
        </div>

        <div className="es-body">
          <nav className="es-cats" aria-label="Categorias">
            {CATS.map((c) => (
              <button
                key={c.id}
                type="button"
                aria-current={!busca && c.id === cat ? "true" : undefined}
                onClick={() => {
                  setCat(c.id);
                  setQ("");
                  listRef.current?.scrollTo({ top: 0 });
                }}
              >
                <span>{c.nome}</span>
                {busca ? <span className="es-n">{contagem[c.id]}</span> : alteradas(c.id) && <span className="es-mod" title="Tem valor alterado nesta camada" />}
              </button>
            ))}
          </nav>

          <div ref={listRef} className="es-list">
            <h3 className="es-h">{busca ? "Resultados" : CATS.find((c) => c.id === cat)!.nome}</h3>
            {visiveis.length === 0 ? (
              <div className="es-empty">
                <b>Nada com “{q.trim()}”</b>
                <span>Tente outro termo ou o nome em inglês do VS Code.</span>
                <button type="button" onClick={() => (setQ(""), searchRef.current?.focus())}>
                  Limpar busca
                </button>
              </div>
            ) : (
              visiveis.map((d) => (
                <Item key={d.key} d={d} q={q.trim()} valores={valores} layerHas={d.key in layer} proj={proj} codeFont={codeFont} onSet={set} />
              ))
            )}
          </div>
        </div>

        <footer className="es-foot">
          {st.error ? (
            <span className="es-erro" role="alert">
              {st.error}
            </span>
          ) : (
            <span className={salvo ? "es-salvo on" : "es-salvo"} aria-live="polite">
              {salvo ? "Salvo" : "Cada mudança é salva na hora"}
            </span>
          )}
          <span className="es-nota">{proj ? "Grava em .argus/editor.json deste projeto e vence o global" : "Vale para todos os projetos"}</span>
          <button
            type="button"
            className="es-link"
            disabled={nAlteradas === 0}
            onClick={() => {
              if (proj) st.resetProject(project!);
              else st.resetGlobal();
            }}
          >
            {proj ? "Restaurar tudo deste projeto" : "Restaurar tudo"}
          </button>
        </footer>
      </div>
    </div>
  );
}

function Item({
  d,
  q,
  valores,
  layerHas,
  proj,
  codeFont,
  onSet,
}: {
  d: Def;
  q: string;
  valores: EditorSettings;
  layerHas: boolean;
  proj: boolean;
  codeFont: number;
  onSet<K extends EditorKey>(key: K, value: EditorSettings[K] | undefined): void;
}) {
  const id = `es-${d.key}`;
  const v = valores[d.key];
  const off = d.dep ? valores[d.dep[0]] !== d.dep[1] : false;
  let controle: ReactNode = null;
  if (d.tipo === "num") {
    controle = (
      <NumberField
        id={id}
        value={d.key === "fontSize" ? (v as number | null) : (v as number)}
        placeholder={d.key === "fontSize" ? `${codeFont} (Aparência)` : undefined}
        limits={EDITOR_LIMITS[d.key] ?? [0, 9999]}
        onCommit={(n) => onSet(d.key, n as never)}
      />
    );
  } else if (d.tipo === "txt") {
    controle = <TextField id={id} value={String(v)} placeholder={d.placeholder} onCommit={(t) => onSet(d.key, t as never)} />;
  } else if (d.tipo === "sel") {
    controle = (
      <select id={id} className="es-sel" value={String(v)} onChange={(e) => onSet(d.key, (e.target.value === EDITOR_DEFAULTS[d.key] && !proj ? undefined : e.target.value) as never)}>
        {d.opts!.map(([k, l]) => (
          <option key={k} value={k}>
            {l}
          </option>
        ))}
      </select>
    );
  }
  const preview = d.key === "fontSize" || d.key === "fontFamily" || d.key === "fontLigatures";
  return (
    <div className={`es-item${layerHas ? " modified" : ""}${off ? " off" : ""}`}>
      <div className="es-row">
        {d.tipo === "chk" ? (
          <span className="es-name">
            {d.grupo}: <b>{<Marca text={d.nome} q={q} />}</b>
          </span>
        ) : (
          <label className="es-name" htmlFor={id}>
            {d.grupo}: <b>{<Marca text={d.nome} q={q} />}</b>
          </label>
        )}
        {proj && layerHas && <span className="es-tag">só neste projeto</span>}
        {layerHas && (
          <button type="button" className="es-link" onClick={() => onSet(d.key, undefined)}>
            Restaurar padrão
          </button>
        )}
      </div>
      {d.tipo === "chk" ? (
        <label className="es-check">
          <input type="checkbox" checked={Boolean(v)} onChange={(e) => onSet(d.key, (e.target.checked === EDITOR_DEFAULTS[d.key] && !proj ? undefined : e.target.checked) as never)} />
          <span>{d.desc}</span>
        </label>
      ) : (
        <>
          <div className="es-desc">{d.desc}</div>
          {controle}
        </>
      )}
      {preview && (
        <div
          className="es-preview"
          aria-hidden="true"
          style={{
            fontSize: `${valores.fontSize ?? codeFont}px`,
            fontFamily: valores.fontFamily.trim() || undefined,
            fontVariantLigatures: valores.fontLigatures ? "normal" : "none",
          }}
        >
          {"const total = itens.reduce((s, i) => s + i.preco, 0); // !== =>"}
        </div>
      )}
    </div>
  );
}
