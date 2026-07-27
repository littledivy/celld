#!/bin/sh
set -eu

name=${1:-vite-chat}
case "$name" in
  ""|*[!a-z0-9-]*|-*|*-) echo "Project name must be a lowercase slug (for example: team-chat)." >&2; exit 2 ;;
esac

base=${CELLD_STARTER_BASE_URL:-https://celld.dev/starters/vite-chat}
if [ -e "$name" ]; then
  echo "$name already exists; choose a new directory." >&2
  exit 2
fi

mkdir -p "$name/src"
for file in package.json tsconfig.json vite.config.ts wrangler.jsonc worker.ts index.html \
  src/main.ts src/style.css src/html.d.ts; do
  curl -fsSL "$base/$file" -o "$name/$file"
done

printf '%s\n' \
  "Created $name." \
  "" \
  "Next:" \
  "  cd $name" \
  "  npm install" \
  "  npm run dev" \
  "" \
  "Deploy after enrolling celld:" \
  "  celld token" \
  "  # run the two export commands it prints" \
  "  npm run deploy" \
  "" \
  "Older preview binary without 'celld token'?" \
  "  Copy the same exports from https://celld.dev/control?view=deployments"
