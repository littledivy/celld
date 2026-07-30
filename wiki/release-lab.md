# Release lab: the hill-climb loop

The multi-node release lab is the project's empirical hill-climb mechanism,
not a one-time demo. Its job is to make a runtime or operating-policy change
cheap to falsify under realistic load, preserve the evidence, and promote only
surviving candidates into the expensive release gate.

The executable harness lives in `tests/release-lab/`. This page records how to
use and improve the loop; the harness README remains the command reference.

## Two lanes

**Fast candidate lane.** Build an exact committed `celld/` tree locally with
the public Dockerfile, reuse BuildKit caches, and load the ungated
`linux/amd64` image onto the five exe.dev nodes. This lane exists to answer one
focused question quickly. It is never release evidence.

**Release lane.** After the focused candidate is green, run the complete
private gate. A public release tag builds native amd64 and arm64 images and
publishes the multi-architecture result to `ghcr.io/denoland/celld`. Release
fleet nodes pull the immutable public-commit tag or digest; version and
`latest` tags are conveniences.

Do not spend the complete release gate to discover a five-minute lab bug.
Conversely, do not turn a green fast-lane result into a release claim.

## One hill-climb iteration

1. State one falsifiable change and its expected effect. Change one runtime or
   operating-policy variable at a time.
2. Commit the candidate. Every build names an exact Git commit; a dirty
   worktree is never a candidate.
3. Preregister the workload, duration, timeout, error bound, resource bound,
   and expected ownership transition before running it.
4. Build with `tests/release-lab/fast-candidate.sh`. Reuse the exact image and
   archive when they already exist.
5. Preserve rather than delete prior node state. Use a fresh workload
   namespace for an independent repetition.
6. Reproduce the smallest known-red transition first. For the current
   scale-out gate this is four loaded nodes at the measured operating
   watermark, then a fifth empty node, followed by the 400-cell sweep.
7. Capture driver JSONL, fleet diagnostics, service restart counts, journals,
   installed image identity, resource samples, ownership distribution, and
   egress-deny counters. Capture failures before recovery changes the state.
8. If red, write the failure signature and cause here or in `wiki/log.md`,
   make one correction, and repeat the same experiment. Do not loosen a bound
   after seeing the result without recording the falsification.
9. If green, run a fresh independent repetition, then the full private gate,
   then reinstall the exact gated runtime before collecting release evidence.

## Cache and distribution boundaries

The public `celld/Dockerfile` deliberately gives independent cache identities
to:

- Cargo registry and Git downloads;
- the Rust target directory, keyed by target architecture;
- Litestream's pinned Git source;
- Go modules and Go build output; and
- the pinned esbuild stage.

A source edit should rebuild the `celld` crate, not V8, the AWS graph,
Litestream, or esbuild. Local BuildKit owns these caches; do not create another
large host or remote `target/` tree. Exact-commit images and their compressed
archives are also reused. Uploads are parallel and skip nodes that already
hold the matching image revision.

For a gated release, GHCR is the distribution cache. Its architecture images
use stable registry-cache references; nodes pull only missing layers. Before a
release is announced, the version tags may be repointed while v0.0.1 is being
defined. After announcement, treat the Git tag and human-readable container
tags as immutable; digest pins are always immutable.

## Current measured loop

The first local arm64-to-linux/amd64 cold build on 2026-07-30 compiled celld in
4 minutes 7 seconds. The resulting image archive was 256 MiB before and 86 MiB
after zstd compression. It loaded onto all five exe.dev nodes in parallel.
The warm-build time still needs to be measured after the public Dockerfile
lands.

The superseded remote builder had accumulated a 13 GB Cargo target tree:
8.7 GB debug and 3.9 GB release. The rebuildable debug cache was removed.
That incident is why cache ownership and bounded disk use are part of this
playbook rather than an implementation detail.

The 2026-07-30 pressure run also proved why the loop matters. A 400-cell sweep
starved a 10-second node lease because synchronous Litestream restore work
blocked the only Tokio runtime thread. Moving restore work off that thread
stopped the self-fencing/restart collapse. The next focused run exposed a
second, narrower problem: a pressured ingress told the client to retry instead
of forwarding to a healthy spare. The current candidate adds server-side
capacity forwarding and is being tested against the same transition.

## Optimization backlog

- Measure cold and warm build, pack, transfer/pull, configure, readiness, and
  experiment durations separately on every substantial harness change.
- Prefer GHCR pull over archive upload once a candidate has passed the private
  gate.
- Add automatic response-body capture for bounded non-2xx failures.
- Add a verifier that reads every seeded value and confirms fencing epochs
  advance, rather than treating HTTP success alone as correctness.
- Emit one machine-readable run manifest joining Git commit, image digest,
  workload parameters, preregistration, fleet inventory, and evidence paths.
- Add automatic disk accounting and conservative BuildKit cache pruning.
- Keep the focused reproduction below five minutes once caches are warm.
