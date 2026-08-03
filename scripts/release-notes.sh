#!/usr/bin/env bash
# Draft the public release notes for the staged candidate.
#
#   release-notes.sh [work-dir]
#
# Clones the public repository into a scratch directory, fetches the
# candidate ref staged by `release.sh stage`, and asks a fresh agent to
# describe main..candidate. The agent sees the public repository and
# nothing else — no private paths, no prior draft to copy — so the notes
# can only describe what actually shipped.
#
# Prints the body to stdout. Review it, then use it as the body of the
# release commit message when `release.sh stage` opens $EDITOR.
set -euo pipefail

PUBLIC_URL="https://github.com/denoland/celld.git"
WORDS=120

work=${1:-$(mktemp -d)}
rm -rf "$work"
git clone --quiet "$PUBLIC_URL" "$work"
git -C "$work" fetch --quiet origin candidate:candidate ||
  { echo "release-notes: no candidate ref; run release.sh stage first" >&2
    exit 1; }

# Reduce the candidate's message to its subject. Whatever draft it
# carries would otherwise be the first thing the agent reads, and it
# would write a paraphrase of that instead of reading the diff.
git -C "$work" checkout --quiet candidate
git -C "$work" commit --quiet --amend -m "$(git -C "$work" log -1 --format=%s)"

read -r -d '' prompt <<EOF || true
Work only inside this git repository: $work
It is a clone of the open-source project celld. Do not read or search any
path outside that directory.

It has a few commits: main is the previous release and candidate is the next
one. Write the description for the candidate release commit — text users will
read as the published release notes.

Study \`git diff -M main candidate\` to learn what changed. It is a large diff;
navigate it with \`git diff -M --stat\`, per-file diffs, and rg rather than
reading it end to end. Ignore trivial changes like file renames.

Requirements:
- $WORDS words maximum. This is a
  hard limit, so pick the changes that matter most to someone running this
  software and drop the rest.
- Hard-wrap at 80 columns.
- Body only: no subject line, no trailers.
- Describe what the software now does differently: behavior changes, fixes,
  new configuration
- Understated and factual. No marketing language, no superlatives, no emoji.
- Claim nothing you cannot point to in the diff. Omitting a change is fine;
  describing one wrongly is not.
EOF

claude -p "$prompt" \
  --add-dir "$work" \
  --allowedTools Read Grep Glob "Bash(git:*)" "Bash(rg:*)"
