#!/bin/sh
set -eu

environment="${CELLD_ENV:-prod}"
install_root="${CELLD_INSTALL_ROOT:-${HOME:-}/.local}"
release_name="celld-ff294fad6bc98322-linux-x86_64.gz"
release_sha256="f1d26a9c84961f18c56626998679ed9b5d4b8ab9c8746b816bad11674f361135"

if [ -z "$install_root" ] || [ "$install_root" = "/.local" ]; then
  echo "celld: set CELLD_INSTALL_ROOT because no home directory was detected" >&2
  exit 1
fi

mkdir -p "$install_root/bin"
celld_bin="$install_root/bin/celld"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64|Linux-amd64)
    temporary_dir="$(mktemp -d)"
    trap 'rm -rf "$temporary_dir"' EXIT HUP INT TERM
    archive="$temporary_dir/$release_name"
    echo "Downloading celld for Linux x86_64"
    curl --proto '=https' --tlsv1.2 -fsSL \
      "https://celld.dev/releases/$release_name" -o "$archive"
    if command -v sha256sum >/dev/null 2>&1; then
      actual_sha256="$(sha256sum "$archive" | awk '{print $1}')"
    else
      actual_sha256="$(shasum -a 256 "$archive" | awk '{print $1}')"
    fi
    if [ "$actual_sha256" != "$release_sha256" ]; then
      echo "celld: release checksum mismatch" >&2
      exit 1
    fi
    gzip -dc "$archive" > "$temporary_dir/celld"
    chmod 755 "$temporary_dir/celld"
    mv "$temporary_dir/celld" "$celld_bin"
    ;;
  *)
    echo "celld: no prebuilt release exists for $(uname -s) $(uname -m) yet" >&2
    exit 1
    ;;
esac

if [ ! -x "$celld_bin" ]; then
  echo "celld: install completed but $celld_bin was not found" >&2
  exit 1
fi

if [ "${CELLD_NO_CONNECT:-0}" = "1" ]; then
  echo
  echo "Installed. Connect this machine later with:"
  echo "  $celld_bin connect --env $environment"
else
  echo
  echo "Starting Cells Cloud enrollment for environment: $environment"
fi

case ":${PATH:-}:" in
  *":$install_root/bin:"*) ;;
  *)
    echo
    echo "Add $install_root/bin to PATH:"
    echo "  export PATH=\"$install_root/bin:\$PATH\""
    ;;
esac

if [ "${CELLD_NO_CONNECT:-0}" = "1" ]; then
  exit 0
fi

exec "$celld_bin" connect --env "$environment"
