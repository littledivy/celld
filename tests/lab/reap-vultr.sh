#!/usr/bin/env bash
# Delete only expired Vultr instances carrying the complete release-lab lease.
set -euo pipefail

OWNER_TAG=cells-release-lab
REAPER_TAG=cells-release-lab-auto-reap
API_BASE=${LAB_VULTR_API_BASE_URL:-https://api.vultr.com/v2}
NOW=${LAB_REAPER_NOW:-$(date +%s)}

case "${1:-}" in
  --dry-run)
    confirm=0
    ;;
  --confirm-expired)
    confirm=1
    ;;
  *)
    echo "usage: ./reap-vultr.sh --dry-run|--confirm-expired" >&2
    exit 2
    ;;
esac

if [[ ! "$NOW" =~ ^[0-9]+$ ]]; then
  echo "LAB_REAPER_NOW must be a Unix timestamp" >&2
  exit 2
fi
: "${VULTR_API_KEY:?VULTR_API_KEY is required}"

vultr_api() {
  local method=$1 path=$2 body=${3:-}
  local -a args=(
    --fail-with-body --silent --show-error
    --ipv4
    --request "$method"
    --header "Authorization: Bearer $VULTR_API_KEY"
    --header "Content-Type: application/json"
  )
  if [[ -n "$body" ]]; then
    args+=(--data "$body")
  fi
  curl "${args[@]}" "$API_BASE$path"
}

inventory=$(vultr_api GET "/instances?per_page=500")
if ! jq -e \
  '(.meta.total // (.instances | length)) <= (.instances | length)' \
  <<<"$inventory" >/dev/null; then
  echo "Vultr inventory exceeds one 500-instance page; refusing partial reaping" >&2
  exit 1
fi

candidates=$(jq -c \
  --arg owner "$OWNER_TAG" \
  --arg reaper "$REAPER_TAG" \
  --arg self "${LAB_REAPER_INSTANCE_ID:-}" \
  --argjson now "$NOW" \
  '
    [.instances[] |
      . as $instance |
      [(.tags // [])[] | select(test("^cells-release-lab-expires-[0-9]+$"))]
        as $expiry_tags |
      [(.tags // [])[] | select(
        . != $owner and . != $reaper and
        (test("^cells-release-lab-expires-[0-9]+$") | not)
      )] as $run_tags |
      select(
        ((.tags // []) | length) == 4 and
        ((.tags // []) | index($owner) != null) and
        ((.tags // []) | index($reaper) != null) and
        ($expiry_tags | length) == 1 and
        ($run_tags | length) == 1 and
        (.label | startswith($run_tags[0] + "-")) and
        (($expiry_tags[0] | sub("^cells-release-lab-expires-"; "") |
          tonumber) <= $now)
      ) |
      {
        id:.id,
        label:.label,
        run:$run_tags[0],
        expires_at:($expiry_tags[0] |
          sub("^cells-release-lab-expires-"; "") | tonumber)
      }
    ] | sort_by(.id == $self)
  ' <<<"$inventory")

count=$(jq 'length' <<<"$candidates")
if ((count == 0)); then
  echo "no expired Vultr release-lab instances"
  exit 0
fi

while IFS= read -r candidate; do
  id=$(jq -er '.id' <<<"$candidate")
  label=$(jq -er '.label' <<<"$candidate")
  expires_at=$(jq -er '.expires_at' <<<"$candidate")
  if ((confirm)); then
    vultr_api DELETE "/instances/$id" >/dev/null
    echo "deleted expired instance label=$label id=$id expires_at=$expires_at"
    if [[ "$id" == "${LAB_REAPER_INSTANCE_ID:-}" ]]; then
      if [[ -n "${LAB_REAPER_API_OWNER_USER_ID:-}" &&
            -n "${LAB_REAPER_ALLOWLIST_SUBNET:-}" ]]; then
        vultr_api DELETE \
          "/users/$LAB_REAPER_API_OWNER_USER_ID/ip-whitelist" \
          "$(jq -cn --arg subnet "$LAB_REAPER_ALLOWLIST_SUBNET" \
            '{subnet:$subnet,subnet_size:32}')" >/dev/null
        echo "removed dedicated reaper source $LAB_REAPER_ALLOWLIST_SUBNET/32"
      elif [[ -n "${LAB_REAPER_API_KEY_ID:-}" ]]; then
        vultr_api DELETE "/apikeys/$LAB_REAPER_API_KEY_ID" >/dev/null
        echo "revoked dedicated reaper API key id=$LAB_REAPER_API_KEY_ID"
      fi
    fi
  else
    echo "would delete expired instance label=$label id=$id expires_at=$expires_at"
  fi
done < <(jq -c '.[]' <<<"$candidates")
