/**
 * Área "Cofre": duas gavetas em abas.
 *
 * Ferramenta: tokens de API e conexões de CLI, alcançável por MCP só por ação
 * (o segredo fica no Argus). Pessoal: senhas do usuário, outro arquivo, outra
 * senha, trancamento mais curto e nenhum caminho de agente.
 *
 * Trancado é o primeiro estado, sempre: a senha-mestra abre e o cofre tranca
 * sozinho (5 min na ferramenta, 2 min na pessoal; o laço roda no backend). O
 * segredo só aparece quando pedido, some sozinho em 60 s e nunca vira log.
 */
import { useCallback, useEffect, useState } from "react";
import { Copy, Download, Eye, KeyRound, Lock, LockOpen, Pencil, Plus, Search, ShieldCheck, SquareTerminal, Trash2, X } from "lucide-react";
import {
  api,
  errorMessage,
  type CofreEntrada,
  type CofreEstado,
  type CofreGaveta,
  type CofreRegistro,
  type CofreResumo,
  type CofreTipo,
} from "@/api";
import { useApp, useWorkbench } from "@/store";
import { AreaHeader, Btn, Chip, Empty, Seg } from "@/ui";
import "./cofre.css";

const TIPOS: { id: CofreTipo; rotulo: string }[] = [
  { id: "token", rotulo: "Token" },
  { id: "usuario_senha", rotulo: "Usuário e senha" },
  { id: "par_chave", rotulo: "Par de chaves" },
  { id: "outro", rotulo: "Outro" },
];

const GAVETAS: { value: CofreGaveta; label: string }[] = [
  { value: "ferramenta", label: "Ferramenta" },
  { value: "pessoal", label: "Pessoal" },
];

const VAZIA: CofreEntrada = {
  nome: "",
  servico: "",
  tipo: "token",
  projeto: null,
  usuario: null,
  url: null,
  env: null,
  notas: null,
  segredo: "",
};

/** Segredo aleatório de 24 bytes em base64url. */
function gerarSegredo(): string {
  const bytes = new Uint8Array(24);
  crypto.getRandomValues(bytes);
  return btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

function vazio(s: string | null | undefined): string | null {
  const t = (s ?? "").trim();
  return t ? t : null;
}

export default function CofreArea() {
  const [alvo, setAlvo] = useState<CofreGaveta>("ferramenta");
  // `key` remonta a aba ao trocar de gaveta: o segredo revelado não atravessa.
  return <Gaveta key={alvo} alvo={alvo} onAlvo={setAlvo} />;
}

function Gaveta({ alvo, onAlvo }: { alvo: CofreGaveta; onAlvo: (g: CofreGaveta) => void }) {
  const pessoal = alvo === "pessoal";
  const projetos = useApp((s) => s.projects);

  const [estado, setEstado] = useState<CofreEstado | null>(null);
  const [lista, setLista] = useState<CofreResumo[] | null>(null);
  const [filtro, setFiltro] = useState("");
  const [revelado, setRevelado] = useState<CofreRegistro | null>(null);
  const [form, setForm] = useState<{ id: string | null; entrada: CofreEntrada } | null>(null);
  const [senha, setSenha] = useState("");
  const [confirmacao, setConfirmacao] = useState("");
  const [lembrar, setLembrar] = useState(false);
  const [cache, setCache] = useState(false);
  const [erro, setErro] = useState<string | null>(null);
  const [aviso, setAviso] = useState<string | null>(null);
  const [ocupado, setOcupado] = useState(false);
  const [apagar, setApagar] = useState<string | null>(null);
  const [rev, setRev] = useState(0);

  const comErro = useCallback(async (f: () => Promise<void>) => {
    setErro(null);
    setOcupado(true);
    try {
      await f();
    } catch (e) {
      setErro(errorMessage(e));
    } finally {
      setOcupado(false);
    }
  }, []);

  const atualizar = useCallback(async () => {
    try {
      const e = await api.cofreStatus(alvo);
      setEstado(e);
      if (!e.aberto) {
        setLista(null);
        setRevelado(null);
        setForm(null);
      }
    } catch (e) {
      setErro(errorMessage(e));
    }
  }, [alvo]);

  useEffect(() => {
    void atualizar();
    if (!pessoal) api.cofreCacheDisponivel(alvo).then(setCache).catch(() => setCache(false));
  }, [atualizar, alvo, pessoal]);

  // O cofre pode trancar sozinho no backend: a tela descobre consultando.
  useEffect(() => {
    const t = window.setInterval(() => void atualizar(), 10_000);
    return () => window.clearInterval(t);
  }, [atualizar]);

  // Lista sempre que aberto, o filtro muda ou algo é gravado.
  useEffect(() => {
    if (!estado?.aberto) return;
    let vivo = true;
    api
      .cofreListar(alvo, filtro)
      .then((l) => vivo && setLista(l))
      .catch((e) => vivo && setErro(errorMessage(e)));
    return () => {
      vivo = false;
    };
  }, [alvo, estado?.aberto, filtro, rev]);

  // O segredo revelado some sozinho.
  useEffect(() => {
    if (!revelado) return;
    const t = window.setTimeout(() => setRevelado(null), 60_000);
    return () => window.clearTimeout(t);
  }, [revelado]);

  useEffect(() => {
    if (!aviso) return;
    const t = window.setTimeout(() => setAviso(null), 4000);
    return () => window.clearTimeout(t);
  }, [aviso]);

  const destrancar = () =>
    comErro(async () => {
      setEstado(await api.cofreDestrancar(alvo, senha, lembrar && !pessoal));
      // O keyring pode ter guardado (ou não) a senha agora: a consulta da
      // montagem ficou para trás, e é ela que decide o botão "Usar senha
      // lembrada" depois do trancamento por inatividade.
      if (!pessoal) setCache(await api.cofreCacheDisponivel(alvo));
      setSenha("");
      setLembrar(false);
    });

  const criar = () =>
    comErro(async () => {
      if (senha !== confirmacao) throw new Error("as senhas não conferem");
      setEstado(await api.cofreCriar(alvo, senha));
      setSenha("");
      setConfirmacao("");
    });

  const lembrado = () =>
    comErro(async () => {
      setEstado(await api.cofreDestrancarLembrado(alvo));
    });

  const trancar = () =>
    comErro(async () => {
      await api.cofreTrancar(alvo);
      setCache(false);
      await atualizar();
    });

  const revelar = (id: string) =>
    comErro(async () => {
      setRevelado(await api.cofreRevelar(alvo, id));
    });

  const copiar = (id: string) =>
    comErro(async () => {
      const r = await api.cofreRevelar(alvo, id);
      await navigator.clipboard.writeText(r.segredo);
      setAviso("Segredo copiado");
    });

  /**
   * Abre um terminal do usuário com a variável do registro no ambiente.
   *
   * Só o terminal da pessoa: o processo do agente nunca herda o cofre (ele
   * leria a variável com `env`). A variável entra no shell novo, não no que já
   * está rodando.
   */
  const abrirTerminal = (r: CofreRegistro) =>
    comErro(async () => {
      const nome = r.env;
      if (!nome) throw new Error("este registro não tem variável de ambiente");
      const shell = await api.ptyDefaultShell();
      const app = useApp.getState();
      useWorkbench.getState().openTerminal({
        title: `${nome} · ${r.nome}`,
        cwd: app.selected ?? app.root,
        command: { ...shell, env: [...(shell.env ?? []), [nome, r.segredo]] },
      });
      setAviso(`Terminal aberto com ${nome}`);
    });

  const salvar = () =>
    comErro(async () => {
      if (!form) return;
      const entrada: CofreEntrada = {
        ...form.entrada,
        nome: form.entrada.nome.trim(),
        servico: form.entrada.servico.trim(),
        projeto: vazio(form.entrada.projeto),
        usuario: vazio(form.entrada.usuario),
        url: vazio(form.entrada.url),
        env: vazio(form.entrada.env),
        notas: vazio(form.entrada.notas),
      };
      await api.cofreSalvar(alvo, entrada, form.id ?? undefined);
      setAviso(form.id ? "Registro atualizado" : "Registro criado");
      setForm(null);
      setRevelado(null);
      setRev((n) => n + 1);
    });

  const excluir = (id: string) =>
    comErro(async () => {
      await api.cofreExcluir(alvo, id);
      setAviso("Registro excluído");
      setApagar(null);
      setRevelado(null);
      setRev((n) => n + 1);
    });

  const exportar = () =>
    comErro(async () => {
      const p = await api.cofreExportar(alvo);
      if (p) setAviso(`Backup em ${p}`);
    });

  const abrirEdicao = (r: CofreResumo) => {
    setForm({
      id: r.id,
      entrada: {
        nome: r.nome,
        servico: r.servico,
        tipo: r.tipo,
        projeto: r.projeto,
        usuario: r.usuario,
        url: r.url,
        env: r.env,
        notas: revelado?.id === r.id ? revelado.notas : null,
        segredo: revelado?.id === r.id ? revelado.segredo : "",
      },
    });
  };

  const setar = <K extends keyof CofreEntrada>(campo: K, valor: CofreEntrada[K]) =>
    setForm((f) => (f ? { ...f, entrada: { ...f.entrada, [campo]: valor } } : f));

  const sub = estado?.aberto ? `${lista?.length ?? 0} registro(s)` : estado?.existe ? "trancado" : "não criado";
  const tituloCofre = pessoal ? "Cofre pessoal" : "Cofre";

  return (
    <div className="cofre">
      <AreaHeader
        title={tituloCofre}
        sub={sub}
        actions={
          <>
            {estado?.existe && (
              <Btn variant="ghost" small onClick={exportar} disabled={ocupado} title="Exportar o KDBX (backup)">
                <Download size={14} aria-hidden="true" /> Exportar
              </Btn>
            )}
            {estado?.aberto && (
              <Btn variant="ghost" small onClick={trancar} disabled={ocupado}>
                <Lock size={14} aria-hidden="true" /> Trancar
              </Btn>
            )}
          </>
        }
      >
        <Seg value={alvo} options={GAVETAS} onChange={onAlvo} label="Gaveta" />
      </AreaHeader>

      {erro && (
        <div className="cofre-faixa err" role="alert">
          {erro}
          <button className="cofre-faixa-x" aria-label="Fechar aviso" onClick={() => setErro(null)}>
            <X size={13} />
          </button>
        </div>
      )}
      {aviso && <div className="cofre-faixa ok">{aviso}</div>}

      {!estado ? (
        <div className="pad small muted">Consultando o cofre…</div>
      ) : !estado.aberto ? (
        <div className="cofre-trancado">
          {estado.existe ? <Lock size={30} strokeWidth={1.4} aria-hidden="true" /> : <KeyRound size={30} strokeWidth={1.4} aria-hidden="true" />}
          <h2>{estado.existe ? `${tituloCofre} trancado` : `Criar o ${tituloCofre.toLowerCase()}`}</h2>
          <p className="small muted">
            {pessoal
              ? "Gaveta pessoal: nenhum agente alcança. A senha é própria desta gaveta e ela tranca sozinha em 2 minutos parada."
              : estado.existe
                ? "A senha-mestra abre o cofre. Ele tranca sozinho depois de 5 minutos parado."
                : "A senha-mestra cifra o arquivo KDBX. Ela não é guardada em lugar nenhum: sem ela, não há como abrir o cofre."}
          </p>
          <input
            type="password"
            autoFocus
            placeholder="Senha-mestra"
            aria-label="Senha-mestra"
            value={senha}
            onChange={(e) => setSenha(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && senha) void (estado.existe ? destrancar() : criar());
            }}
          />
          {!estado.existe && (
            <input
              type="password"
              placeholder="Repita a senha-mestra"
              aria-label="Repetir a senha-mestra"
              value={confirmacao}
              onChange={(e) => setConfirmacao(e.target.value)}
            />
          )}
          {estado.existe && !pessoal && (
            <label className="cofre-check">
              <input type="checkbox" checked={lembrar} onChange={(e) => setLembrar(e.target.checked)} />
              Lembrar por 15 minutos (keyring do sistema)
            </label>
          )}
          <div className="row">
            <Btn onClick={estado.existe ? destrancar : criar} disabled={!senha || ocupado}>
              <LockOpen size={14} aria-hidden="true" /> {estado.existe ? "Destrancar" : "Criar cofre"}
            </Btn>
            {estado.existe && cache && (
              <Btn variant="ghost" onClick={lembrado} disabled={ocupado}>
                Usar senha lembrada
              </Btn>
            )}
          </div>
          {estado.caminho && <div className="small muted cofre-caminho">{estado.caminho}</div>}
        </div>
      ) : (
        <div className="cofre-corpo">
          <div className="cofre-lado">
            <div className="cofre-lado-topo">
              <div className="cofre-busca">
                <Search size={14} aria-hidden="true" />
                <input placeholder="Buscar nome, serviço, projeto…" aria-label="Buscar registros" value={filtro} onChange={(e) => setFiltro(e.target.value)} />
              </div>
              <Btn
                small
                onClick={() => {
                  setForm({ id: null, entrada: { ...VAZIA } });
                  setRevelado(null);
                }}
              >
                <Plus size={14} aria-hidden="true" /> Novo
              </Btn>
            </div>
            <div className="cofre-lista">
              {lista === null ? (
                <div className="small muted pad">Carregando…</div>
              ) : lista.length === 0 ? (
                <Empty compact icon={<KeyRound size={22} />} title={filtro ? "Nada com esse texto" : "Cofre vazio"}>
                  {filtro ? "Tente outro termo." : "Crie o primeiro registro no botão Novo."}
                </Empty>
              ) : (
                lista.map((r) => (
                  <button
                    key={r.id}
                    className={revelado?.id === r.id ? "cofre-item sel" : "cofre-item"}
                    onClick={() => void revelar(r.id)}
                  >
                    <span className="cofre-item-nome ellipsis">{r.nome}</span>
                    <span className="cofre-item-meta small muted ellipsis">
                      {r.servico}
                      {r.projeto ? ` · ${r.projeto.split(/[\\/]/).pop()}` : ""}
                    </span>
                  </button>
                ))
              )}
            </div>
          </div>

          <div className="cofre-detalhe">
            {form ? (
              <form
                className="cofre-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  void salvar();
                }}
              >
                <h2>{form.id ? "Editar registro" : "Novo registro"}</h2>
                <label>
                  Nome
                  <input autoFocus value={form.entrada.nome} onChange={(e) => setar("nome", e.target.value)} placeholder="OpenRouter" />
                </label>
                <div className="cofre-duas">
                  <label>
                    Serviço
                    <input value={form.entrada.servico} onChange={(e) => setar("servico", e.target.value)} placeholder="openrouter" />
                  </label>
                  <label>
                    Tipo
                    <select value={form.entrada.tipo} onChange={(e) => setar("tipo", e.target.value as CofreTipo)}>
                      {TIPOS.map((t) => (
                        <option key={t.id} value={t.id}>
                          {t.rotulo}
                        </option>
                      ))}
                    </select>
                  </label>
                </div>
                <label>
                  Projeto
                  <select value={form.entrada.projeto ?? ""} onChange={(e) => setar("projeto", e.target.value || null)}>
                    <option value="">Todos os projetos</option>
                    {projetos.map((p) => (
                      <option key={p.path} value={p.path}>
                        {p.name}
                      </option>
                    ))}
                  </select>
                </label>
                <div className="cofre-duas">
                  <label>
                    Usuário (opcional)
                    <input value={form.entrada.usuario ?? ""} onChange={(e) => setar("usuario", e.target.value)} />
                  </label>
                  <label>
                    URL (opcional)
                    <input value={form.entrada.url ?? ""} onChange={(e) => setar("url", e.target.value)} />
                  </label>
                </div>
                <label>
                  Variável de ambiente (opcional)
                  <input
                    className="cofre-mono"
                    value={form.entrada.env ?? ""}
                    onChange={(e) => setar("env", e.target.value)}
                    placeholder="OPENROUTER_API_KEY"
                  />
                  <span className="small muted">Uma CLI que lê esta variável pode ser aberta num terminal com ela, sem o agente ver.</span>
                </label>
                <label>
                  Segredo
                  <div className="row">
                    <input
                      className="cofre-mono"
                      type="password"
                      value={form.entrada.segredo}
                      onChange={(e) => setar("segredo", e.target.value)}
                      placeholder="sk-…"
                    />
                    <Btn small variant="ghost" onClick={() => setar("segredo", gerarSegredo())}>
                      Gerar
                    </Btn>
                  </div>
                </label>
                <label>
                  Notas (opcional)
                  <textarea rows={3} value={form.entrada.notas ?? ""} onChange={(e) => setar("notas", e.target.value)} />
                </label>
                <div className="row">
                  <Btn type="submit" disabled={ocupado || !form.entrada.nome || !form.entrada.segredo}>
                    Salvar
                  </Btn>
                  <Btn variant="ghost" onClick={() => setForm(null)}>
                    Cancelar
                  </Btn>
                </div>
              </form>
            ) : revelado ? (
              <div className="cofre-registro">
                <div className="row">
                  <h2>{revelado.nome}</h2>
                  <Chip>{revelado.servico}</Chip>
                  <Chip>{TIPOS.find((t) => t.id === revelado.tipo)?.rotulo ?? revelado.tipo}</Chip>
                </div>
                <dl className="cofre-ficha">
                  {revelado.usuario && (
                    <>
                      <dt>Usuário</dt>
                      <dd>{revelado.usuario}</dd>
                    </>
                  )}
                  {revelado.url && (
                    <>
                      <dt>URL</dt>
                      <dd>{revelado.url}</dd>
                    </>
                  )}
                  {revelado.env && (
                    <>
                      <dt>Variável</dt>
                      <dd className="cofre-mono">{revelado.env}</dd>
                    </>
                  )}
                  <dt>Projeto</dt>
                  <dd>{revelado.projeto ?? "Todos"}</dd>
                  {revelado.atualizado && (
                    <>
                      <dt>Atualizado</dt>
                      <dd>{revelado.atualizado}</dd>
                    </>
                  )}
                </dl>
                <div className="cofre-segredo cofre-mono">{revelado.segredo}</div>
                {revelado.notas && <p className="small muted">{revelado.notas}</p>}
                {pessoal ? (
                  <p className="small muted">Gaveta pessoal: nenhum agente alcança esta credencial.</p>
                ) : (
                  revelado.url && (
                    <p className="small muted">
                      {revelado.projeto
                        ? "Preso a um projeto: só a interface usa esta credencial; o MCP não alcança."
                        : "Servidores MCP podem pedir ações a este serviço; o segredo fica no Argus e não vai para o agente."}
                    </p>
                  )
                )}
                <div className="row">
                  <Btn small onClick={() => copiar(revelado.id)}>
                    <Copy size={14} aria-hidden="true" /> Copiar
                  </Btn>
                  {revelado.env && (
                    <Btn small onClick={() => abrirTerminal(revelado)} disabled={ocupado}>
                      <SquareTerminal size={14} aria-hidden="true" /> Terminal com {revelado.env}
                    </Btn>
                  )}
                  <Btn small variant="ghost" onClick={() => setRevelado(null)}>
                    <Eye size={14} aria-hidden="true" /> Ocultar
                  </Btn>
                  <Btn small variant="ghost" onClick={() => abrirEdicao(revelado)}>
                    <Pencil size={14} aria-hidden="true" /> Editar
                  </Btn>
                  {apagar === revelado.id ? (
                    <Btn small variant="bad" onClick={() => excluir(revelado.id)} disabled={ocupado}>
                      Confirmar exclusão
                    </Btn>
                  ) : (
                    <Btn small variant="bad" onClick={() => setApagar(revelado.id)}>
                      <Trash2 size={14} aria-hidden="true" /> Excluir
                    </Btn>
                  )}
                </div>
                <p className="small muted">O segredo some da tela em 60 segundos.</p>
              </div>
            ) : (
              <Empty
                icon={<ShieldCheck size={24} />}
                title="Escolha um registro"
                action={
                  <Btn
                    onClick={() => {
                      setForm({ id: null, entrada: { ...VAZIA } });
                    }}
                  >
                    <Plus size={14} aria-hidden="true" /> Novo registro
                  </Btn>
                }
              >
                O segredo só aparece quando você pede, e fica na auditoria.
              </Empty>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
