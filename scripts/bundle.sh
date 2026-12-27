#!/bin/bash
# Builds "target/PDF Rust.app". Drag it to Applications to keep it.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release -p pdf-app
app="target/PDF Rust.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/pdf-rust "$app/Contents/MacOS/"
if [ ! -f target/icon.icns ] || [ scripts/icon.swift -nt target/icon.icns ]; then
  swift scripts/icon.swift target/icon.iconset
  iconutil --convert icns --output target/icon.icns target/icon.iconset
fi
cp target/icon.icns "$app/Contents/Resources/"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>PDF Rust</string>
  <key>CFBundleDisplayName</key><string>PDF Rust</string>
  <key>CFBundleIdentifier</key><string>io.github.filipvajgand.pdf-rust</string>
  <key>CFBundleExecutable</key><string>pdf-rust</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version:-0.1.0}</string>
  <key>CFBundleVersion</key><string>${version:-0.1.0}</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>PDF document</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>com.adobe.pdf</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
echo "$app"
