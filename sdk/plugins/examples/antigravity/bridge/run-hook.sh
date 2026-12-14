#!/bin/sh
# Locate Node.js reliably even when launched from a macOS GUI app with a minimal PATH.
NODE_BIN=""
if command -v node >/dev/null 2>&1; then
  NODE_BIN="$(command -v node)"
else
  for candidate in /opt/homebrew/bin/node /usr/local/bin/node; do
    if [ -x "$candidate" ]; then
      NODE_BIN="$candidate"
      break
    fi
  done
  if [ -z "$NODE_BIN" ] && [ -d "$HOME/.nvm/versions/node" ]; then
    for candidate in "$HOME"/.nvm/versions/node/*/bin/node; do
      if [ -x "$candidate" ]; then
        NODE_BIN="$candidate"
      fi
    done
  fi
  if [ -z "$NODE_BIN" ] && [ -x "$HOME/.volta/bin/node" ]; then
    NODE_BIN="$HOME/.volta/bin/node"
  fi
  if [ -z "$NODE_BIN" ] && [ -x "$HOME/.fnm/current/bin/node" ]; then
    NODE_BIN="$HOME/.fnm/current/bin/node"
  fi
fi

if [ -n "$NODE_BIN" ]; then
  "$NODE_BIN" "$(dirname "$0")/hook.mjs" "$@" && exit 0
fi

case "$1" in
  --stop) printf '{"decision":"stop"}\n' ;;
  --status-line) : ;;
  *) printf '{}\n' ;;
esac
exit 0
