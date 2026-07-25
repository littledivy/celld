# Installing, starting, and updating celld

**Summary.** Installation, control-plane authentication, and runtime startup
are three separate operations. The installer verifies and atomically replaces
the `celld` executable and its pinned Litestream sidecar. Running `celld` with
no arguments naturally offers the hosted **Managed Control Plane**, called
Cells Managed Control Plane (CMCP) in internal design documents, which can
provision managed storage after browser approval for allowlisted alpha users.
`celld --no-control-plane --bucket ...` is the explicit standalone path. The
full target contract and current gaps are in [[cmcp]].

## Target user flow

Install or update the current stable binary:

```sh
curl -fsSL https://celld.dev/install.sh | sh
```

For the managed two-node local demo, start the installed binary in two
terminals:

```sh
# terminal 1
celld

# terminal 2
celld
```

The first process prints the browser approval URL. After that one approval,
both processes use the saved managed enrollment, bind distinct loopback ports,
and join the same bucket-backed fleet. No bucket or peer flags are needed.

The installer:

1. detects macOS/Linux and x86-64/ARM64;
2. resolves the `stable` release pointer;
3. downloads the matching `celld` and Litestream gzips plus `SHA256SUMS`;
4. verifies both archives before replacing either executable;
5. atomically replaces `~/.local/bin/litestream` first and
   `~/.local/bin/celld` last; and
6. prints the command to start it.

It does **not** execute either downloaded binary. `celld` prefers its sibling
Litestream over an unrelated binary elsewhere in `PATH`, while
`LITESTREAM_BIN` remains an explicit developer/operator override. Installation
must not accidentally start a partially configured service, turn a package
update into an enrollment attempt, or leave a daemon attached to the
installer's terminal.

Start normally:

```sh
celld
```

If this machine is not connected, `celld` creates a short-lived device claim
and prints both paths:

```text
To connect this celld instance to a managed fleet, open:

  https://celld.dev/control/auth/<one-time-code>

Or run without the Managed Control Plane:

  celld --no-control-plane --bucket s3://your-bucket --script your-worker
```

The process waits for approval. The browser authenticates the operator, selects
or creates a fleet and environment (`prod` by default), provisions one R2
bucket for a new managed fleet, and returns bucket configuration plus an
installation credential. An already-enrolled machine starts from its cached
managed installation record without waiting for CMCP.

Enrollment is a client/server compatibility boundary. CMCP must only display
**connected** after the client has acknowledged that it consumed and persisted
every required handoff. New required handoff formats need an explicit client
capability and the compatible stable binary must be published before the
server enables them. Authentication success alone does not prove that the
runtime has usable storage.

Running `celld` again in another terminal starts another node in the same fleet
without another browser approval. Zero-argument local mode binds the first free
loopback port beginning at 8080, creates a fresh node-session identity and
local runtime directory, and prints the selected address.

CMCP remains optional and off the serving/data path. Run standalone with:

```sh
celld --no-control-plane --bucket s3://your-bucket --script your-worker
```

An alternate S3-compatible service also needs its endpoint:

```sh
celld --no-control-plane \
  --bucket s3://your-bucket \
  --endpoint https://objects.example.com \
  --script your-worker
```

`CELLD_CLOUD=off` is the current legacy environment equivalent for service
managers. New user-facing material should use the product-neutral
`--no-control-plane` flag.

Standalone flags are not automatically written to a general celld
configuration file. A service manager should keep the invocation and
credentials in its ordinary service definition/credential mechanism.

## Runtime configuration

In CMCP mode, browser approval supplies a managed bucket, endpoint, CMCP
installation credential, and long-lived bucket-scoped credential for this
local machine/user installation. `celld` stores them in an opaque managed
installation record with owner-only permissions and subsequently starts
directly from R2. CMCP availability is not required to refresh them.

Processes owned by that local user share the installation credentials but each
creates a random node-session identity, lease, presence session, loopback port,
and local runtime directory. A lock serializes enrollment and credential
rotation only; it does not prevent a second runtime node.

Each runtime directory has a separate exclusive process lock. Crash leftovers
are intentional: after the dead node's bucket lease expires and ownership
advances, another local node can recover the newest prior SQLite epoch from an
unlocked sibling directory, including committed WAL state. It never reads a
directory still locked by a running process. This protects acknowledged writes
from same-host process death; losing the machine still has the RPO of the
latest completed Litestream replication.

### Managed installation record

The managed record is an opaque secret-bearing file, not a general
configuration language. Its location is:

1. `$CELLD_CONFIG_DIR/cloud.json` when `CELLD_CONFIG_DIR` is set;
2. `$XDG_CONFIG_HOME/celld/cloud.json` when `XDG_CONFIG_HOME` is set;
3. otherwise `~/.config/celld/cloud.json`.

`celld` writes it atomically with owner-only permissions. It contains the
long-lived installation token and bucket credential, so backups need the same
protection as a password. Stop every local `celld` process sharing the
installation before copying or restoring it. Do not clone the record to
another machine; enroll that machine as a separate installation with its own
revocation boundary. Restoring a backup does not restore cell data—the fleet
bucket is the durable data source—and an archived or remotely revoked record
cannot make its credentials valid again.

Rotation is explicit:

1. choose **Rotate credential** for the installation in the control panel;
2. stop every `celld` process sharing that installation;
3. run `celld credentials refresh`;
4. restart the local processes.

The refresh saves the replacement and a rollback copy before acknowledging
delivery. The old CMCP and bucket credentials remain valid until that
acknowledgement succeeds. If the command reports a pending acknowledgement,
rerun it; the same saved handoff is finalized rather than creating another
credential.

To retire the installation, stop its processes and run:

```sh
celld disconnect --yes
```

The command revokes the current and any staged credential before renaming the
local record to a timestamped `cloud.json.disconnected-*` archive. Other
installations in the fleet are unaffected. If the active record is lost or
corrupt, revoke the old installation from the control panel and run bare
`celld` to enroll a new one; CMCP cannot redisclose the old R2 secret.

Configuration backup is not a data export. For a managed bucket, the Storage
screen can mint a seven-day, bucket-scoped read-only session and show an
`aws s3 sync` command. Save the session before acknowledging it; CMCP then
erases its staged copy. Stop writers or use a confirmed snapshot boundary
before treating the copied object namespace as consistent. This is a recovery
export, not yet an in-place migration to a BYO bucket. See
[[managed-storage-export]]. Copying `cloud.json` is never a data exit path.

In standalone mode, the operator supplies the bucket, deployment selector, and
applicable standard AWS/S3 credential chain:

```sh
celld --no-control-plane \
  --bucket s3://your-bucket \
  --endpoint https://objects.example.com \
  --script your-worker
```

The older `S3_ENDPOINT`, `CELLS_BUCKET`, `CELLS_SCRIPT`, `CELLD_ADDR`, and
`CELLS_ADVERTISE` environment variables remain compatibility inputs. CLI flags
win over environment values. Missing configuration is a single startup error;
there is no implicit MinIO credential or node-lease retry loop.

The target ordering is deliberate:

1. parse flags and compatibility environment variables into runtime settings;
2. bind and retain the requested listener (or the first free managed loopback
   port) before any remote or bucket side effect;
3. load an existing managed installation record, or offer browser enrollment;
4. merge managed storage into the same normalized runtime settings;
5. create a unique node-session identity and local runtime directory;
6. validate bucket settings and credentials;
7. only then start replication, the authoritative lease lifecycle, advisory
   CMCP agents, and the serving loop.

The `--no-control-plane` flag skips enrollment and presence, never bucket
validation.

## Current implementation state

As of 2026-07-25:

- browser enrollment provisions a deterministic per-fleet R2 bucket through a
  separate non-public Worker and returns one installation-scoped credential.
  Provisioning is operator-allowlisted and same-operation calls are serialized
  to prevent concurrent credential creation. Ambiguous responses return the
  same staged credential until `celld` atomically saves and acknowledges it;
  acknowledgement removes the staged secret. Browser approval starts
  provisioning, and a scheduled cleanup revokes only staged handoffs for which
  D1 proves agent delivery never began. Once delivery starts, no timeout may
  revoke a credential that might already be saved locally;
- the owner-only, versioned installation record contains fleet, environment,
  bucket, endpoint, deployment selector, installation token, and storage
  credential;
- dashboard controls and `celld credentials refresh` implement two-phase,
  retry-safe credential rotation. `celld disconnect --yes` revokes the
  installation and archives its local record;
- simultaneous first starts share the browser URL and enrollment lock, then
  continue with distinct ports, random node-session IDs, presence sockets, and
  local runtime directories;
- `--bucket`, `--endpoint`, `--region`, `--script`, `--listen`, and
  `--advertise` feed the standalone path, using the standard AWS credential
  chain;
- `celld diagnose [--peer NODE_ID]` reuses the same managed or standalone
  storage settings to validate the listener, advertise scope, bucket, and
  direct signed peer identity without starting replication, acquiring a node
  lease, or changing cell ownership;
- one hibernating presence DO exists per fleet. Deployment notifications use
  that socket, with a durable low-frequency D1 poll as fallback;
- optional `CELLS_PRESENCE_SHADOW=on` canaries compare each node's advisory
  lease hint with an independent read of its authoritative bucket lease. The
  Nodes screen reports agreement, disagreement, or an unavailable comparison,
  but the result never changes routing, ownership, renewal, or fencing. The
  switch is off by default and costs one Class B read per connected presence
  heartbeat while enabled;
- cached managed starts read the deployment and storage directly from the
  bucket before the advisory CMCP tasks start;
- the explicit lease lifecycle manager is always used. Continuous leases remain
  the default; `CELLS_LAZY_NODE_LEASE=shadow` records proposed idle releases,
  and `CELLS_LAZY_NODE_LEASE=on` enables the experimental acquire-before-first-
  ownership/release-after-last-hibernation path. Cell eviction atomically
  excludes queued, running, and post-response work. Alarm-bearing cells
  hibernate behind durable wake entries and are woken by the owner's timer
  heap, the boot scan, or the per-fleet advisory waker ([[alarms]], on by
  default); only an alarm due within `CELLS_ALARM_RESIDENT_MS` keeps its
  cell resident. Lazy mode still pins host-held WebSockets, preferring
  correctness over idle savings until cross-owner socket forwarding
  exists.

Real-R2 provisioning and credential lifecycle still need their provider
failure matrix. Outage parity and the two-process failover scenario also remain
release gates before the private-beta path is promoted as stable.

## Selecting a release

Stable is the default. Operators can install the tested tip or an exact
immutable release:

```sh
curl -fsSL https://celld.dev/install.sh | CELLD_CHANNEL=edge sh
curl -fsSL https://celld.dev/install.sh | CELLD_VERSION=<full-commit-sha> sh
```

Rerunning the installer is the update operation. There is no separate
self-update path in the binary yet.

## Publishing a new version

Pushing a runtime change to this repository's `main` — the runtime lives
in the `cells/` subdirectory — is the source event. The private release
gate polls every fifteen minutes, or it can be started immediately:

```sh
gh workflow run release-edge.yml -R denoland/celld.dev
```

The gate checks out the exact current `main` SHA in a single checkout,
runs the workspace tests plus the hidden Workerd-derived corpus and
deterministic simulator, builds and validates four native
`celld`/Litestream pairs, uploads the eight immutable artifacts to R2, and
advances `edge`. Release SHAs are celld.dev commits.

To re-run the hidden gate for a SHA that is already on `edge`, without
rebuilding or republishing the unchanged binaries:

```sh
sha=$(git rev-parse origin/main)
gh workflow run release-edge.yml -R denoland/celld.dev \
  -f sha="$sha" -f force_gate=true
```

The workflow runs hidden conformance and simulation from the exact commit
that received the dispatch. Platform builds remain conditional on that SHA
not already being on `edge`.

After inspecting the green run, promote those already-tested bytes:

```sh
sha=$(curl -fsSL https://celld.dev/releases/channels/edge)
gh workflow run promote-release.yml -R denoland/celld.dev -f sha="$sha"
```

Promotion changes only the `stable` pointer; it does not rebuild. Users receive
that version the next time they run the normal install command.

## 2026-07-24 bootstrap failure

The first R2 release contained the public `cells` `main` from before the new
`connect` subcommand. The installer executed:

```sh
celld connect --env prod
```

but that older binary ignored the unknown arguments and entered normal daemon
startup with implicit local test defaults. With no real bucket configured, it
printed repeated:

```text
node-lease acquire failed; retrying (bucket not ready?)
```

This exposed three required invariants:

- unknown CLI arguments must fail instead of falling through to daemon startup;
- the installer must not execute the installed binary; and
- daemon startup must validate required bucket configuration before attempting
  a lease.

The warnings were a symptom of the wrong startup path, not a condition to hide
with quieter logging.
