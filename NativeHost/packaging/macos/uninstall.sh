#!/bin/sh
# Uninstall the YouTubeDiscordPresence Native Messaging Host (macOS,
# per-user install created by install.sh). No administrator rights.
#
# Removes only what the installer manages:
#   - ~/Library/Application Support/YouTubeDiscordPresence/ (binary),
#     removed only when it holds nothing but the installed binary.
#   - A browser manifest is removed only when its `path` still points
#     at the installed binary; hand-edited ones are left and reported.
#
# Idempotent: safe to run repeatedly, including when nothing installed.
set -eu

OS=$(uname -s)
if [ "$OS" != "Darwin" ]; then
  echo "uninstall.sh: supported only on macOS (detected: $OS). Use packaging/linux/uninstall.sh on Linux." >&2
  exit 1
fi

HOST_NAME="com.ytdp.discord.presence"
AS="$HOME/Library/Application Support"
APP_DIR="$AS/YouTubeDiscordPresence"
BIN_DEST="$APP_DIR/youtubediscordpresence-host"

# NOTE: paths contain spaces ("Application Support"), so iterate by
# line instead of word-splitting a list.
MANIFESTS="$AS/Google/Chrome/NativeMessagingHosts/$HOST_NAME.json
$AS/Chromium/NativeMessagingHosts/$HOST_NAME.json
$AS/BraveSoftware/Brave-Browser/NativeMessagingHosts/$HOST_NAME.json
$AS/Mozilla/NativeMessagingHosts/$HOST_NAME.json"

printf '%s\n' "$MANIFESTS" | while IFS= read -r manifest; do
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

if [ -d "$APP_DIR" ]; then
  extra=$(find "$APP_DIR" -type f ! -name 'youtubediscordpresence-host' | head -n 1)
  if [ -z "$extra" ]; then
    rm -rf "$APP_DIR"
    echo "Removed application directory: $APP_DIR"
  else
    rm -f "$BIN_DEST"
    echo "Removed binary; kept $APP_DIR (contains other files, first: $extra)"
  fi
fi

echo "Uninstall complete. Restart your browser if it is running."
