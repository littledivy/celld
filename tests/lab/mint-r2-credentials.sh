#!/usr/bin/env bash
# Mint short-lived S3 credentials for exactly one R2 bucket. The long-lived
# parent token remains on the operator machine and is never copied to a VM.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")" && pwd)
STATE=${LAB_STATE_DIR:-"$HOME/.celld-lab"}
CONFIG=${LAB_CONFIG:-"$STATE/config.env"}
PARENT=${LAB_R2_PARENT_ENV:-"$STATE/r2-parent.env"}
OUTPUT=${LAB_R2_CREDENTIAL_ENV:-"$STATE/r2-credentials.env"}
TTL_SECONDS=${LAB_R2_TTL_SECONDS:-604800}

if [[ ! -f "$CONFIG" ]]; then
  echo "missing $CONFIG; run ./fleet.sh init" >&2
  exit 1
fi
if [[ ! -f "$PARENT" ]]; then
  echo "missing $PARENT" >&2
  echo "it must contain R2_PARENT_ACCESS_KEY_ID and either its S3 secret or API token" >&2
  exit 1
fi

# shellcheck disable=SC1090
source "$CONFIG"
# shellcheck disable=SC1090
source "$PARENT"

: "${LAB_BUCKET:?LAB_BUCKET is required}"
: "${LAB_R2_ACCOUNT_ID:?LAB_R2_ACCOUNT_ID is required}"
: "${LAB_R2_REGION:=auto}"
: "${R2_PARENT_ACCESS_KEY_ID:?R2_PARENT_ACCESS_KEY_ID is required}"
if [[ -z "${R2_PARENT_SECRET_ACCESS_KEY:-}" &&
  -z "${R2_PARENT_API_TOKEN:-}" ]]; then
  echo "R2_PARENT_SECRET_ACCESS_KEY or R2_PARENT_API_TOKEN is required" >&2
  exit 1
fi

if ! [[ "$TTL_SECONDS" =~ ^[0-9]+$ ]] ||
  ((TTL_SECONDS < 900 || TTL_SECONDS > 604800)); then
  echo "LAB_R2_TTL_SECONDS must be between 900 and 604800" >&2
  exit 2
fi

mkdir -p "$STATE"
chmod 700 "$STATE"
response=$(mktemp "$STATE/r2-response.XXXXXX")
credentials=$(mktemp "$STATE/r2-credentials.XXXXXX")
trap 'rm -f "$response" "$credentials"' EXIT
chmod 600 "$response" "$credentials"

body=$(jq -cn \
  --arg bucket "$LAB_BUCKET" \
  --arg parent "$R2_PARENT_ACCESS_KEY_ID" \
  --argjson ttl "$TTL_SECONDS" \
  '{
    bucket: $bucket,
    parentAccessKeyId: $parent,
    permission: "object-read-write",
    ttlSeconds: $ttl
  }')

status=000
if [[ -n "${R2_PARENT_API_TOKEN:-}" ]]; then
  status=$(curl -sS \
    -o "$response" \
    -w '%{http_code}' \
    -X POST \
    "https://api.cloudflare.com/client/v4/accounts/$LAB_R2_ACCOUNT_ID/r2/temp-access-credentials" \
    -H "Authorization: Bearer $R2_PARENT_API_TOKEN" \
    -H "Content-Type: application/json" \
    --data "$body") || status=000
fi

if [[ "$status" != 200 ]] || ! jq -e '.success == true' "$response" >/dev/null; then
  if [[ -n "${R2_PARENT_API_TOKEN:-}" ]]; then
    echo "Temporary Credentials API returned HTTP $status; using local signing" >&2
  else
    echo "parent API token not provided; using local signing" >&2
  fi
  export LAB_BUCKET LAB_R2_ACCOUNT_ID R2_PARENT_ACCESS_KEY_ID
  export R2_PARENT_API_TOKEN="${R2_PARENT_API_TOKEN:-}"
  export R2_PARENT_SECRET_ACCESS_KEY="${R2_PARENT_SECRET_ACCESS_KEY:-}"
  export LAB_R2_TTL_SECONDS="$TTL_SECONDS"
  deno run --allow-env "$ROOT/r2-local-credentials.ts" >"$response"
  jq -e '.success == true' "$response" >/dev/null
fi

jq -er \
  --arg endpoint "https://$LAB_R2_ACCOUNT_ID.r2.cloudflarestorage.com" \
  --arg bucket "$LAB_BUCKET" \
  --arg region "$LAB_R2_REGION" \
  --arg minted "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --argjson ttl "$TTL_SECONDS" \
  '
    .result
    | [
        "AWS_ACCESS_KEY_ID=" + (.accessKeyId | @sh),
        "AWS_SECRET_ACCESS_KEY=" + (.secretAccessKey | @sh),
        "AWS_SESSION_TOKEN=" + (.sessionToken | @sh),
        "AWS_REGION=" + ($region | @sh),
        "AWS_EC2_METADATA_DISABLED=true",
        "S3_ENDPOINT=" + ($endpoint | @sh),
        "CELLD_BUCKET=" + ($bucket | @sh),
        "LAB_R2_MINTED_AT=" + ($minted | @sh),
        "LAB_R2_TTL_SECONDS=" + (($ttl | tostring) | @sh)
      ]
    | .[]
  ' "$response" >"$credentials"

install -m 600 "$credentials" "$OUTPUT"
expires=$(date -u -r "$(( $(date +%s) + TTL_SECONDS ))" +%Y-%m-%dT%H:%M:%SZ 2>/dev/null ||
  date -u -d "@$(( $(date +%s) + TTL_SECONDS ))" +%Y-%m-%dT%H:%M:%SZ)
echo "minted bucket-only object-read-write credentials"
echo "bucket=$LAB_BUCKET expires=$expires output=$OUTPUT"
