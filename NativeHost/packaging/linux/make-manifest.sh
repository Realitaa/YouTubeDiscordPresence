#!/bin/sh
# Generate a Native Messaging manifest for YouTubeDiscordPresence.
#
# Usage:
#   make-manifest.sh <chrome|firefox> <absolute-binary-path> [existing-manifest]
#
# Single source of truth for manifest shape, shared by install/uninstall.
# - chrome:  {"allowed_origins": ["chrome-extension://<store-id>/", ...]}
# - firefox: {"allowed_extensions": ["@youtubediscordpresence", ...]}
#
# If an existing manifest is given and is valid JSON, its allowed
# origins/extensions are preserved (union) and only `path` is updated to
# the newly installed binary. Production IDs are always included;
# development IDs are never added automatically, only kept if the user
# already had them in a manual manifest.
set -eu

KIND=${1:?usage: make-manifest.sh <chrome|firefox> <binary-path> [existing-manifest]}
BIN_PATH=${2:?usage: make-manifest.sh <chrome|firefox> <binary-path> [existing-manifest]}
EXISTING=${3:-}

HOST_NAME="com.ytdp.discord.presence"
DESCRIPTION="YouTubeDiscordPresence Rust Native Messaging Host"
PROD_ORIGIN="chrome-extension://hnmeidgkfcbpjjjpmjmpehjdljlaeaaa/"
PROD_EXTENSION="@youtubediscordpresence"

case "$BIN_PATH" in
  /*) ;;
  *) echo "make-manifest.sh: binary path must be absolute: $BIN_PATH" >&2; exit 1 ;;
esac

# Serialize with python3 when available (correct JSON escaping for any
# path); fall back to escaping the few characters that can appear in a
# JSON string via sed, which covers realistic Linux paths.
if command -v python3 >/dev/null 2>&1; then
  python3 - "$KIND" "$BIN_PATH" "$EXISTING" "$HOST_NAME" "$DESCRIPTION" "$PROD_ORIGIN" "$PROD_EXTENSION" <<'PY'
import json, sys

kind, bin_path, existing, name, desc, prod_origin, prod_ext = sys.argv[1:8]
extra_origins, extra_exts = [], []
if existing:
    try:
        with open(existing) as f:
            old = json.load(f)
        extra_origins = [o for o in old.get("allowed_origins", []) if isinstance(o, str)]
        extra_exts = [e for e in old.get("allowed_extensions", []) if isinstance(e, str)]
    except Exception:
        pass

def uniq(items):
    seen, out = set(), []
    for i in items:
        if i not in seen:
            seen.add(i); out.append(i)
    return out

manifest = {"name": name, "description": desc, "path": bin_path, "type": "stdio"}
if kind == "chrome":
    manifest["allowed_origins"] = uniq([prod_origin] + extra_origins)
elif kind == "firefox":
    manifest["allowed_extensions"] = uniq([prod_ext] + extra_exts)
else:
    sys.exit(f"unknown kind: {kind}")
print(json.dumps(manifest, indent=4))
PY
else
  esc() { printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'; }
  if [ "$KIND" = "chrome" ]; then
    field="allowed_origins"; first="$PROD_ORIGIN"
  elif [ "$KIND" = "firefox" ]; then
    field="allowed_extensions"; first="$PROD_EXTENSION"
  else
    echo "make-manifest.sh: unknown kind: $KIND" >&2; exit 1
  fi
  # NOTE: fallback drops union-with-existing; python3 is expected on Linux.
  cat <<JSON
{
    "name": "$(esc "$HOST_NAME")",
    "description": "$(esc "$DESCRIPTION")",
    "path": "$(esc "$BIN_PATH")",
    "type": "stdio",
    "$field": [
        "$(esc "$first")"
    ]
}
JSON
fi
