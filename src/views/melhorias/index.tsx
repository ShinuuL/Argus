/**
 * Módulo de melhorias (item 3.2 do pedido): o usuário escreve os pedidos em
 * itens (tipo, problema ou objetivo, esperado), cola ou anexa prints, e o
 * Argus formata o texto para a IA. Exporta um HTML com tudo (imagens
 * embutidas) e importa esse mesmo HTML para continuar editando.
 *
 * O rascunho fica no `localStorage` enquanto couber; com muitos prints pode
 * não caber, e a tela avisa para exportar.
 */
import { useEffect, useMemo, useRef, useState, type ClipboardEvent, type DragEvent } from "react";
import { api, baseName, errorMessage } from "@/api";
import { useLayout, useWorkbench } from "@/store";
import { useActiveContext } from "@/shell/useActiveContext";
import { Icon } from "@/shell/icons";
import { AreaHeader } from "@/ui/components";
import {
  TIPOS,
  arquivoDoPrint,
  deHtml,
  docVazio,
  itemEmBranco,
  itemVazio,
  novoId,
  paraHtml,
  paraIA,
  printsNumerados,
  type Doc,
  type Item,
  type Print,
  type Tipo,
} from "./formato";
import "./melhorias.css";

const CHAVE = "argus.melhorias.rascunho";
/** Maior print aceito (o HTML leva a imagem inteira em base64). */
const PRINT_MAX = 8 * 1024 * 1024;

function lerRascunho(): Doc {
  try {
    const bruto = localStorage.getItem(CHAVE);
    if (bruto) {
      const d = JSON.parse(bruto) as Doc;
      if (Array.isArray(d.itens)) return d;
    }
  } catch {
    /* rascunho ilegível: começa do zero */
  }
  return docVazio();
}

function lerImagem(f: File): Promise<Print> {
  return new Promise((ok, falha) => {
    if (!f.type.startsWith("image/")) return falha(new Error(`${f.name || "O arquivo"} não é uma imagem.`));
    if (f.size > PRINT_MAX) return falha(new Error(`${f.name || "A imagem"} passa de 8 MB.`));
    const r = new FileReader();
    r.onload = () => ok({ id: novoId(), nome: f.name || "print.png", dataUrl: String(r.result), legenda: "" });
    r.onerror = () => falha(new Error(`Não consegui ler ${f.name || "a imagem"}.`));
    r.readAsDataURL(f);
  });
}

const imagensDe = (lista: DataTransferItemList | FileList | null): File[] => {
  if (!lista) return [];
  const arquivos: File[] = [];
  for (const it of Array.from(lista as ArrayLike<DataTransferItem | File>)) {
    const f = it instanceof File ? it : it.kind === "file" ? it.getAsFile() : null;
    if (f && f.type.startsWith("image/")) arquivos.push(f);
  }
  return arquivos;
};

export function MelhoriasPage() {
  const { project } = useActiveContext();
  const [doc, setDoc] = useState<Doc>(lerRascunho);
  const [aviso, setAviso] = useState<{ tom: "ok" | "err"; texto: string } | null>(null);
  const [semEspaco, setSemEspaco] = useState(false);
  const [vista, setVista] = useState<"ia" | "html">("ia");

  // Grava o rascunho a cada mudança (com uma folga para não gravar a cada tecla).
  useEffect(() => {
    const id = window.setTimeout(() => {
      try {
        localStorage.setItem(CHAVE, JSON.stringify(doc));
        setSemEspaco(false);
      } catch {
        setSemEspaco(true);
      }
    }, 400);
    return () => window.clearTimeout(id);
  }, [doc]);

  const texto = useMemo(() => paraIA(doc), [doc]);
  const html = useMemo(() => (vista === "html" ? paraHtml(doc) : ""), [doc, vista]);
  const totalPrints = doc.itens.reduce((n, i) => n + i.prints.length, 0);

  const mudarItem = (id: string, f: (i: Item) => Item) => setDoc((d) => ({ ...d, itens: d.itens.map((i) => (i.id === id ? f(i) : i)) }));
  const anexar = async (id: string, arquivos: File[]) => {
    if (!arquivos.length) return;
    try {
      const prints = await Promise.all(arquivos.map(lerImagem));
      mudarItem(id, (i) => ({ ...i, prints: [...i.prints, ...prints] }));
    } catch (e) {
      setAviso({ tom: "err", texto: errorMessage(e) });
    }
  };
  const mover = (id: string, delta: number) =>
    setDoc((d) => {
      const k = d.itens.findIndex((i) => i.id === id);
      const alvo = k + delta;
      if (k < 0 || alvo < 0 || alvo >= d.itens.length) return d;
      const itens = [...d.itens];
      [itens[k], itens[alvo]] = [itens[alvo], itens[k]];
      return { ...d, itens };
    });

  const exportar = async () => {
    try {
      const nome = `${(doc.titulo.trim() || "melhorias").replace(/[\\/:*?"<>|]+/g, "-").slice(0, 60)}.html`;
      const caminho = await api.htmlSalvar("Exportar melhorias", nome, paraHtml(doc));
      if (caminho) setAviso({ tom: "ok", texto: `Exportado em ${caminho}` });
    } catch (e) {
      setAviso({ tom: "err", texto: errorMessage(e) });
    }
  };
  const importar = async () => {
    try {
      const aberto = await api.htmlAbrir("Importar melhorias");
      if (!aberto) return;
      const novo = deHtml(aberto.conteudo);
      const temAlgo = doc.titulo.trim() || doc.contexto.trim() || doc.itens.some((i) => !itemEmBranco(i));
      if (temAlgo && !(await api.systemConfirm("Importar melhorias", "Trocar o que está no editor pelo conteúdo do arquivo?"))) return;
      setDoc(novo.itens.length ? novo : { ...novo, itens: [itemVazio()] });
      setAviso({ tom: "ok", texto: `Importado de ${baseName(aberto.caminho)}: ${novo.itens.length} itens.` });
    } catch (e) {
      setAviso({ tom: "err", texto: errorMessage(e) });
    }
  };
  const copiar = async () => {
    try {
      await navigator.clipboard.writeText(texto);
      setAviso({ tom: "ok", texto: totalPrints ? "Texto copiado. Os prints não vão pela área de transferência: use Mandar para a conversa." : "Texto copiado." });
    } catch (e) {
      setAviso({ tom: "err", texto: errorMessage(e) });
    }
  };
  const mandar = () => {
    let arquivos: File[];
    try {
      arquivos = printsNumerados(doc).map(({ nome, print }) => arquivoDoPrint(nome, print.dataUrl));
    } catch (e) {
      setAviso({ tom: "err", texto: `Um dos prints não pôde ser lido; tire-o e tente de novo. (${errorMessage(e)})` });
      return;
    }
    useWorkbench.getState().revealChat(project ?? null);
    // A aba da conversa precisa montar antes de receber o texto.
    window.setTimeout(() => useLayout.getState().insertInComposer(texto, arquivos), 0);
    setAviso({ tom: "ok", texto: `Texto${arquivos.length ? ` e ${arquivos.length} prints` : ""} na caixa da conversa. Confira e envie.` });
  };
  const limpar = async () => {
    if (!(await api.systemConfirm("Começar de novo", "Apagar o rascunho do editor? Exporte antes se quiser guardar."))) return;
    setDoc(docVazio());
  };

  return (
    <div className="mh-page" data-area="melhorias">
      <AreaHeader
        title="Melhorias"
        sub={`${doc.itens.length} ${doc.itens.length === 1 ? "item" : "itens"} · ${totalPrints} ${totalPrints === 1 ? "print" : "prints"}`}
        actions={
          <span className="mh-acoes">
            <button type="button" className="ui-btn g sm" onClick={() => void importar()} title="Abre um HTML exportado por este editor para continuar editando">
              Importar HTML
            </button>
            <button type="button" className="ui-btn g sm" onClick={() => void exportar()} title="Salva um HTML com o texto e os prints embutidos">
              Exportar HTML
            </button>
            <button type="button" className="ui-btn g sm" onClick={() => void limpar()}>
              Começar de novo
            </button>
          </span>
        }
      />
      {(aviso || semEspaco) && (
        <p className={`mh-faixa${aviso?.tom === "err" ? " err" : ""}`} role={aviso?.tom === "err" ? "alert" : "status"}>
          {aviso?.texto ?? "O rascunho passou do espaço do navegador (prints grandes): exporte o HTML para não perder."}
          {aviso && (
            <button type="button" className="mh-fechar" aria-label="Fechar aviso" onClick={() => setAviso(null)}>
              <Icon name="close" size={12} />
            </button>
          )}
        </p>
      )}
      <div className="mh-corpo">
        <section className="mh-editor" aria-label="Editor">
          <label className="mh-campo">
            <span>Título</span>
            <input value={doc.titulo} placeholder="Ex.: Argus: revisar, melhorar e corrigir" onChange={(e) => setDoc({ ...doc, titulo: e.target.value })} />
          </label>
          <label className="mh-campo">
            <span>Contexto</span>
            <textarea
              rows={3}
              value={doc.contexto}
              placeholder="O que é o projeto, para quem é o pedido, o que já foi tentado."
              onChange={(e) => setDoc({ ...doc, contexto: e.target.value })}
            />
          </label>
          {doc.itens.map((item, k) => (
            <ItemEditor
              key={item.id}
              item={item}
              n={k + 1}
              primeiro={k === 0}
              ultimo={k === doc.itens.length - 1}
              onMudar={(f) => mudarItem(item.id, f)}
              onAnexar={(arquivos) => void anexar(item.id, arquivos)}
              onMover={(d) => mover(item.id, d)}
              onRemover={() => setDoc((d) => ({ ...d, itens: d.itens.length > 1 ? d.itens.filter((i) => i.id !== item.id) : [itemVazio()] }))}
            />
          ))}
          <button type="button" className="ui-btn g mh-novo" onClick={() => setDoc((d) => ({ ...d, itens: [...d.itens, itemVazio(d.itens.at(-1)?.tipo)] }))}>
            <Icon name="plus" size={14} /> Novo item
          </button>
        </section>
        <section className="mh-saida" aria-label="Resultado">
          <div className="mh-saida-h">
            <div className="ui-seg" role="tablist" aria-label="Ver como">
              <button type="button" role="tab" aria-selected={vista === "ia"} className={vista === "ia" ? "on" : ""} onClick={() => setVista("ia")}>
                Texto para a IA
              </button>
              <button type="button" role="tab" aria-selected={vista === "html"} className={vista === "html" ? "on" : ""} onClick={() => setVista("html")}>
                HTML
              </button>
            </div>
            <span className="ui-sp" />
            <button type="button" className="ui-btn g sm" onClick={() => void copiar()}>
              Copiar texto
            </button>
            <button type="button" className="ui-btn sm" onClick={mandar} title="Põe o texto e os prints na caixa da conversa do projeto (não envia sozinho)">
              Mandar para a conversa
            </button>
          </div>
          {vista === "ia" ? (
            <pre className="mh-texto">{texto}</pre>
          ) : (
            <iframe className="mh-html" sandbox="" srcDoc={html} title="Prévia do HTML exportado" />
          )}
        </section>
      </div>
    </div>
  );
}

function ItemEditor({
  item,
  n,
  primeiro,
  ultimo,
  onMudar,
  onAnexar,
  onMover,
  onRemover,
}: {
  item: Item;
  n: number;
  primeiro: boolean;
  ultimo: boolean;
  onMudar: (f: (i: Item) => Item) => void;
  onAnexar: (arquivos: File[]) => void;
  onMover: (delta: number) => void;
  onRemover: () => void;
}) {
  const entrada = useRef<HTMLInputElement>(null);
  const [soltando, setSoltando] = useState(false);
  const colar = (e: ClipboardEvent) => {
    const imgs = imagensDe(e.clipboardData?.items ?? null);
    if (imgs.length) {
      e.preventDefault();
      onAnexar(imgs);
    }
  };
  const soltar = (e: DragEvent) => {
    e.preventDefault();
    setSoltando(false);
    onAnexar(imagensDe(e.dataTransfer?.files ?? null));
  };
  const rotProb = item.tipo === "bug" ? "Problema" : "Objetivo";
  return (
    <article
      className={`mh-item${soltando ? " soltando" : ""}`}
      onPaste={colar}
      onDragOver={(e) => {
        if (Array.from(e.dataTransfer.types).includes("Files")) {
          e.preventDefault();
          setSoltando(true);
        }
      }}
      onDragLeave={() => setSoltando(false)}
      onDrop={soltar}
      aria-label={`Item ${n}`}
    >
      <header className="mh-item-h">
        <span className="mh-num">{n}</span>
        <select value={item.tipo} aria-label="Tipo" onChange={(e) => onMudar((i) => ({ ...i, tipo: e.target.value as Tipo }))}>
          {TIPOS.map((t) => (
            <option key={t.id} value={t.id}>
              {t.rotulo}
            </option>
          ))}
        </select>
        <input className="mh-titulo" value={item.titulo} placeholder="Título curto do pedido" aria-label="Título do item" onChange={(e) => onMudar((i) => ({ ...i, titulo: e.target.value }))} />
        <button type="button" className="ui-btn g sm" disabled={primeiro} aria-label="Subir item" title="Subir" onClick={() => onMover(-1)}>
          <Icon name="chevronRight" size={12} className="mh-sobe" />
        </button>
        <button type="button" className="ui-btn g sm" disabled={ultimo} aria-label="Descer item" title="Descer" onClick={() => onMover(1)}>
          <Icon name="chevronDown" size={12} />
        </button>
        <button type="button" className="ui-btn g sm" aria-label="Remover item" title="Remover" onClick={onRemover}>
          <Icon name="trash" size={12} />
        </button>
      </header>
      <label className="mh-campo">
        <span>{rotProb}</span>
        <textarea rows={3} value={item.problema} placeholder={item.tipo === "bug" ? "O que acontece de errado e como reproduzir." : "O que a mudança deve resolver."} onChange={(e) => onMudar((i) => ({ ...i, problema: e.target.value }))} />
      </label>
      <label className="mh-campo">
        <span>Esperado</span>
        <textarea rows={2} value={item.esperado} placeholder="Como deve ficar quando estiver certo." onChange={(e) => onMudar((i) => ({ ...i, esperado: e.target.value }))} />
      </label>
      <div className="mh-prints">
        {item.prints.map((p) => (
          <figure key={p.id} className="mh-print">
            <img src={p.dataUrl} alt={p.legenda || p.nome} />
            <input value={p.legenda} placeholder="Legenda (opcional)" aria-label="Legenda do print" onChange={(e) => onMudar((i) => ({ ...i, prints: i.prints.map((x) => (x.id === p.id ? { ...x, legenda: e.target.value } : x)) }))} />
            <button type="button" className="mh-tirar" aria-label="Tirar print" title="Tirar print" onClick={() => onMudar((i) => ({ ...i, prints: i.prints.filter((x) => x.id !== p.id) }))}>
              <Icon name="close" size={12} />
            </button>
          </figure>
        ))}
        <button type="button" className="mh-anexar" onClick={() => entrada.current?.click()}>
          <Icon name="clip" size={14} />
          <span>Anexar print</span>
          <small>ou cole (Ctrl+V) e arraste aqui</small>
        </button>
        <input
          ref={entrada}
          type="file"
          accept="image/*"
          multiple
          hidden
          onChange={(e) => {
            onAnexar(imagensDe(e.target.files));
            e.target.value = "";
          }}
        />
      </div>
    </article>
  );
}
