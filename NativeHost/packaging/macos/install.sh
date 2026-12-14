#!/bin/sh
# Install the YouTubeDiscordPresence Native Messaging Host for the
# current user on macOS. No administrator rights required.
#
#   ./install.sh [path-to-binary]
#
# Default binary: youtubediscordpresence-host next to this script
# (the distribution archive ships one universal arm64+x86_64 binary
# alongside install.sh) or ../../target/release/youtubediscordpresence-host
# when run from a source checkout after `cargo build --release`.
#
# Installs:
#   binary   ~/Library/Application Support/YouTubeDiscordPresence/youtubediscordpresence-host
#   manifest <browser NativeMessagingHosts dir>/com.ytdp.discord.presence.json
#            for each detected browser (Chrome/Chromium/Brave/Firefox)
#
# If a manifest already exists, its extra allowed origins/extensions
# are preserved; only its `path` is updated (same generator as Linux).
# Removes the quarantine attribute from the installed binary only
# (see README.md) so Chrome can spawn it.
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)

# --- environment validation ---
OS=$(uname -s)
ARCH=$(uname -m)
if [ "$OS" != "Darwin" ]; then
  echo "install.sh: supported only on macOS (detected: $OS). Use packaging/linux/install.sh on Linux." >&2
  exit 1
fi
case "$ARCH" in
  arm64)  WANT_ARCH=arm64 ;;
  x86_64) WANT_ARCH=x86_64 ;;
  *) echo "install.sh: unsupported CPU architecture: $ARCH" >&2; exit 1 ;;
esac

SRC=""
if [ $# -ge 1 ]; then
  SRC=$1
elif [ -f "$SCRIPT_DIR/youtubediscordpresence-host" ]; then
  SRC="$SCRIPT_DIR/youtubediscordpresence-host"
elif [ -f "$SCRIPT_DIR/../../target/release/youtubediscordpresence-host" ]; then
  SRC="$SCRIPT_DIR/../../target/release/youtubediscordpresence-host"
else
  echo "install.sh: binary not found next to the script or in ../../target/release/." >&2
  echo "Run it from the extracted macOS distribution archive (it ships the binary)," >&2
  echo "or pass an explicit path: ./install.sh /path/to/youtubediscordpresence-host" >&2
  exit 1
fi
if [ ! -f "$SRC" ]; then
  echo "install.sh: binary not found: $SRC" >&2
  exit 1
fi

HOST_NAME="com.ytdp.discord.presence"
APP_DIR="$HOME/Library/Application Support/YouTubeDiscordPresence"
BIN_DEST="$APP_DIR/youtubediscordpresence-host"
AS="$HOME/Library/Application Support"

# Browser manifest dirs (macOS locations), only if the browser appears installed.
BROWSERS=""
add_browser() { BROWSERS="$BROWSERS $1"; }
if [ -d "$AS/Google/Chrome" ] || [ -d "/Applications/Google Chrome.app" ]; then
  add_browser chrome
fi
if [ -d "$AS/Chromium" ] || [ -d "/Applications/Chromium.app" ]; then
  add_browser chromium
fi
if [ -d "$AS/BraveSoftware/Brave-Browser" ] || [ -d "/Applications/Brave Browser.app" ]; then
  add_browser brave
fi
if [ -d "$AS/Mozilla" ] || [ -d "/Applications/Firefox.app" ]; then
  add_browser firefox
fi
if [ -z "$BROWSERS" ]; then
  echo "install.sh: no supported browser detected (Chrome/Chromium/Brave/Firefox); aborting." >&2
  exit 1
fi

# 1. Install binary (overwrite = upgrade).
mkdir -p "$APP_DIR"
install -m 0755 "$SRC" "$BIN_DEST"
# The binary came from a local ZIP owned by the user; strip its
# quarantine flag so the browser can spawn it without a prompt.
# This touches only the file this installer just placed.
if command -v xattr >/dev/null 2>&1; then
  xattr -dr com.apple.quarantine "$BIN_DEST" 2>/dev/null || true
fi
echo "Installed host binary ($WANT_ARCH): $BIN_DEST"

# 2. Register with each detected browser.
for b in $BROWSERS; do
  case "$b" in
    chrome)   dir="$AS/Google/Chrome/NativeMessagingHosts";                 kind=chrome ;;
    chromium) dir="$AS/Chromium/NativeMessagingHosts";                      kind=chrome ;;
    brave)    dir="$AS/BraveSoftware/Brave-Browser/NativeMessagingHosts";    kind=chrome ;;
    firefox)  dir="$AS/Mozilla/NativeMessagingHosts";                       kind=firefox ;;
  esac
  mkdir -p "$dir"
  manifest="$dir/$HOST_NAME.json"
  tmp=$(mktemp)
  if [ -f "$manifest" ]; then
    sh "$SCRIPT_DIR/../linux/make-manifest.sh" "$kind" "$BIN_DEST" "$manifest" > "$tmp"
    echo "Updated existing $b manifest (extra origins preserved): $manifest"
  else
    sh "$SCRIPT_DIR/../linux/make-manifest.sh" "$kind" "$BIN_DEST" > "$tmp"
    echo "Wrote $b manifest: $manifest"
  fi
  mv "$tmp" "$manifest"
  chmod 0644 "$manifest"
done

cat <<EOF

Done. Installed for:$BROWSERS

Next steps:
  - Restart your browser (or reload the extension) so it picks up the host.
  - Make sure Discord desktop is running with "Share my activity" enabled.

To uninstall:  sh $SCRIPT_DIR/uninstall.sh
EOF
