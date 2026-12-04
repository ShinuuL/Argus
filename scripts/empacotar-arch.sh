#!/usr/bin/env bash
# Empacota o binário já compilado num pacote do pacman (Arch/CachyOS).
#
# O AppImage sai do próprio Tauri; este script cuida do pacote nativo, que o
# AppImage não substitui: `sudo pacman -U` instala em /usr e integra o menu.
# Rode depois do build de release:
#
#   CARGO_TARGET_DIR="$PWD/target/linux" npm run app:instalador -- --bundles appimage --no-sign
#   ./scripts/empacotar-arch.sh
#
# O caminho do CARGO_TARGET_DIR precisa ser absoluto: o cargo roda dentro de
# `src-tauri`, e `target/linux` relativo vira `src-tauri/target/linux` — o
# pacote sairia com o binário antigo da raiz.
#
# `--no-sign` evita o erro de chave privada do updater: a assinatura Linux é
# feita fora do repositório, como no fluxo do GitHub Actions.
#
# O binário usado é `target/linux/release/argus-desktop` (ou `ARGUS_BIN`).
set -euo pipefail

RAIZ="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${ARGUS_BIN:-$RAIZ/target/linux/release/argus-desktop}"
DEST="$RAIZ/target/linux/release/bundle/arch"
TRABALHO="$RAIZ/target/arch"

[ -x "$BIN" ] || { echo "binário não encontrado: $BIN" >&2; exit 1; }
command -v makepkg >/dev/null || { echo "makepkg não encontrado (base-devel)" >&2; exit 1; }

# O nome não pode ser `argus-bin`: o AUR já tem um `argus-bin` (release-argus, um
# monitor de releases) com versão maior, e um `-Syu` com ajudante do AUR trocava
# a IDE por ele. Pelo mesmo motivo `argus` não serve em provides/conflicts.
PACOTE="argus-ide-bin"

VERSAO="$(grep -o '"version": "[^"]*"' "$RAIZ/package.json" | head -1 | cut -d'"' -f4)"
[ -n "$VERSAO" ] || { echo "não consegui ler a versão do package.json" >&2; exit 1; }

rm -rf "$TRABALHO"
mkdir -p "$TRABALHO/src/icons" "$DEST"

install -m755 "$BIN" "$TRABALHO/src/argus-desktop"
install -m644 "$RAIZ/src-tauri/icons/32x32.png" "$TRABALHO/src/icons/32x32.png"
install -m644 "$RAIZ/src-tauri/icons/128x128.png" "$TRABALHO/src/icons/128x128.png"
install -m644 "$RAIZ/src-tauri/icons/128x128@2x.png" "$TRABALHO/src/icons/256x256.png"

cat > "$TRABALHO/src/argus-desktop.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Argus
Comment=IDE desktop para vários projetos com agentes de IA
Exec=argus-desktop
Icon=argus-desktop
Terminal=false
StartupWMClass=argus-desktop
Categories=Development;
DESKTOP

tar -C "$TRABALHO/src" -czf "$TRABALHO/$PACOTE-$VERSAO.tar.gz" .

cat > "$TRABALHO/PKGBUILD" <<PKGBUILD
pkgname=$PACOTE
pkgver=$VERSAO
pkgrel=1
pkgdesc='IDE desktop para varios projetos com agentes de IA (binario pre-compilado)'
arch=('x86_64')
url='https://github.com/ShinuuL/Argus'
license=('custom')
depends=('webkit2gtk-4.1' 'gtk3' 'libappindicator' 'librsvg' 'libgit2' 'openssl' 'alsa-lib' 'dbus')
optdepends=('xdg-utils: abrir links no navegador padrao')
provides=('argus-ide')
# argus-bin<0.2 são as versões antigas deste mesmo pacote (até 0.1.x); o
# argus-bin do AUR (0.38 em diante) não entra no conflito.
conflicts=('argus-ide' 'argus-bin<0.2')
options=('!debug')
source=("$PACOTE-\$pkgver.tar.gz")
sha256sums=('SKIP')

package() {
  install -Dm755 "\$srcdir/argus-desktop" "\$pkgdir/usr/bin/argus-desktop"
  install -Dm644 "\$srcdir/argus-desktop.desktop" "\$pkgdir/usr/share/applications/argus-desktop.desktop"
  install -Dm644 "\$srcdir/icons/32x32.png" "\$pkgdir/usr/share/icons/hicolor/32x32/apps/argus-desktop.png"
  install -Dm644 "\$srcdir/icons/128x128.png" "\$pkgdir/usr/share/icons/hicolor/128x128/apps/argus-desktop.png"
  install -Dm644 "\$srcdir/icons/256x256.png" "\$pkgdir/usr/share/icons/hicolor/256x256/apps/argus-desktop.png"
}
PKGBUILD

(
  cd "$TRABALHO"
  PKGDEST="$DEST" makepkg -f --nodeps --noconfirm
)

echo "pacote: $DEST/$PACOTE-$VERSAO-1-x86_64.pkg.tar.zst"
