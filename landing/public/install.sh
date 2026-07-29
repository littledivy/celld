#!/bin/sh
set -eu

install_root="${CELLD_INSTALL_ROOT:-${HOME:-}/.local}"
release_base="${CELLD_RELEASES_URL:-https://celld.dev/releases}"
channel="${CELLD_CHANNEL:-stable}"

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
  Darwin-x86_64)
    target="x86_64-apple-darwin"
    ;;
  *)
    echo "celld: no prebuilt release exists for $(uname -s) $(uname -m) yet" >&2
    exit 1
    ;;
esac

if [ -n "${CELLD_VERSION:-}" ]; then
  release_id="$CELLD_VERSION"
else
  case "$channel" in
    edge|stable) ;;
    *)
      echo "celld: CELLD_CHANNEL must be edge or stable" >&2
      exit 1
      ;;
  esac
  release_id="$(curl --proto '=https' --tlsv1.2 -fsSL "$release_base/channels/$channel")"
fi

case "$release_id" in
  *[!0-9a-f]*)
    echo "celld: release channel returned an invalid commit SHA" >&2
    exit 1
    ;;
esac
if [ "${#release_id}" -ne 40 ] && [ "${#release_id}" -ne 64 ]; then
  echo "celld: release channel returned an invalid commit SHA" >&2
  exit 1
fi

mkdir -p "$install_root/bin"
celld_bin="$install_root/bin/celld"
litestream_bin="$install_root/bin/litestream"
temporary_dir="$(mktemp -d)"
trap 'rm -rf "$temporary_dir"' EXIT HUP INT TERM
checksums="$temporary_dir/SHA256SUMS"

echo "Downloading celld $release_id for $target"
curl --proto '=https' --tlsv1.2 -fsSL \
  "$release_base/$release_id/SHA256SUMS" -o "$checksums"

download_and_verify() {
  component=$1
  release_name="$component-$target.gz"
  archive="$temporary_dir/$release_name"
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

  curl --proto '=https' --tlsv1.2 -fsSL \
    "$release_base/$release_id/$release_name" -o "$archive"
  if command -v sha256sum >/dev/null 2>&1; then
    actual_sha256="$(sha256sum "$archive" | awk '{print $1}')"
  else
    actual_sha256="$(shasum -a 256 "$archive" | awk '{print $1}')"
  fi
  if [ "$actual_sha256" != "$expected_sha256" ]; then
    echo "celld: release checksum mismatch for $release_name" >&2
    exit 1
  fi
  gzip -dc "$archive" > "$temporary_dir/$component"
  chmod 755 "$temporary_dir/$component"
}

download_and_verify celld
if awk -v name="litestream-$target.gz" '$2 == name { found = 1 } END { exit !found }' "$checksums"
then
  download_and_verify litestream
  has_pinned_litestream=true
else
  has_pinned_litestream=false
fi

# Install the dependency first and celld last. Each rename is atomic; a process
# that observes the new celld therefore also observes its pinned sibling.
if [ "$has_pinned_litestream" = true ]; then
  mv "$temporary_dir/litestream" "$litestream_bin"
fi
mv "$temporary_dir/celld" "$celld_bin"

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
