#!/bin/sh
# Compile l'extension WidgetKit de Mokuro (MOK-64) sans projet Xcode : les outils en ligne de
# commande (swiftc + SDK macOS) suffisent. Produit macos-widget/build/MokuroWidget.appex,
# signé ad hoc avec ses droits (bac à sable obligatoire), que Tauri copie dans
# Mokuro.app/Contents/PlugIns (bundle.macOS.files de src-tauri/tauri.macos.conf.json).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
WIDGET_DIR="$ROOT/macos-widget"
OUT="$WIDGET_DIR/build/MokuroWidget.appex"
VERSION=$(plutil -extract version raw -o - "$ROOT/src-tauri/tauri.conf.json")
SDK=$(xcrun --sdk macosx --show-sdk-path)
ARCH=${MOKURO_WIDGET_ARCH:-$(uname -m)}

case "$VERSION" in
  *[!0-9A-Za-z.-]* | "") echo "Version invalide dans tauri.conf.json : $VERSION" >&2; exit 1 ;;
esac

rm -rf "$OUT"
mkdir -p "$OUT/Contents/MacOS"

# Une extension démarre par NSExtensionMain, pas par `main` : sans ce point d'entrée, que Xcode
# ajoute de lui-même, le widget plante au lancement et n'apparaît pas dans la galerie (MOK-72).
xcrun swiftc \
  -parse-as-library \
  -application-extension \
  -O \
  -target "$ARCH-apple-macos14.0" \
  -sdk "$SDK" \
  -Xlinker -e -Xlinker _NSExtensionMain \
  "$WIDGET_DIR"/Sources/*.swift \
  -o "$OUT/Contents/MacOS/MokuroWidget"

nm -u "$OUT/Contents/MacOS/MokuroWidget" | grep -q '_NSExtensionMain$' || {
  echo "Point d'entrée NSExtensionMain absent du widget" >&2
  exit 1
}

sed "s/__VERSION__/$VERSION/g" "$WIDGET_DIR/Info.plist" > "$OUT/Contents/Info.plist"
plutil -lint "$OUT/Contents/Info.plist" >/dev/null

codesign --force --sign - --options runtime \
  --entitlements "$WIDGET_DIR/MokuroWidget.entitlements" \
  "$OUT"
codesign --verify --strict "$OUT"
echo "Widget compilé : $OUT ($VERSION, $ARCH)"
