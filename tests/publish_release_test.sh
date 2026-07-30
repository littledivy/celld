#!/bin/sh
set -eu

test_root="$(mktemp -d)"
trap 'rm -rf "$test_root"' EXIT HUP INT TERM
object_root="$test_root/objects"
artifact_root="$test_root/artifacts"
mock_aws="$test_root/aws"
log="$test_root/aws.log"
bucket="release-test"
commit="ffffffffffffffffffffffffffffffffffffffff"
mkdir -p "$object_root" "$artifact_root"

for target in \
  aarch64-apple-darwin \
  x86_64-apple-darwin \
  aarch64-unknown-linux-gnu \
  x86_64-unknown-linux-gnu; do
  printf '%s\n' "$target" > "$artifact_root/celld-$target.gz"
  printf '%s\n' "$target" > "$artifact_root/litestream-$target.gz"
done
for document in \
  LICENSE \
  LITESTREAM_LICENSE \
  THIRD_PARTY_NOTICES.md \
  SECURITY.md \
  SUPPORT.md \
  LIMITATIONS.md; do
  printf '%s\n' "$document" > "$artifact_root/$document"
done
printf 'checksums\n' > "$artifact_root/SHA256SUMS"
printf '{"commit":"%s"}\n' "$commit" > "$artifact_root/release.json"

cat > "$mock_aws" <<'EOF'
#!/bin/sh
set -eu

action=$1
subcommand=$2
shift 2

map_path() {
  case "$1" in
    s3://*)
      without_scheme="${1#s3://}"
      printf '%s/%s\n' "$TEST_OBJECT_ROOT" "${without_scheme#*/}"
      ;;
    *)
      printf '%s\n' "$1"
      ;;
  esac
}

if [ "$action" = "s3api" ] && [ "$subcommand" = "head-object" ]; then
  key=""
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --key)
        key=$2
        shift 2
        ;;
      --bucket|--endpoint-url)
        shift 2
        ;;
      *)
        shift
        ;;
    esac
  done
  [ -f "$TEST_OBJECT_ROOT/$key" ]
  exit
fi

[ "$action" = "s3" ] && [ "$subcommand" = "cp" ]
source_path=$1
destination_path=$2
source_path="$(map_path "$source_path")"
destination_path="$(map_path "$destination_path")"
mkdir -p "$(dirname "$destination_path")"
cp "$source_path" "$destination_path"
printf '%s\n' "$destination_path" >> "$TEST_AWS_LOG"
EOF
chmod 755 "$mock_aws"

publish() {
  TEST_OBJECT_ROOT="$object_root" \
    TEST_AWS_LOG="$log" \
    AWS_COMMAND="$mock_aws" \
    R2_ENDPOINT="https://fixtures.invalid" \
    R2_BUCKET="$bucket" \
    AWS_ACCESS_KEY_ID="test" \
    AWS_SECRET_ACCESS_KEY="test" \
    scripts/publish-release.sh "$@"
}

publish upload "$commit" "$artifact_root" edge >/dev/null
release_root="$object_root/public/releases/$commit"
test -f "$release_root/release.json"
test -f "$release_root/THIRD_PARTY_NOTICES.md"
test "$(cat "$object_root/public/releases/channels/edge")" = "$commit"
test "$(tail -1 "$log")" = "$object_root/public/releases/channels/edge"

publish upload "$commit" "$artifact_root" edge >/dev/null
publish promote "$commit" stable >/dev/null
test "$(cat "$object_root/public/releases/channels/stable")" = "$commit"

printf 'different\n' > "$artifact_root/SHA256SUMS"
if publish upload "$commit" "$artifact_root" edge >/dev/null 2>&1; then
  echo "publisher accepted different bytes for an existing commit" >&2
  exit 1
fi

echo "R2 upload immutability and channel ordering passed"
