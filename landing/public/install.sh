#!/bin/sh
set -eu

install_root="${CELLD_INSTALL_ROOT:-${HOME:-}/.local}"
release_base="${CELLD_RELEASES_URL:-https://github.com/denoland/celld/releases}"

if [ -z "$install_root" ] || [ "$install_root" = "/.local" ]; then
  echo "celld: set CELLD_INSTALL_ROOT because no home directory was detected" >&2
  exit 1
fi

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64|Linux-amd64) target="x86_64-unknown-linux-gnu" ;;
  Linux-aarch64|Linux-arm64) target="aarch64-unknown-linux-gnu" ;;
  Darwin-arm64|Darwin-aarch64) target="aarch64-apple-darwin" ;;
  *)
    echo "celld: no prebuilt release exists for $(uname -s) $(uname -m) yet" >&2
    exit 1
    ;;
esac

if [ -n "${CELLD_VERSION:-}" ]; then
  version="$CELLD_VERSION"
else
  # GitHub redirects latest/download/<asset> to the newest release's tag.
  if ! effective="$(curl --proto '=https' --tlsv1.2 -fsSLI -o /dev/null \
    -w '%{url_effective}' "$release_base/latest/download/SHA256SUMS")"; then
    echo "celld: could not resolve the latest release from $release_base" >&2
    echo "celld: check your network, or pin one with CELLD_VERSION=vX.Y.Z" >&2
    exit 1
  fi
  version="${effective%/SHA256SUMS}"
  version="${version##*/}"
fi

# A version tag, never a path.
case "$version" in
  v[0-9]*) ;;
  *) echo "celld: release version must be a tag such as v0.0.1" >&2; exit 1 ;;
esac
case "$version" in
  *[!0-9A-Za-z.-]*)
    echo "celld: release version contains invalid characters" >&2
    exit 1
    ;;
esac

bin_dir="$install_root/bin"
release_dir="$install_root/lib/celld/releases/$version"
release_url="$release_base/download/$version"
mkdir -p "$bin_dir" "$install_root/lib/celld/releases"

if [ ! -x "$release_dir/celld" ]; then
  staging="$(mktemp -d "$install_root/lib/celld/.install.XXXXXX")"
  trap '[ -z "$staging" ] || rm -rf "$staging"' EXIT HUP INT TERM
  echo "Downloading celld $version for $target"
  for name in SHA256SUMS "celld-$target.gz"; do
    if ! curl --proto '=https' --tlsv1.2 -fsSL \
      "$release_url/$name" -o "$staging/$name"; then
      echo "celld: failed to download $release_url/$name" >&2
      echo "celld: does release $version exist and is it public?" >&2
      exit 1
    fi
  done
  expected="$(awk -v name="celld-$target.gz" \
    '$2 == name { print $1 }' "$staging/SHA256SUMS")"
  case "$expected" in
    *[!0-9a-f]*) expected="" ;;
  esac
  if [ "${#expected}" -ne 64 ]; then
    echo "celld: release checksum is missing or invalid" >&2
    exit 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$staging/celld-$target.gz" | awk '{print $1}')"
  else
    actual="$(shasum -a 256 "$staging/celld-$target.gz" | awk '{print $1}')"
  fi
  if [ "$actual" != "$expected" ]; then
    echo "celld: release checksum mismatch" >&2
    exit 1
  fi
  gzip -dc "$staging/celld-$target.gz" > "$staging/celld"
  chmod 755 "$staging/celld"
  rm "$staging/celld-$target.gz" "$staging/SHA256SUMS"
  # The release directory appears only after verification, atomically.
  mv "$staging" "$release_dir"
  staging=""
fi

# The entrypoint is one symlink, swapped atomically; rerunning with a
# previous CELLD_VERSION is a rollback.
swap="$bin_dir/.celld.$$"
ln -s "../lib/celld/releases/$version/celld" "$swap"
mv -f "$swap" "$bin_dir/celld"

echo
echo "Installed celld $version at $bin_dir/celld"
echo "celld also needs litestream (https://litestream.io) on PATH to run"
echo "a node, and esbuild for 'celld deploy'."
echo
echo "Next:"
echo "  $bin_dir/celld --help"

case ":${PATH:-}:" in
  *":$install_root/bin:"*) ;;
  *)
    echo
    echo "Add $install_root/bin to PATH:"
    echo "  export PATH=\"$install_root/bin:\$PATH\""
    ;;
esac
