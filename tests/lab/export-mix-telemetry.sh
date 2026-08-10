#!/usr/bin/env bash
# Export exact client-side mix windows from both standing drivers to Parquet.
# The fleet traces remain the server-side record. This dataset preserves the
# distinct logical-operation and transport-attempt ledgers seen by clients.
#
# usage: export-mix-telemetry.sh <from-utc> <to-utc> <output.parquet> [--upload]
set -euo pipefail

FROM=${1:?usage: export-mix-telemetry.sh <from-utc> <to-utc> <output.parquet> [--upload]}
TO=${2:?missing end time}
OUTPUT=${3:?missing output path}
UPLOAD=${4:-}
if [[ -n "$UPLOAD" && "$UPLOAD" != "--upload" ]]; then
  echo "unknown option: $UPLOAD" >&2
  exit 2
fi

STATE=${CELLD_LAB_STATE:-"$HOME/.celld-lab"}
CONFIG=${LAB_FLEETDRV_ENV:-"$STATE/config-fleetdrv.env"}
if [[ ! -f "$CONFIG" ]]; then
  echo "missing driver config: $CONFIG" >&2
  exit 1
fi
# shellcheck disable=SC1090
source "$CONFIG"
INVENTORY=${LAB_FLEETDRV_INVENTORY:-"$STATE/fleet-vms-$LAB_PREFIX.json"}
if [[ ! -f "$INVENTORY" ]]; then
  echo "missing driver inventory: $INVENTORY" >&2
  exit 1
fi

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
jsonl="$scratch/mix-windows.jsonl"
: >"$jsonl"

while IFS=$'\t' read -r name ip; do
  raw="$scratch/$name.log"
  ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o BatchMode=yes \
    "root@$ip" journalctl -u mix-driver --since "$FROM" --until "$TO" \
      --no-pager -o cat >"$raw" </dev/null
  jq -Rrc --arg source_vm "$name" '
    fromjson?
    | select(.event == "mix_window")
    | .source_vm = $source_vm
    | .attempt_kinds_json = (.attempt_kinds | tojson)
    | .logical_failure_kinds_json = (.logical_failure_kinds | tojson)
    | del(.attempt_kinds, .logical_failure_kinds)
  ' "$raw" >>"$jsonl"
done < <(jq -r '.[] | [.vm_name, .ipv4] | @tsv' "$INVENTORY")

if [[ ! -s "$jsonl" ]]; then
  echo "no mix_window events in [$FROM, $TO]" >&2
  exit 1
fi

mkdir -p "$(dirname "$OUTPUT")"
duckdb -c "
  COPY (
    SELECT
      time_unix_us::UBIGINT AS time_unix_us,
      to_timestamp(time_unix_us / 1000000.0) AS recorded_at,
      schema::UTINYINT AS schema,
      source_vm::VARCHAR AS source_vm,
      driver_id::VARCHAR AS driver_id,
      run_id::VARCHAR AS run_id,
      region::VARCHAR AS region,
      commit::VARCHAR AS commit,
      origin::VARCHAR AS origin,
      window_start_second::BIGINT AS window_start_second,
      window_end_second::BIGINT AS window_end_second,
      window_seconds::UINTEGER AS window_seconds,
      logical_offered::UBIGINT AS logical_offered,
      logical_ok::UBIGINT AS logical_ok,
      logical_first_attempt_ok::UBIGINT AS logical_first_attempt_ok,
      logical_retry_ok::UBIGINT AS logical_retry_ok,
      logical_failed::UBIGINT AS logical_failed,
      logical_failure_kinds_json::JSON AS logical_failure_kinds,
      attempts_total::UBIGINT AS attempts_total,
      attempts_failed::UBIGINT AS attempts_failed,
      attempt_kinds_json::JSON AS attempt_kinds,
      logical_latency_us_sum::UBIGINT AS logical_latency_us_sum,
      logical_latency_us_max::UBIGINT AS logical_latency_us_max
    FROM read_json_auto('$jsonl', format = 'newline_delimited')
    ORDER BY time_unix_us, driver_id
  ) TO '$OUTPUT' (FORMAT PARQUET, COMPRESSION ZSTD);
"

rows=$(duckdb -csv -noheader -c "SELECT count(*) FROM read_parquet('$OUTPUT')")
echo "wrote $rows exact client windows to $OUTPUT" >&2

if [[ "$UPLOAD" == "--upload" ]]; then
  credentials=${LAB_R2_CREDENTIAL_ENV:-"$STATE/r2-credentials.env"}
  if [[ ! -f "$credentials" ]]; then
    echo "missing R2 credentials: $credentials" >&2
    exit 1
  fi
  # shellcheck disable=SC1090
  set -a
  source "$credentials"
  set +a
  stamp=$(date -u +%Y/%m/%d/%H/%Y%m%dT%H%M%SZ)
  key="telemetry/load/mix/$stamp.parquet"
  aws s3 cp "$OUTPUT" "s3://$CELLD_BUCKET/$key" \
    --endpoint-url "$S3_ENDPOINT" --only-show-errors
  echo "uploaded s3://$CELLD_BUCKET/$key" >&2
fi
