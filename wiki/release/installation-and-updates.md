# Installation and updates

celld ships as attested native binaries and a multi-architecture Linux
container. Native installation is convenient for local CLI use; the container
is the normal server and release-lab distribution because it includes the
pinned Litestream binary and esbuild.

The standalone v0.0.1 update model is explicit and reversible. Automatic
fleet updates belong to CMCP after its rollout, health, roles, and support
systems exist.

## Native installation

```sh
curl -fsSL https://celld.dev/install.sh | sh
```

The installer downloads the release asset, verifies release metadata, writes
it under `~/.local/lib/celld/releases/`, and atomically switches a `current`
pointer. It installs but does not execute the daemon, enroll with CMCP, create
a bucket, or make an unsolicited serving connection.

Install an exact version with `CELLD_VERSION`, then verify provenance with
GitHub's attestation tooling. Rerunning the installer with an older exact tag
restores that executable. Restore its matching service configuration before
the daemon restarts. Uninstallation uses the guarded public script and does not
delete an operator's bucket or application state.

Native celld expects Litestream on `PATH` or at `LITESTREAM_BIN`. `celld deploy`
also needs esbuild (`CELLD_ESBUILD`) for Worker code; asset-only deployments do
not.

## Container

```sh
docker pull ghcr.io/denoland/celld:0.0.1
docker run --rm ghcr.io/denoland/celld:0.0.1 --version
```

The release publishes x86-64 and ARM64 Linux images. Tag roles:

| selector | use |
| --- | --- |
| `sha-<public-commit>` | exact public source snapshot |
| manifest digest | immutable deployment/evidence identity |
| `0.0.1` | human release tag; immutable after announcement |
| `latest` | convenience only; never release evidence |

Persist `/var/lib/celld`, use host/private-network reachability appropriate to
the platform, and pass the standard AWS credential environment. Every process
start should use its own session watch directory so Litestream observes the
databases activated by that process rather than every database left by prior
experiments.

```sh
docker run --rm --network host \
  -e AWS_ACCESS_KEY_ID \
  -e AWS_SECRET_ACCESS_KEY \
  -e AWS_SESSION_TOKEN \
  -e CELLD_WATCH=/var/lib/celld/state \
  -v celld-state:/var/lib/celld \
  ghcr.io/denoland/celld@sha256:... \
  --bucket s3://my-fleet \
  --endpoint https://ACCOUNT.r2.cloudflarestorage.com \
  --region auto \
  --listen 0.0.0.0:8080 \
  --internal-listen 10.0.0.12:8081 \
  --advertise node-a.internal:8081
```

The public Dockerfile is cache-structured so a celld source edit does not
rebuild V8, the AWS graph, Litestream, or esbuild. Build/cache details belong in
[`release-lab.md`](release-lab.md), not in another release metadata file at the
public repository root.

## Standalone update procedure

For a multi-node fleet:

1. Select one exact attested release or image digest.
2. Stage it on every node without restarting the current process.
3. Confirm backup/replica health and current fleet diagnostics.
4. Restart one node and wait for its peer reachability, deployment version,
   workload smoke, and resource state to become healthy.
5. Continue one node at a time, stopping on a failed health gate.
6. Keep the prior exact binary/image until the soak completes.

Compatible rolling updates preserve the bucket protocol, peer-version
interoperability, and the listener configuration contract. Treat the binary or
image selector and its service configuration as one release unit. Stage and
activate both parts together on each node.

A failed node update is rolled back by restoring the previous exact selector
and its previous service configuration, then restarting only that node. A
predecessor can reject a new flag, but it silently ignores an unknown
environment variable. Therefore, selector-only rollback can fail or start with
the wrong listener configuration, so it is not a supported transition.
Alpha releases also do not guarantee cross-version operator API compatibility.
A listener-boundary change uses a normal rolling stop/start with the matching
service configuration, not a preserve reload across versions.

Do not use a mutable tag as rollout state. Do not restart the whole fleet at
once merely because every image is staged. A rolling process restart also
creates expired process generations and maintenance work; preserving fault
reserve keeps that work from competing with a full-capacity fleet.

## Deployment versus daemon update

[[zero-downtime-upgrades]] defines the target availability contract for both
operations. The current implementation still loads standalone application
deployments at process startup, so the separation below describes authority and
rollback before it describes a completed hot-application path.

Application deployment changes `deploy/current.json` after immutable content
is uploaded. A daemon update replaces the celld/Litestream/esbuild runtime
pair. They are separate operations and need separate rollback:

- application rollback repoints the deployment to an earlier compatible
  bundle; and
- runtime rollback restores the previous exact binary/image and its matching
  service configuration, then restarts the process.

Neither operation may silently interpret removal/rename of a historical
Durable Object class as data deletion. Class migration and quarantine remain an
explicit product gap.

## Automatic updates through CMCP

CMCP is the right place to automate the manual rolling procedure because it can
show exact fleet skew, enforce roles/windows, stage artifacts, canary, stop,
resume, and roll back. It must still use public attested artifacts and bucket/
direct-peer health rather than treating presence as authority.

Before opt-in automatic updates ship, CMCP needs:

- account/fleet authorization and audit events;
- exact pins, maintenance windows, and an off switch;
- compatibility metadata for peer protocol and storage/deployment schema;
- one-node canary and bounded unavailable count;
- health timeout and rollback on workload, peer, or bucket failure;
- safe behavior when CMCP disconnects in the middle; and
- a supported-version/security-upgrade policy.

An unannounced v0.0.1 tag may be revised while the release is still being
defined. After announcement, version tags and release assets are immutable; a
new fix gets a new version.

## Configuration and state ownership

`celld --help` and the public docs are the authoritative environment/flag
lists. Current standalone names use `CELLD_*` plus the standard AWS credential
chain and `S3_ENDPOINT`.

The fleet bucket is durable application state and administrator authority. An
installer, updater, disconnect, or uninstaller never deletes it. Local watch
directories are caches plus same-host restart material; do not treat copying
one active directory as a consistent fleet export. Managed R2 export and BYO
migration have their own explicit storage workflows.

## Release gate

For every published version:

- public snapshot/version/tag invariants pass;
- native assets and container map to the same public commit and Cargo version;
- GitHub attestations and anonymous downloads/pulls work;
- installer installs and rolls back without executing celld;
- the complete private tier passes against the exact artifacts;
- a fresh standalone `celld deploy` and multi-node smoke work with celld.dev
  blocked; and
- public docs and limitations match the measured release report.

See [`releases.md`](releases.md) for the publication workflow.
