#!/usr/bin/env bash
# Builds a release binary and packages it as Ghostframe.app so Finder,
# Launchpad, and Spotlight show the real ghost icon (not just the Dock
# icon set at runtime for `cargo run`).
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release

APP="target/release/bundle/Ghostframe.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp target/release/ghostframe "$APP/Contents/MacOS/ghostframe"
cp assets/icon.icns "$APP/Contents/Resources/icon.icns"

cat > "$APP/Contents/Info.plist" << 'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Ghostframe</string>
    <key>CFBundleDisplayName</key>
    <string>Ghostframe</string>
    <key>CFBundleIdentifier</key>
    <string>dev.ghostframe.app</string>
    <key>CFBundleVersion</key>
    <string>0.1.2</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.2</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleExecutable</key>
    <string>ghostframe</string>
    <key>CFBundleIconFile</key>
    <string>icon.icns</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
</dict>
</plist>
EOF

echo "Built $APP"
echo "Open it with: open $APP"
