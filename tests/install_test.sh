#!/bin/sh
set -eu

test_root="$(mktemp -d)"
trap 'rm -rf "$test_root"' EXIT HUP INT TERM
fixture_root="$test_root/fixtures"
mock_bin="$test_root/mock-bin"
release_id="eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
mkdir -p "$fixture_root/channels" "$fixture_root/$release_id" "$mock_bin"
printf '%s\n' "$release_id" > "$fixture_root/channels/stable"

payload="$test_root/celld"
cat > "$payload" <<'EOF'
#!/bin/sh
if [ -n "${TEST_EXEC_MARKER:-}" ]; then
  printf 'executed\n' > "$TEST_EXEC_MARKER"
fi
exit 0
EOF
chmod 755 "$payload"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

checksums="$fixture_root/$release_id/SHA256SUMS"
: > "$checksums"
for target in \
  aarch64-apple-darwin \
  x86_64-apple-darwin \
  aarch64-unknown-linux-gnu \
  x86_64-unknown-linux-gnu; do
  archive="$fixture_root/$release_id/celld-$target.gz"
  gzip -9 -n -c "$payload" > "$archive"
  printf '%s  %s\n' "$(sha256 "$archive")" "celld-$target.gz" >> "$checksums"
done

cat > "$mock_bin/uname" <<'EOF'
#!/bin/sh
case "${1:-}" in
  -s) printf '%s\n' "$TEST_UNAME_SYSTEM" ;;
  -m) printf '%s\n' "$TEST_UNAME_MACHINE" ;;
  *) printf '%s\n' "$TEST_UNAME_SYSTEM" ;;
esac
EOF

cat > "$mock_bin/curl" <<'EOF'
#!/bin/sh
set -eu
output=""
url=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o)
      output="$2"
      shift 2
      ;;
    --proto)
      shift 2
      ;;
    --tlsv1.2)
      shift
      ;;
    -*)
      shift
      ;;
    *)
      url="$1"
      shift
      ;;
  esac
done
relative="${url#https://fixtures.invalid/releases/}"
source_file="$TEST_RELEASE_ROOT/$relative"
[ -f "$source_file" ]
if [ -n "$output" ]; then
  cp "$source_file" "$output"
else
  cat "$source_file"
fi
EOF
chmod 755 "$mock_bin/uname" "$mock_bin/curl"

run_case() {
  system=$1
  machine=$2
  target=$3
  install_root="$test_root/install-$target"
  TEST_UNAME_SYSTEM="$system" \
    TEST_UNAME_MACHINE="$machine" \
  TEST_RELEASE_ROOT="$fixture_root" \
    TEST_EXEC_MARKER="$test_root/executed-$target" \
    PATH="$mock_bin:$PATH" \
    CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
    CELLD_INSTALL_ROOT="$install_root" \
    sh landing/public/install.sh >/dev/null
  cmp "$payload" "$install_root/bin/celld"
  if [ -e "$test_root/executed-$target" ]; then
    echo "installer executed the installed binary for $target" >&2
    exit 1
  fi
}

run_case Darwin arm64 aarch64-apple-darwin
run_case Darwin x86_64 x86_64-apple-darwin
run_case Linux aarch64 aarch64-unknown-linux-gnu
run_case Linux x86_64 x86_64-unknown-linux-gnu

printf 'corrupt' >> "$fixture_root/$release_id/celld-x86_64-unknown-linux-gnu.gz"
if TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  TEST_RELEASE_ROOT="$fixture_root" \
  PATH="$mock_bin:$PATH" \
  CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
  CELLD_INSTALL_ROOT="$test_root/corrupt-install" \
  sh landing/public/install.sh >/dev/null 2>&1; then
  echo "installer accepted an artifact with the wrong checksum" >&2
  exit 1
fi

echo "installer matrix and checksum rejection passed"
