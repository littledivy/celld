#!/bin/sh
set -eu

install_root="${CELLD_INSTALL_ROOT:-${HOME:-}/.local}"

if [ -z "$install_root" ] || [ "$install_root" = "/.local" ] ||
  [ "$install_root" = "/" ] || [ "$install_root" = "." ]; then
  echo "celld: set CELLD_INSTALL_ROOT to the exact Cells installation root" >&2
  exit 1
fi

celld_link="$install_root/bin/celld"
litestream_link="$install_root/bin/litestream"
expected_celld="../lib/celld/launch-celld"
expected_litestream="../lib/celld/launch-litestream"

check_entrypoint() {
  path=$1
  expected=$2
  if [ ! -e "$path" ] && [ ! -L "$path" ]; then
    return
  fi
  if [ ! -L "$path" ] || [ "$(readlink "$path")" != "$expected" ]; then
    echo "celld: refusing to remove entrypoint not owned by this installer: $path" >&2
    exit 1
  fi
}

check_entrypoint "$celld_link" "$expected_celld"
check_entrypoint "$litestream_link" "$expected_litestream"

[ ! -L "$celld_link" ] || rm "$celld_link"
[ ! -L "$litestream_link" ] || rm "$litestream_link"

release_root="$install_root/lib/celld"
if [ -L "$release_root" ]; then
  rm "$release_root"
elif [ -d "$release_root" ]; then
  rm -r "$release_root"
fi

echo "Removed the Cells runtime and retained releases from $install_root"
