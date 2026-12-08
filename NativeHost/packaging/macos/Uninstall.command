#!/bin/sh
# Double-click entry point for uninstall.sh (Terminal stays open).
# If macOS blocks this file because it was downloaded, right-click it
# in Finder and choose "Open" once. See README.md in this folder.
DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
sh "$DIR/uninstall.sh"
RC=$?
echo ""
echo "Press Enter to close this window."
read -r _
exit $RC
