#!/bin/sh
# Uninstall the YouTubeDiscordPresence Native Messaging Host (Linux,
# per-user install created by install.sh). No sudo/root required.
#
# Removes only what the installer manages:
#   - ~/.local/lib/youtubediscordpresence/ (binary) — removed only when
#     it contains nothing but the installed binary (or is empty).
#   - A browser manifest is removed only when its `path` still points
#     at the installed binary. A hand-edited manifest pointing elsewhere
#     is left untouched and reported.
#
# Idempotent: safe to run repeatedly, including when nothing is installed.
set -eu

HOST_NAME="com.ytdp.discord.presence"
APP_LIB_DIR="$HOME/.local/lib/youtubediscordpresence"
BIN_DEST="$APP_LIB_DIR/youtubediscordpresence-host"

MANIFESTS="
$HOME/.config/google-chrome/NativeMessagingHosts/$HOST_NAME.json
$HOME/.config/chromium/NativeMessagingHosts/$HOST_NAME.json
$HOME/.config/BraveSoftware/Brave-Browser/NativeMessagingHosts/$HOST_NAME.json
$HOME/.mozilla/native-messaging-hosts/$HOST_NAME.json
"

for manifest in $MANIFESTS; do
  [ -f "$manifest" ] || continue
  if command -v python3 >/dev/null 2>&1; then
    p=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("path",""))' "$manifest" 2>/dev/null || true)
  else
    p=""
  fi
  if [ "$p" = "$BIN_DEST" ]; then
    rm -f "$manifest"
    echo "Removed manifest: $manifest"
  elif [ -n "$p" ]; then
    echo "Left in place (does not point at installer binary): $manifest -> $p"
  else
    echo "Left in place (cannot parse manifest path): $manifest"
  fi
done

if [ -d "$APP_LIB_DIR" ]; then
  extra=$(find "$APP_LIB_DIR" -type f ! -name 'youtubediscordpresence-host' | head -n 1)
  if [ -z "$extra" ]; then
    rm -rf "$APP_LIB_DIR"
    echo "Removed application directory: $APP_LIB_DIR"
  else
    rm -f "$BIN_DEST"
    echo "Removed binary; kept $APP_LIB_DIR (contains other files, first: $extra)"
  fi
fi

echo "Uninstall complete. Restart your browser if it is running."
