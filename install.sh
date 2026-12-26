#!/bin/sh
set -e
cd "$(dirname "$0")"
for c in cargo pkexec curl; do
  command -v $c >/dev/null || { echo "Please install: $c"; exit 1; }
done
cargo build --release
mkdir -p "$HOME/.local/bin" "$HOME/.local/share/applications" "$HOME/Downloads"
cp target/release/kernel-hero "$HOME/.local/bin/"
cat > "$HOME/.local/share/applications/kernel-hero.desktop" <<END
[Desktop Entry]
Type=Application
Name=Kernel Hero
Exec="$HOME/.local/bin/kernel-hero" --gui
Icon=system-run
Terminal=false
Categories=System;
END
echo "Installed. Open 'Kernel Hero' from your applications menu."
