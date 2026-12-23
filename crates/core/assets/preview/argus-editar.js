/**
 * Editor ao vivo de um mockup do Argus dentro do navegador de verdade.
 *
 * O servidor de mockups do Argus injeta este script no fim da página. Aqui o
 * usuário seleciona qualquer elemento, muda texto, estilo, classes e
 * estrutura, e vê o resultado na hora.
 *
 * Nada é gravado em disco: "Enviar ao Argus" manda um resumo das mudanças (com
 * o HTML final dos elementos alterados) para a conversa de destino, e o agente
 * decide o que gravar no arquivo.
 *
 * A interface vive num shadow root: o CSS do mockup não a alcança, e ela não
 * vaza para o mockup. O token do servidor vem na URL da página.
 */
(function () {
  "use strict";
  if (window.__argusEditor) return;
  window.__argusEditor = true;

  const NOME = decodeURIComponent(location.pathname.split("/").filter(Boolean).pop() || "mockup");
  const TOKEN = new URLSearchParams(location.search).get("token") || "";

  /** Elemento selecionado, o registro de mudanças e o modo de seleção. */
  let sel = null;
  let modo = true;
  /** @type {{ resumo: string, undo: () => void, alvo: Element | null }[]} */
  const registro = [];

  // ------------------------------------------------------------------ raiz
  const host = document.createElement("div");
  host.setAttribute("data-argus-editor", "");
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    zIndex: "2147483647",
    pointerEvents: "none",
    display: "block",
  });
  (document.body || document.documentElement).appendChild(host);
  const sh = host.attachShadow({ mode: "open" });

  sh.innerHTML = `
    <style>
      * { box-sizing: border-box; }
      .argus { font: 13px/1.45 system-ui, -apple-system, "Segoe UI", sans-serif; color: #e0e1dd; }
      .moldura { position: fixed; inset: 0; pointer-events: none; z-index: 2147483646; }
      .alvo, .escolhido { position: fixed; display: none; pointer-events: none; border-radius: 2px; }
      .alvo { border: 1px dashed #778da9; background: rgba(119, 141, 169, .12); }
      .escolhido { border: 2px solid #778da9; background: rgba(119, 141, 169, .08); }
      .alvo-tag { position: fixed; display: none; pointer-events: none; padding: 1px 5px; border-radius: 3px;
        font: 11px/1.4 ui-monospace, monospace; color: #0d1b2a; background: #778da9; white-space: nowrap; }
      .barra { position: fixed; left: 50%; bottom: 14px; transform: translateX(-50%); display: flex; gap: 8px; align-items: center;
        pointer-events: auto; padding: 6px 8px 6px 12px; background: #1b263b; border: 1px solid #415a77; border-radius: 999px;
        box-shadow: 0 6px 24px rgba(0, 0, 0, .45); }
      .barra b { font-weight: 600; }
      .contagem { color: #a9b4c2; font-size: 12px; }
      button { font: inherit; color: inherit; background: #26334a; border: 1px solid #415a77; border-radius: 6px;
        padding: 3px 9px; cursor: pointer; }
      button:hover { background: #30405a; }
      button.primario { background: #778da9; border-color: #778da9; color: #0d1b2a; font-weight: 600; }
      button.primario:hover { background: #8ea3bd; }
      button.ativo { outline: 2px solid #778da9; outline-offset: 1px; }
      button:disabled { opacity: .45; cursor: default; }
      .painel { position: fixed; top: 12px; right: 12px; bottom: 64px; width: 330px; display: none; flex-direction: column;
        pointer-events: auto; background: #1b263b; border: 1px solid #415a77; border-radius: 10px;
        box-shadow: 0 10px 40px rgba(0, 0, 0, .5); overflow: hidden; }
      .painel.on { display: flex; }
      .topo { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border-bottom: 1px solid #2c3b52; }
      .topo .rotulo { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
        font: 12px ui-monospace, monospace; color: #cfd8e3; }
      .migalhas { display: flex; flex-wrap: wrap; gap: 2px; padding: 6px 10px; border-bottom: 1px solid #2c3b52; }
      .migalhas button { padding: 1px 5px; font: 11px ui-monospace, monospace; background: transparent; border: 0; color: #a9b4c2; }
      .migalhas button:hover { color: #e0e1dd; background: #26334a; }
      .abas { display: flex; border-bottom: 1px solid #2c3b52; }
      .abas button { flex: 1; border: 0; border-radius: 0; background: transparent; padding: 7px 4px; color: #a9b4c2; }
      .abas button.on { color: #e0e1dd; box-shadow: inset 0 -2px 0 #778da9; }
      .corpo { flex: 1; overflow: auto; padding: 10px; }
      .campo { display: flex; flex-direction: column; gap: 3px; margin-bottom: 9px; }
      .campo label { font-size: 11px; color: #a9b4c2; }
      .campo input, .campo select, .campo textarea { font: 12px ui-monospace, monospace; color: #e0e1dd; background: #0d1b2a;
        border: 1px solid #415a77; border-radius: 5px; padding: 4px 6px; width: 100%; }
      .campo textarea { min-height: 90px; resize: vertical; }
      .campo input[type="color"] { padding: 1px; height: 26px; }
      .linha { display: flex; gap: 5px; }
      .linha input { flex: 1; }
      .classes { display: flex; flex-wrap: wrap; gap: 4px; margin-bottom: 8px; }
      .classe { display: inline-flex; align-items: center; gap: 3px; padding: 1px 3px 1px 7px; border-radius: 999px;
        background: #26334a; border: 1px solid #415a77; font: 11px ui-monospace, monospace; }
      .classe button { border: 0; background: transparent; padding: 0 4px; color: #a9b4c2; }
      .classe button:hover { color: #e0e1dd; }
      .grade { display: grid; grid-template-columns: 1fr 1fr; gap: 6px; }
      .estrutura button { width: 100%; margin-bottom: 6px; padding: 6px; }
      .rodape { border-top: 1px solid #2c3b52; padding: 8px 10px; }
      .aviso { min-height: 15px; font-size: 11px; color: #a9b4c2; margin-bottom: 6px; overflow-wrap: anywhere; }
      .aviso.err { color: #ff8b8b; }
      .aviso.ok { color: #7ed6a0; }
      .acoes { display: flex; gap: 6px; }
      .acoes button { flex: 1; padding: 5px; }
      .dica { padding: 20px; color: #a9b4c2; text-align: center; }
    </style>
    <div class="argus">
      <div class="moldura">
        <div class="alvo"></div>
        <div class="escolhido"></div>
        <div class="alvo-tag"></div>
      </div>
      <div class="barra">
        <b>Editor do Argus</b>
        <button class="apontar ativo" title="Clique num elemento da página para editar (Esc sai)">Selecionar</button>
        <span class="contagem">0 mudanças</span>
      </div>
      <aside class="painel">
        <div class="topo">
          <span class="rotulo">Nenhum elemento</span>
          <button class="fechar" title="Limpar seleção">×</button>
        </div>
        <div class="migalhas"></div>
        <nav class="abas">
          <button data-aba="texto" class="on">Texto</button>
          <button data-aba="estilo">Estilo</button>
          <button data-aba="classes">Classes</button>
          <button data-aba="estrutura">Estrutura</button>
        </nav>
        <div class="corpo"></div>
        <div class="rodape">
          <div class="aviso"></div>
          <div class="acoes">
            <button class="desfazer" disabled>Desfazer</button>
            <button class="enviar primario" disabled>Enviar ao Argus</button>
          </div>
        </div>
      </aside>
    </div>`;

  const $ = (s) => sh.querySelector(s);
  const alvoCaixa = $(".alvo");
  const escolhidoCaixa = $(".escolhido");
  const alvoTag = $(".alvo-tag");
  const painel = $(".painel");
  const corpo = $(".corpo");
  const avisoEl = $(".aviso");
  const contagem = $(".contagem");
  const btApontar = $(".apontar");
  const btDesfazer = $(".desfazer");
  const btEnviar = $(".enviar");
  let aba = "texto";

  // ------------------------------------------------------------- utilidades

  const escapar = (t) =>
    String(t).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

  const curto = (t, n = 90) => {
    const s = String(t ?? "").replace(/\s+/g, " ").trim();
    return s.length > n ? `${s.slice(0, n - 1)}…` : s;
  };

  function rotulo(el) {
    if (!(el instanceof Element)) return "?";
    let s = el.tagName.toLowerCase();
    if (el.id) s += `#${el.id}`;
    for (const c of [...el.classList].slice(0, 2)) s += `.${c}`;
    return `<${s}>`;
  }

  function seletorDe(el) {
    if (!(el instanceof Element)) return "?";
    if (el === document.documentElement) return "html";
    const partes = [];
    let n = el;
    while (n && n.nodeType === 1 && n !== document.documentElement && partes.length < 6) {
      if (n.id) {
        partes.unshift(`#${CSS.escape(n.id)}`);
        break;
      }
      let p = n.tagName.toLowerCase();
      for (const c of [...n.classList].slice(0, 3)) p += `.${CSS.escape(c)}`;
      const irmaos = n.parentElement ? [...n.parentElement.children].filter((x) => x.tagName === n.tagName) : [];
      if (irmaos.length > 1) p += `:nth-of-type(${irmaos.indexOf(n) + 1})`;
      partes.unshift(p);
      n = n.parentElement;
    }
    return partes.join(" > ");
  }

  /** `rgb(…)` do navegador → `#rrggbb` para o `<input type="color">`. */
  function corParaHex(valor) {
    const m = String(valor).match(/rgba?\((\d+)[,\s]+(\d+)[,\s]+(\d+)/);
    if (!m) return /^#[0-9a-f]{6}$/i.test(valor) ? valor : "#000000";
    return `#${[m[1], m[2], m[3]].map((x) => (+x).toString(16).padStart(2, "0")).join("")}`;
  }

  function aviso(texto, tom) {
    avisoEl.textContent = texto;
    avisoEl.className = `aviso${tom ? ` ${tom}` : ""}`;
  }

  function atualizarBotoes() {
    contagem.textContent = `${registro.length} mudança${registro.length === 1 ? "" : "s"}`;
    btDesfazer.disabled = registro.length === 0;
    btEnviar.disabled = registro.length === 0 || !TOKEN;
    btApontar.classList.toggle("ativo", modo);
    btApontar.textContent = modo ? "Selecionando" : "Selecionar";
    document.documentElement.style.cursor = modo ? "crosshair" : "";
  }

  function registrar(resumo, undo, alvo) {
    registro.push({ resumo, undo, alvo });
    atualizarBotoes();
  }

  function desfazer() {
    const ultimo = registro.pop();
    if (!ultimo) return;
    try {
      ultimo.undo();
    } catch (e) {
      aviso(`Não consegui desfazer: ${e.message}`, "err");
    }
    if (sel && !sel.isConnected) sel = null;
    atualizarBotoes();
    desenhar();
  }

  // ------------------------------------------------------------- destaque

  function caixaDe(el, caixa) {
    if (!el || !el.isConnected) {
      caixa.style.display = "none";
      return;
    }
    const r = el.getBoundingClientRect();
    Object.assign(caixa.style, {
      display: "block",
      left: `${r.left}px`,
      top: `${r.top}px`,
      width: `${r.width}px`,
      height: `${r.height}px`,
    });
  }

  function destacar(el) {
    caixaDe(el, alvoCaixa);
    if (!el) {
      alvoTag.style.display = "none";
      return;
    }
    const r = el.getBoundingClientRect();
    alvoTag.textContent = rotulo(el);
    alvoTag.style.display = "block";
    alvoTag.style.left = `${Math.max(2, Math.min(r.left, innerWidth - alvoTag.offsetWidth - 2))}px`;
    alvoTag.style.top = `${r.top >= 22 ? r.top - 20 : r.bottom + 2}px`;
  }

  function destacarSelecionado() {
    caixaDe(sel, escolhidoCaixa);
  }

  // ------------------------------------------------------------- seleção

  /** Elemento da página no evento, ou null se o evento é da interface do editor. */
  function daPagina(e) {
    const caminho = e.composedPath ? e.composedPath() : [];
    if (caminho.includes(host)) return null;
    for (const n of caminho) {
      if (n instanceof Element) return n;
    }
    const t = e.target;
    return t instanceof Element ? t : null;
  }

  function selecionar(el) {
    sel = el;
    painel.classList.add("on");
    destacarSelecionado();
    desenhar();
  }

  function limparSelecao() {
    sel = null;
    painel.classList.remove("on");
    escolhidoCaixa.style.display = "none";
    desenhar();
  }

  document.addEventListener(
    "mousemove",
    (e) => {
      if (!modo) return;
      destacar(daPagina(e));
    },
    true,
  );

  document.addEventListener(
    "click",
    (e) => {
      if (!modo) return;
      const el = daPagina(e);
      if (!el) return;
      e.preventDefault();
      e.stopPropagation();
      e.stopImmediatePropagation();
      selecionar(el);
    },
    true,
  );

  // Sem isto um link ou botão do mockup dispararia no pointerdown antes do clique.
  for (const tipo of ["pointerdown", "mousedown", "mouseup"]) {
    document.addEventListener(
      tipo,
      (e) => {
        if (!modo || !daPagina(e)) return;
        e.preventDefault();
        e.stopPropagation();
        e.stopImmediatePropagation();
      },
      true,
    );
  }

  document.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "Escape") return;
      if (modo) {
        modo = false;
        destacar(null);
      } else if (sel) {
        limparSelecao();
      }
      atualizarBotoes();
    },
    true,
  );

  addEventListener("scroll", () => {
    destacarSelecionado();
    if (modo && alvoCaixa.style.display === "block") destacar(null);
  }, true);
  addEventListener("resize", destacarSelecionado);

  btApontar.addEventListener("click", () => {
    modo = !modo;
    if (!modo) destacar(null);
    atualizarBotoes();
  });
  $(".fechar").addEventListener("click", limparSelecao);
  btDesfazer.addEventListener("click", desfazer);
  btEnviar.addEventListener("click", () => void enviar());

  for (const b of sh.querySelectorAll(".abas button")) {
    b.addEventListener("click", () => {
      aba = b.dataset.aba;
      for (const x of sh.querySelectorAll(".abas button")) x.classList.toggle("on", x === b);
      desenhar();
    });
  }

  // ------------------------------------------------------------- painel

  function migalhas() {
    const trilha = [];
    for (let n = sel; n && n !== document.documentElement && trilha.length < 8; n = n.parentElement) trilha.unshift(n);
    const frag = document.createDocumentFragment();
    for (const n of trilha) {
      const b = document.createElement("button");
      b.textContent = n === sel ? rotulo(n) : n.tagName.toLowerCase();
      b.addEventListener("click", () => selecionar(n));
      frag.append(b, document.createTextNode("›"));
    }
    $(".migalhas").replaceChildren(frag);
  }

  function campo(rot, controle) {
    const d = document.createElement("div");
    d.className = "campo";
    const l = document.createElement("label");
    l.textContent = rot;
    d.append(l, controle);
    return d;
  }

  function abaTexto() {
    const alvo = sel;
    const antes = alvo.innerHTML;
    const ta = document.createElement("textarea");
    ta.value = antes;
    ta.spellcheck = false;
    ta.addEventListener("input", () => {
      alvo.innerHTML = ta.value;
      destacarSelecionado();
    });
    ta.addEventListener("blur", () => {
      const depois = alvo.innerHTML;
      if (depois === antes) return;
      registrar(
        `${seletorDe(alvo)}: conteúdo alterado de ${curto(antes)} para ${curto(depois)}`,
        () => {
          if (alvo.isConnected) alvo.innerHTML = antes;
        },
        alvo,
      );
      desenhar();
    });
    const dica = document.createElement("div");
    dica.className = "campo";
    dica.innerHTML = `<label>Aplica na hora. Ao sair do campo, a mudança entra no registro.</label>`;
    corpo.append(campo("Conteúdo (HTML interno)", ta), dica);
  }

  const ESTILOS = [
    ["color", "Cor do texto", "cor"],
    ["background-color", "Fundo", "cor"],
    ["font-size", "Tamanho da fonte", "texto"],
    ["padding", "Espaçamento interno", "texto"],
    ["margin", "Margem", "texto"],
    ["border-radius", "Raio da borda", "texto"],
    ["width", "Largura", "texto"],
    ["height", "Altura", "texto"],
    ["gap", "Espaço entre itens", "texto"],
  ];

  function abaEstilo() {
    const alvo = sel;
    const cs = getComputedStyle(alvo);
    for (const [prop, rot, tipo] of ESTILOS) {
      const valor = alvo.style.getPropertyValue(prop) || cs.getPropertyValue(prop);
      const inp = document.createElement("input");
      inp.type = tipo === "cor" ? "color" : "text";
      inp.value = tipo === "cor" ? corParaHex(valor) : valor;
      inp.addEventListener("change", () => {
        const antesInline = alvo.style.getPropertyValue(prop);
        const antes = antesInline || cs.getPropertyValue(prop);
        const depois = inp.value.trim();
        if (!depois) return;
        alvo.style.setProperty(prop, depois);
        registrar(
          `${seletorDe(alvo)}: estilo ${prop}: ${curto(antes)} → ${curto(depois)}`,
          () => {
            if (!alvo.isConnected) return;
            if (antesInline) alvo.style.setProperty(prop, antesInline);
            else alvo.style.removeProperty(prop);
          },
          alvo,
        );
        destacarSelecionado();
        desenhar();
      });
      corpo.append(campo(rot, inp));
    }
    const disp = document.createElement("select");
    for (const v of ["", "block", "inline", "inline-block", "flex", "grid", "none"]) {
      const o = document.createElement("option");
      o.value = v;
      o.textContent = v || "(como está)";
      if (alvo.style.display === v) o.selected = true;
      disp.append(o);
    }
    disp.addEventListener("change", () => {
      const antesInline = alvo.style.display;
      const antes = antesInline || cs.display;
      if (!disp.value) alvo.style.removeProperty("display");
      else alvo.style.display = disp.value;
      registrar(
        `${seletorDe(alvo)}: estilo display: ${curto(antes)} → ${curto(disp.value || "padrão")}`,
        () => {
          if (!alvo.isConnected) return;
          if (antesInline) alvo.style.display = antesInline;
          else alvo.style.removeProperty("display");
        },
        alvo,
      );
      destacarSelecionado();
      desenhar();
    });
    corpo.append(campo("Display", disp));
  }

  function abaClasses() {
    const alvo = sel;
    const lista = document.createElement("div");
    lista.className = "classes";
    for (const c of [...alvo.classList]) {
      const chip = document.createElement("span");
      chip.className = "classe";
      chip.append(document.createTextNode(c));
      const x = document.createElement("button");
      x.textContent = "×";
      x.title = `Remover a classe ${c}`;
      x.addEventListener("click", () => {
        alvo.classList.remove(c);
        registrar(
          `${seletorDe(alvo)}: classe "${c}" removida`,
          () => alvo.isConnected && alvo.classList.add(c),
          alvo,
        );
        destacarSelecionado();
        desenhar();
      });
      chip.append(x);
      lista.append(chip);
    }
    if (!alvo.classList.length) lista.append(document.createTextNode("(sem classes)"));

    const inp = document.createElement("input");
    inp.placeholder = "nova-classe";
    const add = document.createElement("button");
    add.textContent = "Adicionar";
    const adicionar = () => {
      const c = inp.value.trim().split(/\s+/)[0];
      if (!c || alvo.classList.contains(c)) return;
      alvo.classList.add(c);
      registrar(
        `${seletorDe(alvo)}: classe "${c}" adicionada`,
        () => alvo.isConnected && alvo.classList.remove(c),
        alvo,
      );
      destacarSelecionado();
      desenhar();
    };
    add.addEventListener("click", adicionar);
    inp.addEventListener("keydown", (e) => {
      if (e.key === "Enter") adicionar();
    });
    const linha = document.createElement("div");
    linha.className = "linha";
    linha.append(inp, add);
    corpo.append(lista, linha);
  }

  function abaEstrutura() {
    const alvo = sel;
    const wrap = document.createElement("div");
    wrap.className = "estrutura";
    let irmao = null;
    let copia = null;

    const botao = (rot, fn) => {
      const b = document.createElement("button");
      b.textContent = rot;
      b.addEventListener("click", () => {
        fn();
        desenhar();
      });
      wrap.append(b);
    };

    if (alvo.previousElementSibling) {
      botao("Subir", () => {
        irmao = alvo.previousElementSibling;
        if (!irmao) return;
        irmao.before(alvo);
        registrar(`${seletorDe(alvo)}: estrutura: subiu`, () => alvo.isConnected && alvo.before(irmao), alvo);
      });
    }
    if (alvo.nextElementSibling) {
      botao("Descer", () => {
        irmao = alvo.nextElementSibling;
        if (!irmao) return;
        irmao.after(alvo);
        registrar(`${seletorDe(alvo)}: estrutura: desceu`, () => alvo.isConnected && alvo.after(irmao), alvo);
      });
    }
    botao("Duplicar", () => {
      copia = alvo.cloneNode(true);
      alvo.after(copia);
      registrar(`${seletorDe(alvo)}: estrutura: duplicado`, () => copia && copia.remove(), alvo);
    });
    botao("Apagar", () => {
      const pai = alvo.parentNode;
      const prox = alvo.nextSibling;
      const onde = seletorDe(alvo);
      alvo.remove();
      registrar(`${onde}: estrutura: apagado`, () => pai.insertBefore(alvo, prox), alvo);
      limparSelecao();
    });
    corpo.append(wrap);
  }

  function desenhar() {
    if (!painel.classList.contains("on") || !sel) {
      corpo.replaceChildren();
      const d = document.createElement("div");
      d.className = "dica";
      d.textContent = "Clique num elemento da página para editar.";
      corpo.append(d);
      return;
    }
    $(".rotulo").textContent = `${rotulo(sel)} · ${curto(seletorDe(sel), 60)}`;
    migalhas();
    corpo.replaceChildren();
    if (aba === "texto") abaTexto();
    else if (aba === "estilo") abaEstilo();
    else if (aba === "classes") abaClasses();
    else abaEstrutura();
  }

  // ------------------------------------------------------------- envio

  const recorte = (t, n) => (t.length > n ? `${t.slice(0, n)}\n… (${t.length - n} caracteres cortados)` : t);

  async function enviar() {
    if (!registro.length) return;
    if (!TOKEN) {
      aviso("Abra o mockup pelo botão da Prévia do Argus: sem o token não sei para quem enviar.", "err");
      return;
    }
    const alvos = [];
    const vistos = new Set();
    for (const r of registro) {
      if (r.alvo && r.alvo.isConnected && !vistos.has(r.alvo)) {
        vistos.add(r.alvo);
        alvos.push(r.alvo);
      }
    }
    const resumo = [
      `Edições no mockup \`.argus/mockups/${NOME}\` feitas no navegador. Nada foi gravado em disco: o arquivo continua como estava, aplique o que fizer sentido.`,
      "",
      "Mudanças, na ordem:",
      ...registro.map((r, i) => `${i + 1}. ${r.resumo}`),
      ...(alvos.length
        ? ["", "HTML final dos elementos alterados:", ...alvos.map((el) => `${seletorDe(el)}\n${recorte(el.outerHTML, 4000)}`)]
        : []),
    ].join("\n");

    btEnviar.disabled = true;
    try {
      const r = await fetch("/api/enviar", {
        method: "POST",
        headers: { "Content-Type": "application/json", "X-Argus-Token": TOKEN },
        body: JSON.stringify({ resumo }),
      });
      if (!r.ok) throw new Error(`o Argus respondeu ${r.status}`);
      registro.length = 0;
      aviso("Enviado para a conversa. O arquivo no disco não foi alterado.", "ok");
    } catch (e) {
      aviso(`Não consegui enviar: ${e.message}`, "err");
    }
    atualizarBotoes();
  }

  atualizarBotoes();
  desenhar();
})();
