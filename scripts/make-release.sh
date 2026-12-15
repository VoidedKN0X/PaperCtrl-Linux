#!/bin/sh
# Builds the phone release tarball: PaperCtrl-Linux-<version>-aarch64-alpine.tar.gz
# (paperctrl, icon, desktop entry, install.sh).
set -eu
cd "$(dirname "$0")/.."
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sh scripts/build-phone.sh --release
R=target/release-pkg/PaperCtrl-Linux-$V-aarch64-alpine
rm -rf "$R"; mkdir -p "$R"
cp target/aarch64-unknown-linux-musl/release/paperctrl "$R/"
cp data/com.vknxworks.PaperCtrl.desktop data/com.vknxworks.PaperCtrl.metainfo.xml data/icons/com.vknxworks.PaperCtrl.png LICENSE "$R/"
cat > "$R/install.sh" <<'INST'
#!/bin/sh
# Installs PaperCtrl for the current user (no root). Run on the phone:  sh install.sh
# Needs: gtk4.0 libadwaita gnome-keyring poppler-glib, and for the scanner
# gst-plugins-good gst-plugins-bad gst-plugin-pipewire
#   sudo apk add gtk4.0 libadwaita gnome-keyring poppler-glib gst-plugins-good gst-plugins-bad gst-plugin-pipewire
set -eu
cd "$(dirname "$0")"
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
install -m 755 paperctrl ~/.local/bin/
sed "s#^Exec=paperctrl#Exec=$HOME/.local/bin/paperctrl#" com.vknxworks.PaperCtrl.desktop > ~/.local/share/applications/com.vknxworks.PaperCtrl.desktop
install -m 644 com.vknxworks.PaperCtrl.png ~/.local/share/icons/hicolor/256x256/apps/
pkill -x paperctrl 2>/dev/null || true
gtk4-update-icon-cache -q -t -f ~/.local/share/icons/hicolor 2>/dev/null || true
update-desktop-database -q ~/.local/share/applications 2>/dev/null || true
echo "PaperCtrl installed. Open it from the app grid."
INST
chmod +x "$R/install.sh"
tar -czf "$R.tar.gz" -C target/release-pkg "$(basename "$R")"
sha256sum "$R.tar.gz" | sed 's# .*/#  #' > "$R.tar.gz.sha256"
echo "$R.tar.gz"
