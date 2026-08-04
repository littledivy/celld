#!/usr/bin/env bash
# Shared definitions for the release scripts. Source, do not execute.

PUBLIC_REPO="denoland/celld"
PUBLIC_URL="https://github.com/denoland/celld.git"
CANDIDATE_REF="refs/heads/candidate"

# Words the public tree must never contain. Names of private paths, the
# managed control plane, the lab fleet, and this repository's own working
# copies -- anything that only makes sense from inside the private repo.
LEAK_PATTERN='private corpus|conformance corpus|release-lab|cmcp|vultr|reaper|wiki/log|celld\.dev-[a-z]'

# A candidate must already be publication-clean, so these run before any
# public ref exists; rejecting here can only ever reject bytes that do
# not ship.
leak_gate_dir() {
  if grep -rniE "$LEAK_PATTERN" "$1" \
    --exclude=Cargo.lock --exclude-dir=.git 2>/dev/null |
    grep -viE 'wikipedia'; then
    echo "release: leak gate matched in the tree" >&2
    return 1
  fi
}

# The notes are written by an agent that sees only the public clone, so
# it has nothing private to leak. This gate is for the case where that
# stops being true.
leak_gate_text() {
  if printf '%s' "$1" | grep -niE "$LEAK_PATTERN" | grep -viE 'wikipedia'; then
    echo "release: leak gate matched in the release notes" >&2
    return 1
  fi
}

# The private commit the last release was cut from, found by matching
# public main's tree against the `celld` subtree of private history.
# Recording the mapping by hand and reading it back is the same answer
# one transcription error away; this cannot drift, because the tree it
# matches is the release itself.
previous_release() {
  local pub_tree sha
  git fetch -q "$PUBLIC_URL" main || return 1
  pub_tree=$(git rev-parse "FETCH_HEAD^{tree}") || return 1
  for sha in $(git rev-list HEAD -- celld); do
    if [ "$(git rev-parse -q --verify "$sha:celld" 2>/dev/null)" = "$pub_tree" ]; then
      printf '%s\n' "$sha"
      return 0
    fi
  done
  return 1
}

# Every stage the shipped workflow builds must exist in the shipped
# Dockerfile. A refactor that drops one is invisible until a candidate is
# already pushed and the release build goes red, which is late and public.
stage_gate() {
  local tree_dir=$1 target missing=0
  for target in $(grep -hoE -- '--target [a-z-]+' \
    "$tree_dir"/.github/workflows/*.yml 2>/dev/null | awk '{print $2}' | sort -u); do
    if ! grep -qE "^FROM .* AS $target\$" "$tree_dir/Dockerfile" 2>/dev/null; then
      echo "release: workflow builds --target $target, absent from Dockerfile" >&2
      missing=1
    fi
  done
  return $missing
}
