#!/bin/sh
set -eu

install_root="${CELLD_INSTALL_ROOT:-${HOME:-}/.local}"

if [ -z "$install_root" ] || [ "$install_root" = "/.local" ] ||
  [ "$install_root" = "/" ] || [ "$install_root" = "." ]; then
  echo "celld: set CELLD_INSTALL_ROOT to the exact Cells installation root" >&2
  exit 1
fi

celld_link="$install_root/bin/celld"
# Releases no longer ship litestream (in-process ltx replaced it); this
# cleans up the link older installs created.
litestream_link="$install_root/bin/litestream"

# Owned entrypoints are symlinks into ../lib/celld/ — the current direct
# release links and the retired launcher indirection both match.
check_entrypoint() {
  path=$1
  if [ ! -e "$path" ] && [ ! -L "$path" ]; then
    return
  fi
  case "$([ -L "$path" ] && readlink "$path")" in
    ../lib/celld/*) ;;
    *)
      echo "celld: refusing to remove entrypoint not owned by this installer: $path" >&2
      exit 1
      ;;
  esac
}

check_entrypoint "$celld_link"
check_entrypoint "$litestream_link"

[ ! -L "$celld_link" ] || rm "$celld_link"
[ ! -L "$litestream_link" ] || rm "$litestream_link"

release_root="$install_root/lib/celld"
if [ -L "$release_root" ]; then
  rm "$release_root"
elif [ -d "$release_root" ]; then
  rm -r "$release_root"
fi

echo "Removed the Cells runtime and retained releases from $install_root"
