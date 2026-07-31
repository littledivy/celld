#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
variant=${1:-}
case "$variant" in
  A)
    fill=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
    color=2457ff
    ;;
  B)
    fill=BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB
    color=dc2f55
    ;;
  *)
    echo "usage: ./prepare.sh A|B" >&2
    exit 2
    ;;
esac

dist=${ASSET_OUTPUT_DIR:-"$ROOT/dist"}
if [[ -e "$dist" ]]; then
  rm -rf "$dist"
fi
install -d -m 755 "$dist/assets"

cat >"$dist/index.html" <<EOF
<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="celld-asset-version" content="$variant">
<link rel="stylesheet" href="/assets/site.css">
<main>celld release lab asset version $variant</main>
<script type="module" src="/assets/app.js"></script>
</html>
EOF

cat >"$dist/assets/app.js" <<EOF
export const assetVersion = "$variant";
document.querySelector("main").dataset.assetVersion = assetVersion;
EOF

cat >"$dist/assets/site.css" <<EOF
:root { color-scheme: light dark; --release-lab-accent: #$color; }
main { color: var(--release-lab-accent); }
EOF

# Exactly 1 MiB with variant-specific contents. The loop is deterministic and
# avoids checking a generated binary into the repository.
awk -v line="$fill" 'BEGIN { for (i = 0; i < 16384; i++) printf "%s", line }' \
  >"$dist/assets/large.bin"

cat >"$dist/_headers" <<EOF
/*
  X-Celld-Asset-Version: $variant
  Cache-Control: no-cache
/assets/*
  X-Celld-Asset-Version: $variant
  Cache-Control: public, max-age=31536000, immutable
EOF

cat >"$dist/_redirects" <<'EOF'
/legacy-app /assets/app.js 302
EOF

printf 'prepared static asset version %s (%s bytes)\n' \
  "$variant" "$(wc -c <"$dist/assets/large.bin")"
