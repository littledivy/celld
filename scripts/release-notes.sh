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

# shellcheck source=release-common.sh
. "$(dirname "$0")/release-common.sh"

# The notes are a summary, not an audit. Bound the agent so a release
# cannot stall on one: it has the change list and the stat, which is
# enough, and an over-long read produces a worse summary, not a better one.
BUDGET_USD=${CELLD_NOTES_BUDGET_USD:-3}
DEADLINE_S=${CELLD_NOTES_DEADLINE_S:-420}

# Run from this repository. The public clone holds only release commits,
# all authored by the releaser, so both the change list and the co-authors
# can only be read here; the agent never sees it.
repo_root=$(git rev-parse --show-toplevel)
cd "$repo_root"
release_author="ry@tinyclouds.org"
excluded_coauthors=(
  "Claude Fable 5 <noreply@anthropic.com>"
  "Claude Opus 5 (1M context) <noreply@anthropic.com>"
)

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

# Seed the agent with the subjects of the changes that make up this
# release. Deriving them from the diff alone is slow and it misses
# things; a subject says where to look. They are claims to check, not
# text to copy — the diff still decides what the notes say.
previous=${CELLD_PREVIOUS_RELEASE:-$(previous_release || true)}
changes="$work/CHANGES.txt"
: > "$changes"
if [ -n "$previous" ]; then
  git log --format='%s' "$previous"..HEAD -- celld/ |
    grep -vE '^(test|docs|chore|ci)' > "$changes" || true
  echo "release-notes: $previous..HEAD, $(wc -l < "$changes" | tr -d ' ') subjects" >&2
else
  echo "release-notes: no previous release found; reading the diff cold" >&2
fi

read -r -d '' prompt <<EOF || true
Work only inside this git repository: $work
It is a clone of the open-source project celld. Do not read or search any
path outside that directory.

It has a few commits: main is the previous release and candidate is the next
one. Write the description for the candidate release commit — text users will
read as the published release notes.

CHANGES.txt in that directory lists the subjects of the changes that make up
this release. Start there: it tells you where to look. Treat each line as a
claim to confirm in the code, not as text to copy — several will turn out to
be too small to mention, and the diff, not the list, decides what you write.

Confirm what you write against \`git diff -M main candidate\`. It is a large
diff; navigate it with \`git diff -M --stat\`, per-file diffs, and rg rather
than reading it end to end. Ignore trivial changes like file renames.

Work quickly. This is a summary, not an audit: the change list plus the
stat plus a look at the few files that matter most is enough. Do not try
to account for every file.

Requirements:
- A bulleted list: every line of the body belongs to a "- " bullet, one
  user-visible change per bullet, the most important first.
- At most 12 bullets, at most 40 words in a bullet. These are hard limits,
  so pick the changes that matter most to someone running this software
  and drop the rest.
- Hard-wrap at 80 columns; a bullet's continuation lines are indented two
  spaces.
- Body only: no subject line, no trailers.
- Describe what the software now does differently: behavior changes, fixes,
  new configuration
- Understated and factual. No marketing language, no superlatives, no emoji.
- Claim nothing you cannot point to in the diff. Omitting a change is fine;
  describing one wrongly is not.

Print the notes and nothing else. No preamble, no code fences, no closing
note about what you checked or left out, no file:line references. What you
print is committed verbatim as the release commit message.
EOF

# `timeout` is GNU coreutils and is absent from a stock macOS, which is
# where releases are cut. Prefer it, take Homebrew's `gtimeout` next, and
# fall back to running unbounded rather than failing the release: the
# budget flag below still bounds the agent, and a missing deadline is a
# slower release, not a wrong one.
deadline=()
if command -v timeout > /dev/null 2>&1; then
  deadline=(timeout "$DEADLINE_S")
elif command -v gtimeout > /dev/null 2>&1; then
  deadline=(gtimeout "$DEADLINE_S")
else
  echo "release-notes: no timeout(1); running the agent unbounded" >&2
fi

# The `+` form is required: macOS ships bash 3.2, where expanding an empty
# array under `set -u` is itself an error.
raw=$(${deadline[@]+"${deadline[@]}"} claude -p "$prompt" \
  --add-dir "$work" \
  --max-budget-usd "$BUDGET_USD" \
  --allowedTools Read Grep Glob "Bash(git:*)" "Bash(rg:*)")

# The agent is told to print the notes alone, but wrapping them in a
# preamble and a code fence is the common failure, and this text is
# committed verbatim. Prefer the fenced block when there is one.
if printf '%s\n' "$raw" | grep -q '^```'; then
  notes=$(printf '%s\n' "$raw" | awk '/^```/ { fence++; next } fence == 1')
else
  notes=$raw
fi

# Commentary arrives as prose, so the shape is the check that only the
# notes survived: every line must belong to a bullet, and a per-bullet
# word bound replaces a global count — a large release gets more bullets,
# never longer ones.
printf '%s\n' "$notes" | awk '
  length($0) > 80         { print "release-notes: line over 80 columns: " $0 > "/dev/stderr"; bad = 1 }
  /^$/                    { next }
  /^- /                   { bullets++; words = NF - 1 }
  /^  [^ ]/ && bullets    { words += NF }
  !/^- / && !(/^  [^ ]/ && bullets) { print "release-notes: not a bullet line: " $0 > "/dev/stderr"; bad = 1 }
  words > 40              { print "release-notes: bullet over 40 words" > "/dev/stderr"; bad = 1 }
  END                     { if (bullets == 0 || bullets > 12) bad = 1
                            exit bad }' ||
  { echo "release-notes: body must be 1-12 bullets, 40 words each, 80 columns" >&2
    exit 1; }
printf '%s\n' "$notes"

# Co-authors are whoever contributed since the last release, minus the
# release author. Carrying a fixed list forward credits people for work
# they had no part in.
#
# Every path counts, not just celld/. A release carries the tests that
# qualified it, the docs that describe it, and the landing page that
# announces it; crediting the engine paths alone drops people whose work
# ships in it all the same. Existing Co-authored-by trailers are
# harvested for the same reason — a squashed PR would otherwise bury
# whoever was credited inside it.
if [ -n "$previous" ]; then
  # grep exits 1 when it filters everything out, which is the ordinary
  # case for a release the author wrote alone; pipefail would make that
  # an error.
  authors=$({ git log --format='%an <%ae>' "$previous"..HEAD
              git log --format='%b' "$previous"..HEAD |
                sed -n 's/^[Cc]o-[Aa]uthored-[Bb]y: *//p'; } |
    sed 's/[[:space:]]*$//' | sort -u |
    { grep -vF -e "$release_author" \
        -e "${excluded_coauthors[0]}" \
        -e "${excluded_coauthors[1]}" || true; })
  if [ -n "$authors" ]; then
    printf '\n'
    printf '%s\n' "$authors" | sed 's/^/Co-authored-by: /'
  fi
fi
