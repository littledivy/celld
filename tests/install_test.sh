#!/bin/sh
set -eu

test_root="$(mktemp -d)"
trap 'rm -rf "$test_root"' EXIT HUP INT TERM
fixture_root="$test_root/fixtures"
mock_bin="$test_root/mock-bin"
release_id="v0.0.1"
mkdir -p "$fixture_root/download/$release_id" "$mock_bin"
printf '%s\n' "$release_id" > "$fixture_root/latest"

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

populate_release() {
  tag=$1
  with_litestream=$2
  release_root="$fixture_root/download/$tag"
  mkdir -p "$release_root"
  release_checksums="$release_root/SHA256SUMS"
  : > "$release_checksums"
  for target in \
    aarch64-apple-darwin \
    aarch64-unknown-linux-gnu \
    x86_64-unknown-linux-gnu; do
    components="celld"
    if [ "$with_litestream" = true ]; then
      components="celld litestream"
    fi
    for component in $components; do
      eval "payload=\${${component}_payload}"
      archive="$release_root/$component-$target.gz"
      gzip -9 -n -c "$payload" > "$archive"
      printf '%s  %s\n' \
        "$(sha256 "$archive")" "$component-$target.gz" >> "$release_checksums"
    done
  done
  for document in \
    LICENSE \
    LITESTREAM_LICENSE \
    third-party-notices.md \
    security.md \
    support.md \
    limitations.md; do
    printf '%s\n' "$document" > "$release_root/$document"
    printf '%s  %s\n' \
      "$(sha256 "$release_root/$document")" \
      "$document" >> "$release_checksums"
  done
}

populate_release "$release_id" true

cat > "$mock_bin/uname" <<'EOF'
#!/bin/sh
case "${1:-}" in
  -s) printf '%s\n' "$TEST_UNAME_SYSTEM" ;;
  -m) printf '%s\n' "$TEST_UNAME_MACHINE" ;;
  *) printf '%s\n' "$TEST_UNAME_SYSTEM" ;;
esac
EOF

# Emulates the two curl shapes the installer uses against GitHub: a HEAD
# request with -w %{url_effective} that resolves latest/download/<asset> to
# the newest tag's URL, and plain asset GETs under download/<tag>/.
cat > "$mock_bin/curl" <<'EOF'
#!/bin/sh
set -eu
output=""
url=""
resolve_effective=false
while [ "$#" -gt 0 ]; do
  case "$1" in
    -o)
      output="$2"
      shift 2
      ;;
    -w)
      case "$2" in
        *url_effective*) resolve_effective=true ;;
      esac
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
base="https://fixtures.invalid/releases"
if [ "$resolve_effective" = true ]; then
  asset="${url##*/}"
  latest="$(cat "$TEST_RELEASE_ROOT/latest")"
  [ -f "$TEST_RELEASE_ROOT/download/$latest/$asset" ]
  printf '%s' "$base/download/$latest/$asset"
  exit 0
fi
relative="${url#"$base"/}"
source_file="$TEST_RELEASE_ROOT/$relative"
[ -f "$source_file" ]
if [ -n "$output" ]; then
  cp "$source_file" "$output"
else
  cat "$source_file"
fi
EOF
chmod 755 "$mock_bin/uname" "$mock_bin/curl"

run_installer() {
  env \
    TEST_RELEASE_ROOT="$fixture_root" \
    PATH="$mock_bin:$PATH" \
    CELLD_RELEASES_URL="https://fixtures.invalid/releases" \
    "$@" \
    sh landing/public/install.sh
}

run_case() {
  system=$1
  machine=$2
  target=$3
  install_root="$test_root/install-$target"
  run_installer \
    TEST_UNAME_SYSTEM="$system" \
    TEST_UNAME_MACHINE="$machine" \
    TEST_EXEC_MARKER="$test_root/executed-$target" \
    TEST_LITESTREAM_EXEC_MARKER="$test_root/litestream-executed-$target" \
    CELLD_INSTALL_ROOT="$install_root" >/dev/null
  cmp "$celld_payload" "$install_root/lib/celld/releases/$release_id/celld"
  cmp \
    "$litestream_payload" \
    "$install_root/lib/celld/releases/$release_id/litestream"
  test "$(cat "$install_root/lib/celld/current")" = "$release_id"
  test "$(readlink "$install_root/bin/celld")" = "../lib/celld/launch-celld"
  test "$(readlink "$install_root/bin/litestream")" = \
    "../lib/celld/launch-litestream"
  cmp \
    "$fixture_root/download/$release_id/third-party-notices.md" \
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
run_case Linux aarch64 aarch64-unknown-linux-gnu
run_case Linux x86_64 x86_64-unknown-linux-gnu

# An Intel Mac has no prebuilt release and must be told so.
if TEST_UNAME_SYSTEM=Darwin TEST_UNAME_MACHINE=x86_64 \
  run_installer CELLD_INSTALL_ROOT="$test_root/intel-mac" >/dev/null 2>&1; then
  echo "installer accepted an unsupported host" >&2
  exit 1
fi

# A release without a pinned Litestream installs celld alone and does not
# shadow an operator's own litestream entrypoint.
nolite_release="v0.0.0"
populate_release "$nolite_release" false
rm "$fixture_root/download/$nolite_release/LITESTREAM_LICENSE"
grep -v ' LITESTREAM_LICENSE$' \
  "$fixture_root/download/$nolite_release/SHA256SUMS" \
  > "$fixture_root/download/$nolite_release/SHA256SUMS.tmp"
mv "$fixture_root/download/$nolite_release/SHA256SUMS.tmp" \
  "$fixture_root/download/$nolite_release/SHA256SUMS"
nolite_install="$test_root/nolite-install"
mkdir -p "$nolite_install/bin"
printf 'existing litestream\n' > "$nolite_install/bin/litestream"
run_installer \
  TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  CELLD_INSTALL_ROOT="$nolite_install" \
  CELLD_VERSION="$nolite_release" >/dev/null
cmp "$celld_payload" \
  "$nolite_install/lib/celld/releases/$nolite_release/celld"
test "$(cat "$nolite_install/bin/litestream")" = "existing litestream"

# An invalid pinned version must be rejected before any download.
for bad_version in "../evil" "0.0.1" "v0.0.1/../x" "stable"; do
  if run_installer \
    TEST_UNAME_SYSTEM=Linux \
    TEST_UNAME_MACHINE=x86_64 \
    CELLD_INSTALL_ROOT="$test_root/bad-version-install" \
    CELLD_VERSION="$bad_version" >/dev/null 2>&1; then
    echo "installer accepted invalid version: $bad_version" >&2
    exit 1
  fi
done

printf 'corrupt' >> \
  "$fixture_root/download/$release_id/litestream-x86_64-unknown-linux-gnu.gz"
corrupt_install="$test_root/corrupt-install"
mkdir -p "$corrupt_install/bin"
printf 'previous celld\n' > "$corrupt_install/bin/celld"
printf 'previous litestream\n' > "$corrupt_install/bin/litestream"
if run_installer \
  TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  CELLD_INSTALL_ROOT="$corrupt_install" >/dev/null 2>&1; then
  echo "installer accepted an artifact with the wrong checksum" >&2
  exit 1
fi
test "$(cat "$corrupt_install/bin/celld")" = "previous celld"
test "$(cat "$corrupt_install/bin/litestream")" = "previous litestream"
gzip -9 -n -c "$litestream_payload" \
  > "$fixture_root/download/$release_id/litestream-x86_64-unknown-linux-gnu.gz"

rollback_install="$test_root/rollback-install"
run_installer \
  TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  CELLD_INSTALL_ROOT="$rollback_install" >/dev/null

next_release_id="v0.0.2"
populate_release "$next_release_id" true
printf '%s\n' "$next_release_id" > "$fixture_root/latest"
printf 'corrupt' >> \
  "$fixture_root/download/$next_release_id/celld-x86_64-unknown-linux-gnu.gz"
if run_installer \
  TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  CELLD_INSTALL_ROOT="$rollback_install" >/dev/null 2>&1; then
  echo "failed update unexpectedly changed the selected runtime pair" >&2
  exit 1
fi
test "$(cat "$rollback_install/lib/celld/current")" = "$release_id"
cp \
  "$fixture_root/download/$release_id/celld-x86_64-unknown-linux-gnu.gz" \
  "$fixture_root/download/$next_release_id/celld-x86_64-unknown-linux-gnu.gz"

run_installer \
  TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  CELLD_INSTALL_ROOT="$rollback_install" >/dev/null
test "$(cat "$rollback_install/lib/celld/current")" = "$next_release_id"

run_installer \
  TEST_UNAME_SYSTEM=Linux \
  TEST_UNAME_MACHINE=x86_64 \
  CELLD_INSTALL_ROOT="$rollback_install" \
  CELLD_VERSION="$release_id" >/dev/null
test "$(cat "$rollback_install/lib/celld/current")" = "$release_id"
test -d "$rollback_install/lib/celld/releases/$next_release_id"

# A retained legacy hex release keeps launching through the entrypoints.
legacy_hex="dddddddddddddddddddddddddddddddddddddddd"
mkdir -p "$rollback_install/lib/celld/releases/$legacy_hex"
cp "$celld_payload" "$rollback_install/lib/celld/releases/$legacy_hex/celld"
chmod 755 "$rollback_install/lib/celld/releases/$legacy_hex/celld"
printf '%s\n' "$legacy_hex" > "$rollback_install/lib/celld/current"
TEST_EXEC_MARKER="$test_root/legacy-executed" \
  "$rollback_install/bin/celld"
test -e "$test_root/legacy-executed"
printf '%s\n' "$release_id" > "$rollback_install/lib/celld/current"

CELLD_INSTALL_ROOT="$rollback_install" sh landing/public/uninstall.sh >/dev/null
test ! -e "$rollback_install/bin/celld"
test ! -e "$rollback_install/bin/litestream"
test ! -e "$rollback_install/lib/celld"

foreign_install="$test_root/foreign-install"
mkdir -p "$foreign_install/bin" "$foreign_install/lib/celld"
printf 'foreign\n' > "$foreign_install/bin/litestream"
if CELLD_INSTALL_ROOT="$foreign_install" \
  sh landing/public/uninstall.sh >/dev/null 2>&1; then
  echo "uninstaller removed an entrypoint it does not own" >&2
  exit 1
fi
test "$(cat "$foreign_install/bin/litestream")" = "foreign"
test -d "$foreign_install/lib/celld"

echo "installer version matrix, pinning, rollback, uninstall, and checksum rejection passed"
