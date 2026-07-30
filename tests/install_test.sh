#!/bin/sh
set -eu

test_root="$(mktemp -d)"
trap 'rm -rf "$test_root"' EXIT HUP INT TERM
fixture_root="$test_root/fixtures"
mock_bin="$test_root/mock-bin"
release_id="eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
mkdir -p "$fixture_root/channels" "$fixture_root/$release_id" "$mock_bin"
printf '%s\n' "$release_id" > "$fixture_root/channels/stable"

celld_payload="$test_root/celld"
cat > "$celld_payload" <<'EOF'
#!/bin/sh
if [ -n "${TEST_EXEC_MARKER:-}" ]; then
  printf 'executed\n' > "$TEST_EXEC_MARKER"
fi
exit 0
EOF
litestream_payload="$test_root/litestream"
cat > "$litestream_payload" <<'EOF'
#!/bin/sh
if [ -n "${TEST_LITESTREAM_EXEC_MARKER:-}" ]; then
  printf 'executed\n' > "$TEST_LITESTREAM_EXEC_MARKER"
fi
exit 0
EOF
chmod 755 "$celld_payload" "$litestream_payload"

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
  for component in celld litestream; do
    eval "payload=\${${component}_payload}"
    archive="$fixture_root/$release_id/$component-$target.gz"
    gzip -9 -n -c "$payload" > "$archive"
    printf '%s  %s\n' "$(sha256 "$archive")" "$component-$target.gz" >> "$checksums"
  done
done
for document in \
  LICENSE \
  LITESTREAM_LICENSE \
  third-party-notices.md \
  SECURITY.md \
  support.md \
  limitations.md; do
  printf '%s\n' "$document" > "$fixture_root/$release_id/$document"
  printf '%s  %s\n' \
    "$(sha256 "$fixture_root/$release_id/$document")" \
    "$document" >> "$checksums"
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
    TEST_LITESTREAM_EXEC_MARKER="$test_root/litestream-executed-$target" \
    PATH="$mock_bin:$PATH" \
    CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
    CELLD_INSTALL_ROOT="$install_root" \
    sh landing/public/install.sh >/dev/null
  cmp "$celld_payload" "$install_root/lib/celld/releases/$release_id/celld"
  cmp "$litestream_payload" "$install_root/lib/celld/releases/$release_id/litestream"
  test "$(cat "$install_root/lib/celld/current")" = "$release_id"
  test "$(readlink "$install_root/bin/celld")" = "../lib/celld/launch-celld"
  test "$(readlink "$install_root/bin/litestream")" = "../lib/celld/launch-litestream"
  cmp \
    "$fixture_root/$release_id/third-party-notices.md" \
    "$install_root/lib/celld/releases/$release_id/third-party-notices.md"
  if [ -e "$test_root/executed-$target" ]; then
    echo "installer executed the installed binary for $target" >&2
    exit 1
  fi
  if [ -e "$test_root/litestream-executed-$target" ]; then
    echo "installer executed Litestream for $target" >&2
    exit 1
  fi
}

run_case Darwin arm64 aarch64-apple-darwin
run_case Darwin x86_64 x86_64-apple-darwin
run_case Linux aarch64 aarch64-unknown-linux-gnu
run_case Linux x86_64 x86_64-unknown-linux-gnu

legacy_release_id="dddddddddddddddddddddddddddddddddddddddd"
legacy_root="$fixture_root/$legacy_release_id"
legacy_install="$test_root/legacy-install"
mkdir -p "$legacy_root" "$legacy_install/bin"
legacy_archive="$legacy_root/celld-x86_64-unknown-linux-gnu.gz"
gzip -9 -n -c "$celld_payload" > "$legacy_archive"
printf '%s  %s\n' \
  "$(sha256 "$legacy_archive")" \
  "celld-x86_64-unknown-linux-gnu.gz" > "$legacy_root/SHA256SUMS"
printf '%s\n' "$legacy_release_id" > "$fixture_root/channels/stable"
printf 'existing litestream\n' > "$legacy_install/bin/litestream"
TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  TEST_RELEASE_ROOT="$fixture_root" \
  PATH="$mock_bin:$PATH" \
  CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
  CELLD_INSTALL_ROOT="$legacy_install" \
  sh landing/public/install.sh >/dev/null
cmp "$celld_payload" "$legacy_install/lib/celld/releases/$legacy_release_id/celld"
test "$(cat "$legacy_install/bin/litestream")" = "existing litestream"
printf '%s\n' "$release_id" > "$fixture_root/channels/stable"

printf 'corrupt' >> "$fixture_root/$release_id/litestream-x86_64-unknown-linux-gnu.gz"
corrupt_install="$test_root/corrupt-install"
mkdir -p "$corrupt_install/bin"
printf 'previous celld\n' > "$corrupt_install/bin/celld"
printf 'previous litestream\n' > "$corrupt_install/bin/litestream"
if TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  TEST_RELEASE_ROOT="$fixture_root" \
  PATH="$mock_bin:$PATH" \
  CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
  CELLD_INSTALL_ROOT="$corrupt_install" \
  sh landing/public/install.sh >/dev/null 2>&1; then
  echo "installer accepted an artifact with the wrong checksum" >&2
  exit 1
fi
test "$(cat "$corrupt_install/bin/celld")" = "previous celld"
test "$(cat "$corrupt_install/bin/litestream")" = "previous litestream"
gzip -9 -n -c "$litestream_payload" \
  > "$fixture_root/$release_id/litestream-x86_64-unknown-linux-gnu.gz"

rollback_install="$test_root/rollback-install"
TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  TEST_RELEASE_ROOT="$fixture_root" \
  PATH="$mock_bin:$PATH" \
  CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
  CELLD_INSTALL_ROOT="$rollback_install" \
  sh landing/public/install.sh >/dev/null

next_release_id="abababababababababababababababababababab"
next_root="$fixture_root/$next_release_id"
mkdir -p "$next_root"
cp "$fixture_root/$release_id/"* "$next_root/"
printf '%s\n' "$next_release_id" > "$fixture_root/channels/stable"
printf 'corrupt' >> "$next_root/celld-x86_64-unknown-linux-gnu.gz"
if TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  TEST_RELEASE_ROOT="$fixture_root" \
  PATH="$mock_bin:$PATH" \
  CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
  CELLD_INSTALL_ROOT="$rollback_install" \
  sh landing/public/install.sh >/dev/null 2>&1; then
  echo "failed update unexpectedly changed the selected runtime pair" >&2
  exit 1
fi
test "$(cat "$rollback_install/lib/celld/current")" = "$release_id"
cp \
  "$fixture_root/$release_id/celld-x86_64-unknown-linux-gnu.gz" \
  "$next_root/celld-x86_64-unknown-linux-gnu.gz"

TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  TEST_RELEASE_ROOT="$fixture_root" \
  PATH="$mock_bin:$PATH" \
  CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
  CELLD_INSTALL_ROOT="$rollback_install" \
  sh landing/public/install.sh >/dev/null
test "$(cat "$rollback_install/lib/celld/current")" = "$next_release_id"

TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  TEST_RELEASE_ROOT="$fixture_root" \
  PATH="$mock_bin:$PATH" \
  CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
  CELLD_INSTALL_ROOT="$rollback_install" \
  CELLD_VERSION="$release_id" \
  sh landing/public/install.sh >/dev/null
test "$(cat "$rollback_install/lib/celld/current")" = "$release_id"
test -d "$rollback_install/lib/celld/releases/$next_release_id"

CELLD_INSTALL_ROOT="$rollback_install" sh landing/public/uninstall.sh >/dev/null
test ! -e "$rollback_install/bin/celld"
test ! -e "$rollback_install/bin/litestream"
test ! -e "$rollback_install/lib/celld"

foreign_install="$test_root/foreign-install"
mkdir -p "$foreign_install/bin" "$foreign_install/lib/celld"
printf 'foreign\n' > "$foreign_install/bin/litestream"
if CELLD_INSTALL_ROOT="$foreign_install" sh landing/public/uninstall.sh >/dev/null 2>&1; then
  echo "uninstaller removed an entrypoint it does not own" >&2
  exit 1
fi
test "$(cat "$foreign_install/bin/litestream")" = "foreign"
test -d "$foreign_install/lib/celld"

echo "installer runtime-pair matrix, rollback, uninstall, and checksum rejection passed"
