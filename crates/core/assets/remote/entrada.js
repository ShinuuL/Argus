/**
 * Tela inicial do Argus no celular, antes do pareamento.
 *
 * Dois caminhos para o mesmo lugar: colar o link de pareamento no campo, ou ler
 * o QR code pela câmera. Os dois terminam numa navegação para `/pair?token=...`,
 * que é quem cria o cookie. Esta página roda sem cookie nenhum, então não fala
 * com a API: só valida o que foi digitado e navega.
 *
 * O leitor usa `BarcodeDetector`, que existe no Chrome do Android e só funciona
 * em origem segura (`https:` ou `127.0.0.1`/`localhost`) — que é o caso do
 * Tailscale Funnel e do `adb reverse`. Onde não existe, o botão da câmera some e
 * fica só o campo do link.
 */
"use strict";

const $ = (id) => document.getElementById(id);
const campo = $("link");
const msg = $("msg");
const painel = $("scan");
const video = $("video");

/** Mostra um recado abaixo do campo. `erro` falso pinta como texto comum. */
function aviso(texto, erro) {
  msg.textContent = texto || "";
  msg.style.color = erro === false ? "#a4b5c8" : "#ff8f7a";
}

/**
 * Transforma o que veio do campo (ou do QR code) no endereço de pareamento.
 * Aceita o link inteiro, com ou sem esquema, e também só o token solto.
 * Devolve `null` quando não dá para aproveitar nada.
 */
function destino(bruto) {
  const texto = (bruto || "").trim();
  if (!texto) return null;
  // Token solto: o QR da aba Remoto não gera isso, mas é o que sobra quando se
  // copia só o final do link.
  if (/^[A-Za-z0-9_-]{16,}$/.test(texto)) return "/pair?token=" + encodeURIComponent(texto);
  let url;
  try {
    url = new URL(/^[a-z][a-z0-9+.-]*:/i.test(texto) ? texto : "http://" + texto);
  } catch (_) {
    return null;
  }
  // Só http(s): fecha a porta para `javascript:` e companhia.
  if (url.protocol !== "http:" && url.protocol !== "https:") return null;
  const token = url.searchParams.get("token");
  if (!token) return null;
  // Mesmo servidor: navega relativo, para o cookie valer nesta origem. Outro
  // endereço (Tailscale, outra porta) vai para o link inteiro mesmo.
  if (url.host === location.host) return "/pair?token=" + encodeURIComponent(token);
  url.pathname = "/pair";
  return url.toString();
}

function entrar(bruto) {
  const alvo = destino(bruto);
  if (!alvo) {
    aviso("Link de pareamento inválido. Copie o endereço inteiro da aba Remoto.");
    return false;
  }
  aviso("Entrando…", false);
  location.href = alvo;
  return true;
}

/* ====================================================== leitor de QR code */

let detector = null;
let parar = null;

function temLeitor() {
  return "BarcodeDetector" in window && !!navigator.mediaDevices && !!navigator.mediaDevices.getUserMedia;
}

async function abrirCamera() {
  if (parar) return;
  if (!temLeitor()) {
    aviso("Este navegador não lê QR code. Cole o link do pareamento no campo acima.");
    return;
  }
  let stream;
  try {
    // `environment` pede a câmera de trás, que é a que enxerga a tela do computador.
    stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: { ideal: "environment" } }, audio: false });
  } catch (e) {
    // Negar a permissão cai aqui, e é um beco sem saída dentro da página: o
    // jeito de voltar atrás é nos ajustes do navegador.
    aviso(
      e && e.name === "NotAllowedError"
        ? "Acesso à câmera negado. Libere a câmera para este site nos ajustes do navegador, ou cole o link do pareamento."
        : "Não deu para abrir a câmera. Cole o link do pareamento no campo acima.",
    );
    return;
  }
  if (!detector) detector = new window.BarcodeDetector({ formats: ["qr_code"] });
  video.srcObject = stream;
  painel.classList.add("on");
  try {
    await video.play();
  } catch (_) {
    /* alguns navegadores já começam tocando */
  }
  let vivo = true;
  let timer = 0;
  parar = () => {
    vivo = false;
    clearTimeout(timer);
    stream.getTracks().forEach((t) => t.stop());
    video.srcObject = null;
    painel.classList.remove("on");
    parar = null;
    $("cam").focus();
  };
  const olhar = async () => {
    if (!vivo) return;
    try {
      const achados = await detector.detect(video);
      for (const a of achados) {
        if (destino(a.rawValue)) {
          const valor = a.rawValue;
          parar();
          entrar(valor);
          return;
        }
      }
    } catch (_) {
      /* quadro ainda sem tamanho, ou leitor ocupado: tenta no próximo */
    }
    if (vivo) timer = setTimeout(olhar, 250);
  };
  olhar();
}

/* ====================================================== ligação da tela */

$("go").addEventListener("click", () => entrar(campo.value));
campo.addEventListener("keydown", (e) => {
  if (e.key === "Enter") entrar(campo.value);
});
campo.addEventListener("input", () => aviso(""));
$("cam").addEventListener("click", abrirCamera);
$("scan-close").addEventListener("click", () => parar && parar());
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && parar) parar();
});

if (!temLeitor()) {
  $("cam").hidden = true;
}

// `/entrada?camera=1` é o que o botão "Abrir câmera" da tela de acesso negado
// usa: chega aqui já com o leitor aberto. O gesto do toque no botão da outra
// tela não conta como gesto aqui, então o navegador pode pedir a permissão na
// hora — que é justamente o que se quer.
if (new URLSearchParams(location.search).get("camera") === "1" && temLeitor()) {
  abrirCamera();
}
