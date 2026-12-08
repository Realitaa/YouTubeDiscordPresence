#!/bin/sh
# Install the YouTubeDiscordPresence Native Messaging Host for the
# current user on Linux. No sudo/root required.
#
#   ./install.sh [path-to-binary]
#
# Default binary: ../../target/release/youtubediscordpresence-host relative
# to this script when run from a source checkout (i.e. run
# `cargo build --release` in NativeHost/ first). In the distribution
# ZIP the binary sits next to this script instead; both layouts are
# searched. Or pass an explicit prebuilt binary path.
#
# Installs:
#   binary   ~/.local/lib/youtubediscordpresence/youtubediscordpresence-host
#   manifest <browser config dir>/NativeMessagingHosts/com.ytdp.discord.presence.json
#            for each detected browser (Chrome/Chromium/Brave/Firefox)
#
# If a manifest already exists (e.g. hand-written), its extra allowed
# origins/extensions are preserved; only its `path` is updated. See
# uninstall.sh to remove everything this installer managed.
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SRC=${1:-}
if [ -z "$SRC" ]; then
  for cand in "$SCRIPT_DIR/../../target/release/youtubediscordpresence-host" \
              "$SCRIPT_DIR/youtubediscordpresence-host" \
              "$SCRIPT_DIR/../target/release/youtubediscordpresence-host"; do
    if [ -f "$cand" ]; then SRC=$cand; break; fi
  done
  SRC=${SRC:-"$SCRIPT_DIR/../../target/release/youtubediscordpresence-host"}
fi

HOST_NAME="com.ytdp.discord.presence"
APP_LIB_DIR="$HOME/.local/lib/youtubediscordpresence"
BIN_DEST="$APP_LIB_DIR/youtubediscordpresence-host"

if [ ! -f "$SRC" ]; then
  echo "install.sh: binary not found: $SRC" >&2
  echo "Build first: (cd NativeHost && cargo build --release)" >&2
  echo "Or pass a prebuilt binary: ./install.sh /path/to/youtubediscordpresence-host" >&2
  exit 1
fi

# Browser manifest dirs, only for browsers that appear installed.
BROWSERS=""
add_browser() { BROWSERS="$BROWSERS $1"; }
if command -v google-chrome >/dev/null 2>&1 || [ -d "$HOME/.config/google-chrome" ]; then
  add_browser chrome
fi
if command -v chromium >/dev/null 2>&1 || command -v chromium-browser >/dev/null 2>&1 || [ -d "$HOME/.config/chromium" ]; then
  add_browser chromium
fi
if command -v brave-browser >/dev/null 2>&1 || [ -d "$HOME/.config/BraveSoftware" ]; then
  add_browser brave
fi
if command -v firefox >/dev/null 2>&1 || [ -d "$HOME/.mozilla" ]; then
  add_browser firefox
fi
if [ -z "$BROWSERS" ]; then
  echo "install.sh: no supported browser detected (Chrome/Chromium/Brave/Firefox); aborting." >&2
  exit 1
fi

# 1. Install binary (overwrite = upgrade).
mkdir -p "$APP_LIB_DIR"
install -m 0755 "$SRC" "$BIN_DEST"
echo "Installed host binary: $BIN_DEST"

# 2. Register with each detected browser.
for b in $BROWSERS; do
  case "$b" in
    chrome)   dir="$HOME/.config/google-chrome/NativeMessagingHosts";            kind=chrome ;;
    chromium) dir="$HOME/.config/chromium/NativeMessagingHosts";               kind=chrome ;;
    brave)    dir="$HOME/.config/BraveSoftware/Brave-Browser/NativeMessagingHosts"; kind=chrome ;;
    firefox)  dir="$HOME/.mozilla/native-messaging-hosts";                      kind=firefox ;;
  esac
  mkdir -p "$dir"
  manifest="$dir/$HOST_NAME.json"
  tmp=$(mktemp)
  if [ -f "$manifest" ] && [ "$manifest" != "$BIN_DEST" ]; then
    sh "$SCRIPT_DIR/make-manifest.sh" "$kind" "$BIN_DEST" "$manifest" > "$tmp"
    echo "Updated existing $b manifest (extra origins preserved): $manifest"
  else
    sh "$SCRIPT_DIR/make-manifest.sh" "$kind" "$BIN_DEST" > "$tmp"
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
