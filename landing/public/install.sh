#!/bin/sh
set -eu

install_root="${CELLD_INSTALL_ROOT:-${HOME:-}/.local}"
release_base="${CELLD_RELEASES_URL:-https://github.com/denoland/celld/releases}"

if [ -z "$install_root" ] || [ "$install_root" = "/.local" ]; then
  echo "celld: set CELLD_INSTALL_ROOT because no home directory was detected" >&2
  exit 1
fi

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64|Linux-amd64)
    target="x86_64-unknown-linux-gnu"
    ;;
  Linux-aarch64|Linux-arm64)
    target="aarch64-unknown-linux-gnu"
    ;;
  Darwin-arm64|Darwin-aarch64)
    target="aarch64-apple-darwin"
    ;;
  *)
    echo "celld: no prebuilt release exists for $(uname -s) $(uname -m) yet" >&2
    exit 1
    ;;
esac

if [ -n "${CELLD_VERSION:-}" ]; then
  release_id="$CELLD_VERSION"
else
  # GitHub redirects latest/download/<asset> to the newest release's tag.
  # Resolve the tag once, then fetch every asset from that exact release so
  # a release published mid-install cannot mix versions.
  if ! effective="$(curl --proto '=https' --tlsv1.2 -fsSLI -o /dev/null \
    -w '%{url_effective}' "$release_base/latest/download/SHA256SUMS")"; then
    echo "celld: could not resolve the latest release from $release_base" >&2
    echo "celld: check your network, or pin one with CELLD_VERSION=vX.Y.Z" >&2
    exit 1
  fi
  release_id="${effective%/SHA256SUMS}"
  release_id="${release_id##*/}"
fi

case "$release_id" in
  v[0-9]*) ;;
  *)
    echo "celld: release version must be a tag such as v0.0.1" >&2
    exit 1
    ;;
esac
case "$release_id" in
  *[!0-9A-Za-z.-]*)
    echo "celld: release version contains invalid characters" >&2
    exit 1
    ;;
esac

bin_dir="$install_root/bin"
library_root="$install_root/lib/celld"
releases_dir="$library_root/releases"
release_dir="$releases_dir/$release_id"
mkdir -p "$bin_dir" "$releases_dir"
temporary_dir="$(mktemp -d "$library_root/.install.XXXXXX")"
trap '[ -z "$temporary_dir" ] || rm -rf "$temporary_dir"' EXIT HUP INT TERM
checksums="$temporary_dir/SHA256SUMS"

release_url="$release_base/download/$release_id"
echo "Downloading celld $release_id for $target"
if ! curl --proto '=https' --tlsv1.2 -fsSL \
  "$release_url/SHA256SUMS" -o "$checksums"; then
  echo "celld: failed to download $release_url/SHA256SUMS" >&2
  echo "celld: does release $release_id exist and is it public?" >&2
  exit 1
fi

download_and_verify() {
  release_name=$1
  destination=$2
  # Keep the download path distinct from its final staged path. GNU mv rejects
  # moving a file onto itself, which applies to top-level release documents
  # such as LICENSE when the two paths would otherwise be identical.
  archive="$temporary_dir/.download-$release_name"
  expected_sha256="$(awk -v name="$release_name" '$2 == name { print $1 }' "$checksums")"
  case "$expected_sha256" in
    *[!0-9a-f]*)
      echo "celld: release checksum file is invalid" >&2
      exit 1
      ;;
  esac
  if [ "${#expected_sha256}" -ne 64 ]; then
    echo "celld: release checksum is missing or invalid for $release_name" >&2
    exit 1
  fi

  if ! curl --proto '=https' --tlsv1.2 -fsSL \
    "$release_url/$release_name" -o "$archive"; then
    echo "celld: failed to download $release_url/$release_name" >&2
    exit 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    actual_sha256="$(sha256sum "$archive" | awk '{print $1}')"
  else
    actual_sha256="$(shasum -a 256 "$archive" | awk '{print $1}')"
  fi
  if [ "$actual_sha256" != "$expected_sha256" ]; then
    echo "celld: release checksum mismatch for $release_name" >&2
    exit 1
  fi
  mv "$archive" "$destination"
}

download_and_verify "celld-$target.gz" "$temporary_dir/celld.gz"
gzip -dc "$temporary_dir/celld.gz" > "$temporary_dir/celld"
chmod 755 "$temporary_dir/celld"
if awk -v name="litestream-$target.gz" '$2 == name { found = 1 } END { exit !found }' "$checksums"
then
  download_and_verify "litestream-$target.gz" "$temporary_dir/litestream.gz"
  gzip -dc "$temporary_dir/litestream.gz" > "$temporary_dir/litestream"
  chmod 755 "$temporary_dir/litestream"
  has_pinned_litestream=true
else
  has_pinned_litestream=false
fi

# A version directory is complete before it becomes reachable. Reusing an
# immutable SHA is allowed only when every retained byte matches a fresh,
# checksum-verified download.
rm -f "$temporary_dir/celld.gz" "$temporary_dir/litestream.gz" "$checksums"
if [ -e "$release_dir" ]; then
  for installed_file in "$temporary_dir"/*; do
    retained_file="$release_dir/$(basename "$installed_file")"
    if [ ! -f "$retained_file" ] || ! cmp -s "$installed_file" "$retained_file"; then
      echo "celld: retained release $release_id does not match published bytes" >&2
      exit 1
    fi
  done
else
  mv "$temporary_dir" "$release_dir"
  temporary_dir=""
fi

# Both entrypoints resolve through this one regular-file pointer. Every update
# and rollback is one atomic rename and therefore switches the celld/Litestream
# pair together on POSIX systems without relying on platform-specific symlink
# replacement behavior.
pointer="$library_root/.current.$$"
printf '%s\n' "$release_id" > "$pointer"
mv -f "$pointer" "$library_root/current"

launcher_celld="$library_root/.launch-celld.$$"
launcher_litestream="$library_root/.launch-litestream.$$"
cat > "$launcher_celld" <<'EOF'
#!/bin/sh
set -eu
release_root=$(CDPATH= cd -- "$(dirname "$0")/../lib/celld" && pwd)
release_id=$(cat "$release_root/current")
# Release tags (v0.0.1) and legacy hex ids; never a path.
case "$release_id" in
  ''|.*|*[!0-9A-Za-z.-]*) exit 126 ;;
esac
selected="$release_root/releases/$release_id"
if [ -z "${LITESTREAM_BIN+x}" ] && [ -x "$selected/litestream" ]; then
  LITESTREAM_BIN="$selected/litestream"
  export LITESTREAM_BIN
fi
exec "$selected/celld" "$@"
EOF
cat > "$launcher_litestream" <<'EOF'
#!/bin/sh
set -eu
release_root=$(CDPATH= cd -- "$(dirname "$0")/../lib/celld" && pwd)
release_id=$(cat "$release_root/current")
# Release tags (v0.0.1) and legacy hex ids; never a path.
case "$release_id" in
  ''|.*|*[!0-9A-Za-z.-]*) exit 126 ;;
esac
exec "$release_root/releases/$release_id/litestream" "$@"
EOF
chmod 755 "$launcher_celld" "$launcher_litestream"
mv -f "$launcher_celld" "$library_root/launch-celld"
mv -f "$launcher_litestream" "$library_root/launch-litestream"

install_entrypoint() {
  name=$1
  temporary_link="$bin_dir/.$name.$$"
  ln -s "../lib/celld/launch-$name" "$temporary_link"
  mv -f "$temporary_link" "$bin_dir/$name"
}

install_entrypoint celld
if [ "$has_pinned_litestream" = true ]; then
  install_entrypoint litestream
fi

celld_bin="$bin_dir/celld"
litestream_bin="$bin_dir/litestream"
if [ ! -x "$celld_bin" ]; then
  echo "celld: install completed but $celld_bin was not found" >&2
  exit 1
fi
if [ "$has_pinned_litestream" = true ] && [ ! -x "$litestream_bin" ]; then
  echo "celld: install completed but $litestream_bin was not found" >&2
  exit 1
fi

echo
echo "Installed celld at $celld_bin"
echo "Selected immutable release $release_id"
if [ "$has_pinned_litestream" = true ]; then
  echo "Installed its pinned Litestream at $litestream_bin"
else
  echo "This older release does not include pinned Litestream."
fi
echo
echo "Next:"
echo "  $celld_bin --help"
echo
echo "Deploy and run against your S3-compatible bucket:"
echo "  $celld_bin deploy . --bucket s3://YOUR_BUCKET"
echo "  $celld_bin --bucket s3://YOUR_BUCKET"

case ":${PATH:-}:" in
  *":$install_root/bin:"*) ;;
  *)
    echo
    echo "Add $install_root/bin to PATH:"
    echo "  export PATH=\"$install_root/bin:\$PATH\""
    ;;
esac
