/**
 * Caixa de saída do aparelho: anotar pendência sem rede e mandar depois.
 *
 * A tela de pareamento é a única que existe antes de o computador responder —
 * então é dela que a caixa de saída precisa sair. Quando o Argus não atende, em
 * vez de só avisar "o computador não respondeu", o aplicativo abre o bloco
 * daqui: a pessoa escreve a pendência no ônibus e ela sobe sozinha na próxima
 * vez que o aparelho achar o computador.
 *
 * O texto é gravado pelo lado Rust (`src/caixa.rs`), não aqui: nada que a
 * pessoa escreveu pode depender do armazenamento da webview, que o Android
 * limpa e que a própria navegação para o servidor deixa para trás.
 *
 * A `idempotency_key` nasce com a pendência e não muda no reenvio. É o que
 * permite tentar de novo sem medo: o computador reconhece a repetição e
 * devolve o estado em que a pendência já está (ver `crates/core/src/outbox.rs`).
 */

const invoke = window.__TAURI__?.core?.invoke;
/** Versão do formato combinada com o servidor. */
const VERSAO = 1;
const APARELHO = "argus.celular.device";

const bloco = document.getElementById("caixa");
const abrir = document.getElementById("abrir-caixa");
const titulo = document.getElementById("p-titulo");
const corpo = document.getElementById("p-corpo");
const projeto = document.getElementById("p-projeto");
const salvar = document.getElementById("p-salvar");
const lista = document.getElementById("p-lista");
const aviso = document.getElementById("p-aviso");

/** Identidade do aparelho: só para o computador saber de onde veio. */
function aparelho() {
  try {
    let id = localStorage.getItem(APARELHO);
    if (!id) {
      id = crypto.randomUUID();
      localStorage.setItem(APARELHO, id);
    }
    return id;
  } catch (_) {
    return "aparelho-sem-armazenamento";
  }
}

const ESTADOS = {
  queued_offline: "só neste aparelho",
  syncing: "enviando…",
  received: "chegou no computador",
  sync_error: "não subiu ainda",
  rejected: "recusada",
};

function pintar(itens) {
  lista.textContent = "";
  const pendentes = itens.filter((i) => i.sync_status !== "received").length;
  abrir.textContent = pendentes ? `Pendências (${pendentes} aqui)` : "Anotar pendência";
  if (!itens.length) {
    const p = document.createElement("p");
    p.className = "hint";
    p.textContent = "Nada anotado ainda.";
    lista.append(p);
    return;
  }
  for (const i of itens) {
    const li = document.createElement("div");
    li.className = "p-item";
    const t = document.createElement("b");
    t.textContent = i.title;
    const e = document.createElement("span");
    e.className = "p-estado " + (i.sync_status === "received" ? "ok" : "espera");
    e.textContent = ESTADOS[i.sync_status] || i.sync_status;
    li.append(t, e);
    if (i.last_error) {
      const m = document.createElement("p");
      m.className = "hint";
      m.textContent = i.last_error;
      li.append(m);
    }
    lista.append(li);
  }
}

async function listar() {
  if (!invoke) return [];
  try {
    return await invoke("caixa_listar");
  } catch (_) {
    return [];
  }
}

async function recarregar() {
  pintar(await listar());
}

async function anotar() {
  const t = titulo.value.trim();
  if (!t) {
    titulo.focus();
    return;
  }
  const agora = Date.now();
  const chave = crypto.randomUUID();
  try {
    const itens = await invoke("caixa_gravar", {
      p: {
        local_id: chave,
        idempotency_key: chave,
        device_id: aparelho(),
        payload_version: VERSAO,
        project_hint: projeto.value.trim() || null,
        title: t,
        body: corpo.value,
        // Relógio do aparelho. O computador guarda para mostrar e usa o dele
        // para ordenar — o nosso pode estar errado.
        created_at_device: Math.floor(agora / 1000),
        sync_status: "queued_offline",
        attempt_count: 0,
        last_attempt_at: null,
        last_error: null,
        server_id: null,
      },
    });
    titulo.value = "";
    corpo.value = "";
    // O projeto também sai: deixá-lo preenchido fazia a próxima pendência
    // herdar o palpite da anterior sem ninguém pedir.
    projeto.value = "";
    aviso.textContent = "Guardado neste aparelho. Sobe quando achar o computador.";
    aviso.hidden = false;
    pintar(itens);
  } catch (e) {
    aviso.textContent = "Não deu para guardar: " + e;
    aviso.hidden = false;
  }
}

/**
 * Tenta subir o que está na caixa. Recebe a origem do servidor e o token do
 * pareamento; devolve quantas subiram.
 *
 * Chamada no caminho de sucesso do pareamento, logo antes de a webview sair
 * para o computador: é o único momento em que se sabe que o servidor responde.
 * Falhar aqui não é erro de tela — a pendência continua guardada e tenta na
 * próxima abertura.
 */
export async function sincronizar(origem, token) {
  if (!invoke) return 0;
  // Nem o que já chegou, nem o que foi recusado por conteúdo: os dois já têm
  // resposta final, e reenviá-los seria bater na mesma porta para sempre.
  const parada = new Set(["received", "rejected"]);
  const itens = (await listar()).filter((i) => !parada.has(i.sync_status));
  if (!itens.length) return 0;
  const agora = Math.floor(Date.now() / 1000);
  let subiram = 0;
  // Em lotes, como o servidor pede (LOTE_MAX = 50).
  for (let i = 0; i < itens.length; i += 50) {
    const lote = itens.slice(i, i + 50);
    let resposta;
    try {
      const r = await fetch(origem + "/api/v1/mobile/outbox", {
        method: "POST",
        headers: { "content-type": "application/json", authorization: "Bearer " + token },
        body: JSON.stringify({
          items: lote.map((p) => ({
            idempotency_key: p.idempotency_key,
            local_id: p.local_id,
            device_id: p.device_id,
            payload_version: p.payload_version,
            project_hint: p.project_hint,
            title: p.title,
            body: p.body,
            created_at_device: p.created_at_device,
          })),
        }),
      });
      if (!r.ok) throw new Error("o computador recusou o envio (" + r.status + ")");
      resposta = await r.json();
    } catch (e) {
      // Rede caiu no meio: marca a tentativa e para. O que não subiu continua
      // na caixa, com a mesma chave, e vai junto na próxima.
      for (const p of lote) {
        await invoke("caixa_marcar", {
          chave: p.idempotency_key,
          syncStatus: "sync_error",
          serverId: null,
          erro: String(e.message || e),
          agora,
        });
      }
      break;
    }
    // ACK por item: cada pendência recebe o seu veredito, não o do lote.
    //
    // E o "não" tem dois sabores. Recusa de conteúdo (título vazio, versão
    // desconhecida) é final: reenviar daria o mesmo não. Falha do computador
    // ao gravar é passageira e o item volta para a fila — tratar as duas como
    // `rejected` apagaria uma anotação por causa de um tropeço do outro lado,
    // que foi exatamente o que aconteceu na primeira validação no aparelho.
    for (const r of resposta.results || []) {
      const ok = r.ok === true;
      const tentarDepois = !ok && r.retryable !== false;
      await invoke("caixa_marcar", {
        chave: r.idempotency_key,
        syncStatus: ok ? "received" : tentarDepois ? "sync_error" : "rejected",
        serverId: ok ? r.id : null,
        erro: ok ? null : r.error || "recusada",
        agora,
      });
      if (ok) subiram++;
    }
  }
  return subiram;
}

/** Mostra o bloco da caixa de saída (chamado quando o computador não responde). */
export function mostrarCaixa() {
  bloco.hidden = false;
  recarregar();
  titulo.focus();
}

if (invoke) {
  abrir.hidden = false;
  abrir.addEventListener("click", () => {
    bloco.hidden = !bloco.hidden;
    if (!bloco.hidden) mostrarCaixa();
  });
  salvar.addEventListener("click", anotar);
  recarregar();
}
