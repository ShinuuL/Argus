/**
 * Entrega de elementos apontados fora da janela do Argus (aba Prévia) à caixa
 * da conversa. A Prévia não tem a caixa à mão: ela fica no inspetor, e a caixa
 * dentro da sessão. Quem estiver com a conversa aberta assina pela chave dela
 * (`chatKey`): a tarefa, ou o rascunho de uma "Nova conversa" ainda sem tarefa.
 */
import type { ChatKey } from "./store";
import type { Apontado } from "./apontar";

export interface ApontadoDeFora {
  a: Apontado;
  /** Onde foi apontado, para o agente: "no app do projeto em http://localhost:5173/rota". */
  onde: string;
  /** Recorte já pronto, ou null sem ferramenta de captura. */
  foto: Blob | null;
}

type Ouvinte = (e: ApontadoDeFora) => void;
const ouvintes = new Map<ChatKey, Set<Ouvinte>>();

export function ouvirApontados(chave: ChatKey, fn: Ouvinte): () => void {
  const s = ouvintes.get(chave) ?? new Set<Ouvinte>();
  s.add(fn);
  ouvintes.set(chave, s);
  return () => {
    s.delete(fn);
    if (s.size === 0) ouvintes.delete(chave);
  };
}

/** false quando nenhuma caixa da conversa está aberta para receber. */
export function entregarApontado(chave: ChatKey, e: ApontadoDeFora): boolean {
  const s = ouvintes.get(chave);
  if (!s || s.size === 0) return false;
  // Uma caixa basta: duas abas da mesma conversa receberiam o anexo em dobro.
  const [primeiro] = s;
  primeiro(e);
  return true;
}
