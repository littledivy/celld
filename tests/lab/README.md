# Standalone celld lab

This directory operates the ongoing standalone lab: a configurable `celld` fleet, Tailscale peer
networking, workloads, fault injection, and one dedicated R2 bucket. Release qualification is one
use of the lab; capacity and robustness hill climbs continue between releases. The default is four
loaded exe.dev nodes plus a spare; the website cost-model run is ten loaded provider nodes plus an
eleventh failure-test spare. There is no CMCP enrollment, installation record, presence socket, or
managed storage provisioning anywhere in the path.

The lab deliberately reuses the small density fixture in `tests/p0/perf`. It retains a controlled
amount of heap per cell, rotates requests across all ingress nodes, and performs an idempotent
SQLite write on a fixed cadence. The chatroom and its WebSocket swarm come after this test has
exposed the substrate boundary.

## Fixed resources

- R2 bucket: one fresh bucket per paid proof (current run: `celld-v0-0-1-release-proof-20260730`)
- default loaded VMs: `<prefix>-n1` through `<prefix>-n4`
- default spare VM: `<prefix>-n5`
- VM tag: `cells-release-lab`
- candidate: exact successful `release-edge.yml` artifact for the checked-out commit
- Litestream: version and commit from `celld/Cargo.toml` package metadata

The default exe.dev Individual Small plan has 2 vCPU and 8 GB RAM shared across all VMs, and exe.dev
enforces a 2 GB minimum allocation per VM. This harness therefore allocates five 2 GB guests, keeps
the spare stopped during the boundary run, and treats the first limit as an account-wide aggregate
boundary. It establishes real multi-process correctness and density, but it cannot validate an
independent per-node denominator or the website's 8 GB fixed-price compute claim. Those need a later
run on dedicated Vultr, DigitalOcean, or equivalent instances.

## Security boundary

Peer HTTP has a fleet HMAC but no built-in TLS. Each node advertises its Tailscale MagicDNS name, so
application data travels over the encrypted overlay. The public exe.dev hostname is never
advertised.

The operator machine holds parent R2 S3 credentials restricted to object read/write on the lab
bucket in an ignored, mode-600 file. `mint-r2-credentials.sh` derives seven-day temporary S3
credentials restricted to the same bucket. It tries Cloudflare's Temporary Credentials API when a
raw API token is available and otherwise uses Cloudflare's documented local JWT-signing flow. The
parent credential never leaves the operator machine; only the temporary credentials are copied to
loaded runtime VMs. The spare driver receives no storage credential and its celld unit remains
disabled. See Cloudflare's
[temporary credential documentation](https://developers.cloudflare.com/r2/api/s3/temporary-credentials/).

Every `celld` service runs as an unprivileged `celld` user. On each VM, `celld.dev` resolves to a
dedicated loopback address and an owner-scoped iptables rule rejects and counts any connection
attempt from that user. The result collector preserves those counters.

## Prepare

Requirements on the operator machine:

- authenticated `ssh exe.dev` for the small boundary fleet, or a scoped DigitalOcean token and
  existing account SSH key for the cost-model fleet;
- authenticated `gh`;
- authenticated Tailscale client with access to the intended tailnet;
- Deno, the AWS CLI, `jq`, `curl`, `gzip`, and `shasum`;
- a clean checkout on the exact candidate commit.

Lab state — credentials, config, the fleet manifest and run output — lives in `~/.celld-lab`, not
under the checkout. It is shared by every worktree on the machine, because none of it is
worktree-specific and a per-checkout copy meant a second worktree could not see credentials the
first had minted. `LAB_STATE_DIR` overrides the location.

Initialize state and inspect the defaults:

```sh
cd tests/lab
./fleet.sh init
$EDITOR ~/.celld-lab/config.env
$EDITOR ~/.celld-lab/preregister.json
```

Create a Cloudflare R2 token named for the run with:

- Object Read & Write;
- the configured fresh release-lab bucket only; and
- a bounded parent TTL.

Store the parent S3 credentials needed to derive temporary credentials:

```sh
install -m 600 /dev/null ~/.celld-lab/r2-parent.env
$EDITOR ~/.celld-lab/r2-parent.env
```

The file format is:

```sh
R2_PARENT_ACCESS_KEY_ID='the access key ID'
R2_PARENT_SECRET_ACCESS_KEY='the secret access key'
```

The ignored, mode-600 parent file stays on the operator machine and is never copied to a VM. If the
dashboard gives you the raw API-token value instead of the S3 secret, use
`R2_PARENT_API_TOKEN='the token value'`; the lab derives the corresponding secret in memory. Then
mint the VM credential:

```sh
./mint-r2-credentials.sh
```

`fleet.sh`, credential minting, and the workload wrappers default to `~/.celld-lab/config.env`;
select an isolated experiment configuration with `LAB_CONFIG=/absolute/path/to/config.env`. The
fleet configuration command and remote workload wrappers similarly default to
`~/.celld-lab/r2-credentials.env`. When switching `LAB_BUCKET`, mint that selected file again before
configuring the fleet. Alternate files are not discovered by filename: select the config with
`LAB_CONFIG` and the credentials with `LAB_R2_CREDENTIAL_ENV` for every configure and driver
command, or keep the canonical defaults. Always run `./fleet.sh storage-check` after the switch and
before restarting celld.

## Ten-node cost-model fleet

The final 10,000-cell experiment uses ten loaded Vultr `vc2-4c-8gb` instances in one region, not the
pooled exe.dev account, plus an eleventh instance only for the takeover and shedding phase. At the
current API price this is $40/month or $0.055/hour per instance: $400/month for the ten-node website
denominator and $440/month while the spare exists. `provider-check` reads those numbers from Vultr
again before any instance is created; the remembered numbers in this paragraph are not experiment
evidence.

Set these fields in the ignored `~/.celld-lab/config.env`:

```sh
LAB_PROVIDER=vultr
LAB_NODE_COUNT=11
LAB_LOADED_NODE_COUNT=10
LAB_VULTR_REGION=ewr
LAB_VULTR_PLAN=vc2-4c-8gb
LAB_VULTR_OS_ID=2284
LAB_VULTR_SSH_KEY='an existing account SSH-key ID'
LAB_VULTR_LEASE_HOURS=6
LAB_VULTR_REAPER_LEASE_HOURS=7
LAB_VULTR_REAPER_PLAN=vc2-1c-1gb
LAB_VULTR_REAPER_PREFIX=yourname-celld-reaper-YYYYMMDD
LAB_VULTR_REAPER_ARMED=0
```

Store the provider token separately:

```sh
install -m 600 /dev/null ~/.celld-lab/vultr.env
$EDITOR ~/.celld-lab/vultr.env
```

The file contains only:

```sh
VULTR_API_KEY='a token able to read account metadata and manage instances'
```

Vultr bills stopped instances until they are destroyed. Explicitly ending a lab still uses
`./fleet.sh destroy --confirm "$LAB_PREFIX"`, not a power-off. Do not manually destroy a useful
fleet merely because an operator stepped away or an authorization is briefly pending: six
`vc2-4c-8gb` nodes cost about $0.33/hour, while recreating and preparing them costs substantial
iteration time. The crash/disconnect fallback is a dedicated 1-vCPU/1-GB Vultr reaper outside the
workload and website-cost denominator. It creates a separate seven-day Vultr token, stores it
root-only, and checks every five minutes; the operator token is never copied to a VM. Vultr applies
API source-IP restrictions per user rather than per token, so provisioning discovers the dedicated
token's exact owner, adopts or creates only the reaper VM's `/32`, and waits for that authorization
to become effective before arming the fleet. It deletes only expired instances with an exact
four-tag lease: the release-lab owner, run prefix, auto-reaper marker, and Unix expiry. Its own
lease is one hour longer than the fleet lease.

On a dead-man expiry the reaper deletes itself last and removes its exact source `/32`; its token is
then unusable from the former VM address and expires after seven days. One credential cannot both
revoke itself and then remove a user-wide source rule. Normal operator teardown has a separate
credential, so it revokes the token and removes the `/32`. This makes stale shared-user allowlist
entries a tested cleanup failure, not an accepted leak.

```sh
./fleet.sh provision-reaper
./fleet.sh reaper-status
```

Inspect the successful remote dry run, then arm the local provisioner:

```sh
# In ~/.celld-lab/config.env:
LAB_VULTR_REAPER_ARMED=1
```

Paid provisioning refuses to start while the value is zero. The fleet lease defaults to six hours,
is renewed after every provisioning step, and can be extended during active work with
`./fleet.sh renew-lease`; every fleet renewal extends the reaper to seven hours. The dead-man lease,
not a few unanswered status checks, is the normal unattended cleanup boundary. An explicit `destroy`
removes the workload fleet first and the dedicated reaper last.

The paid proof uses a fresh R2 bucket so retained development objects, expired leases, and their
boot/list traffic cannot contaminate the cost denominator. Mint credentials for that bucket, then
validate that it exists and is empty:

```sh
./fleet.sh preregister-check
./fleet.sh storage-check --require-empty
```

Validate the region, current plan availability, OS, SSH key, complete account inventory, and exact
price before the paid mutation:

```sh
./fleet.sh provider-check
./fleet.sh provision-step 1
```

`provider-check` saves the API response-derived price denominator as
`~/.celld-lab/provider-quote.json`; every later evidence snapshot copies it alongside the normalized
fleet inventory. Its `loaded_*_usd` fields are the ten-node website denominator; its `fleet_*_usd`
fields include the eleventh spare and describe the maximum experiment exposure. `requested_*_usd`
records the current staircase step.

Provisioning and destruction are name- and tag-scoped. `destroy` resolves every instance ID from the
captured provider inventory, refuses an untagged collision, and still requires the exact run prefix
as a confirmation argument. The first paid provisioning step repeats the empty-bucket check. Later
steps require that original clean-start manifest rather than incorrectly requiring a now-used bucket
to remain empty.

For a development-only repetition after the fleet has been destroyed, an existing lab bucket may be
reused explicitly with `provision-step COUNT --reuse-storage`. The resulting storage preflight is
marked `development-only-used-storage`; collection preserves that mark, and the run cannot serve as
clean release or cost-model evidence. Omitting the flag remains fail-closed. Use a fresh bucket and
the normal command for the final staircase.

Do not jump straight to the complete fleet. Run, measure, and collect at each paid hardware step:

```sh
./fleet.sh provision-step 1
./fleet.sh provision-step 2
./fleet.sh provision-step 4
./fleet.sh provision-step 6
./fleet.sh provision-step 8
./fleet.sh provision-step 10
# Only for the failure/takeover phase:
./fleet.sh provision-step 11
```

## Provision and authenticate the overlay

```sh
./fleet.sh provision
./fleet.sh setup
./fleet.sh overlay
```

`overlay` prints one Tailscale login URL for each new VM. Authorize each URL in the intended
tailnet, then freeze the peer inventory:

```sh
./fleet.sh overlay-status
```

The resulting `~/.celld-lab/overlay.json` contains only node names, MagicDNS names, and Tailscale
IPs. It contains no key material.

## Fast candidate loop

Use a local Docker build for focused red/green iterations before spending time on the complete
release gate:

```sh
./fast-candidate.sh --build-only HEAD
./fast-candidate.sh HEAD
./fleet.sh configure
./fleet.sh start-loaded
./fleet.sh listener-backlog
```

`listener-backlog` launches a disposable bucketless process beside n1's real service, pauses it
after readiness, and attempts 1,500 simultaneous TCP handshakes from a pinned Deno container. All
handshakes must enter the kernel accept queue within 1.5 seconds. The production regression admitted
only 129 (the historical backlog of 128 plus one); the probe never pauses or signals the running lab
service.

The script archives an exact commit rather than the dirty worktree, uses the public
`celld/Dockerfile` to build a `linux/amd64` OCI image with pinned Litestream and esbuild, and reuses
Docker BuildKit caches without creating a host Cargo target directory. It compresses the image once,
loads it on every configured node in parallel, and records the image identity under ignored
`~/.celld-lab/dev-artifacts/`. `--build-only` prepares that exact cached image before any fleet node
exists; rerunning without it reuses the archive and performs only the upload/install stage.

The binary-candidate helper stages celld and its pinned Litestream companion through the existing
fast-loop binary lane:

```sh
./fast-binary-candidate.sh --build-only HEAD
./fast-binary-candidate.sh HEAD
./fleet.sh configure
./fleet.sh start-loaded
```

To keep the Rust/V8 build off the operator laptop, copy an exact Linux celld binary and its pinned
Litestream companion from a builder, then use the same commit-scoped staging and upload lane:

```sh
./fast-binary-candidate.sh --build-only --from-binaries /path/to/celld /path/to/litestream HEAD
./fast-binary-candidate.sh --from-binaries /path/to/celld /path/to/litestream HEAD
```

This is still an ungated fast-loop artifact. `--from-binaries` rejects non-Linux/amd64 executables
and records both checksums and the claimed source commit, but the builder is responsible for making
that source claim true; release evidence still requires the gated artifact workflow below.

`configure` then runs the image under systemd with host networking and `/var/lib/celld` mounted from
the VM. Candidate upload and `configure` only stage the next image and unit; they never stop or
restart an already-running service. This keeps image transfer outside the measured rollout and
prevents the fast loop from accidentally imposing a fleet-wide outage. Restart nodes explicitly, one
at a time, after the candidate is present everywhere:

```sh
./fleet.sh restart-loaded
```

Unlike `start-loaded`, this replaces an already-running process and waits for fresh fleet metrics
after each node before continuing. Loaded-node units are enabled so they return after a host reboot;
the spare driver is disabled and credentialless. Setup keeps `/etc/resolv.conf` on systemd-resolved
so Tailscale retains a public DNS upstream across that reboot. The build is explicitly ungated:
after the focused reproduction passes, run the complete release workflow below and reinstall its
celld/Litestream pair before collecting release evidence or publishing.

Every process start generates its own node-session ID and uses a distinct directory below
`/var/lib/celld/sessions`. Dead session directories stay mounted for same-host crash recovery, but
they are outside the new process's Litestream watch until a cell is actually activated. Never pin
restarts to one watched directory: that silently re-registers every database left by prior runs and
makes Litestream memory describe experiment history instead of current residency.

Before each upload, the stopped nodes retain only the currently installed rollback commit and the
incoming candidate in Docker, `/opt/cells-lab/dev`, and `/opt/cells-lab/source`. The upload fails
before transfer if that bounded cleanup leaves less than 1 GiB free. Collected evidence and
preserved cell state are not pruned.

## Install the exact runtime pair

The private release gate must complete successfully for the current commit. Dispatch it explicitly
if the scheduled run has not selected that commit:

```sh
sha=$(git rev-parse HEAD)
gh workflow run release-edge.yml -f sha="$sha"
gh run watch
```

Download and inventory the x86-64 Linux artifact, then install it:

```sh
./prepare-artifacts.sh
./fleet.sh upload
```

`upload` verifies binary SHA-256 values on every VM. It also installs the pinned esbuild version on
n1 and transfers the density fixture through `git archive` from the exact clean commit.

## Pull the gated public container

After the matching source snapshot is exported to `denoland/celld`, its public workflow publishes
x86-64 and ARM64 images. The workflow updates `latest` and the Cargo-version tag, retains
`sha-<public-commit>`, and verifies that the resulting manifest can be inspected anonymously.
Release evidence uses the manifest digest, never a mutable tag.

Resolve the public commit and digest, then bind them to the corresponding monorepo candidate:

```sh
public_sha=$(git ls-remote https://github.com/denoland/celld \
  refs/heads/main | cut -f1)
tag="ghcr.io/denoland/celld:sha-$public_sha"
digest=$(docker buildx imagetools inspect "$tag" |
  awk '$1 == "Digest:" { print $2; exit }')
source_commit=$(git -C ../.. rev-parse HEAD)
./fleet.sh pull-image \
  "ghcr.io/denoland/celld@$digest" \
  "$public_sha" \
  "$source_commit"
```

`pull-image` requires a digest-shaped reference, checks the image's public revision and Cargo
version on every node, extracts the exact celld, Litestream, and esbuild binaries, records their
hashes, and uploads fixtures from the explicitly named monorepo commit. Every node pulls missing
registry layers in parallel, so a ten-node iteration no longer copies the complete OCI archive ten
times from the operator machine.

## Configure, deploy, and start

```sh
./fleet.sh configure
./fleet.sh deploy
./fleet.sh start-loaded
./fleet.sh wait-ready
./fleet.sh diagnose
./fleet.sh collect empty-spare
```

The spare is configured but stopped. Starting the first four nodes directly from R2 proves the
standalone path before load is introduced.

`configure` writes both the current `CELLD_*` names and the legacy `CELLS_*` aliases. That keeps the
exact gated candidate reproducible while the environment-variable rename is in flight; remove the
aliases only after gating a replacement candidate.

`wait-ready` enumerates live bucket leases rather than assuming stable session IDs. It expects four
peers by default. After `start-all`, use `./fleet.sh wait-ready 120 5`.

## Density staircase

Build ingress arguments from the Tailscale inventory:

```sh
ingresses=()
while IFS= read -r ip; do
  ingresses+=(--ingress "http://$ip:8080")
done < <(jq -r '.[0:4][].ip' ~/.celld-lab/overlay.json)
```

Run a conservative first staircase. It seeds ownership evenly across the four loaded nodes;
subsequent sweeps deliberately choose ingress independently of ownership.

```sh
deno run --allow-net density-ramp.ts \
  "${ingresses[@]}" \
  --run-prefix first \
  --owner-nodes 4 \
  --start-per-node 25 \
  --target-per-node 250 \
  --step-per-node 25 \
  --hold-seconds 60 \
  --heap-kb 100 \
  --write-every-seconds 10 \
  --concurrency 64 \
  | tee "~/.celld-lab/results/density-$(date -u +%Y%m%dT%H%M%SZ).jsonl"
```

At each healthy step, collect host and fleet state:

```sh
./fleet.sh status
./fleet.sh diagnose
./fleet.sh collect density-healthy
```

For a chat run, bind the exact generated trace and JSONL result into the snapshot:

```sh
./fleet.sh collect chat-healthy \
  ~/.celld-lab/results/chat-run-manifest.json \
  ~/.celld-lab/results/chat-run.jsonl
```

Collection derives the candidate commit and image identity from the installed runtime selector
rather than the older preregistration. It copies the ungated/gated artifact inventory when present,
hashes both workload files, and records celld RSS, Litestream RSS, whole-container state, the active
watch's SQLite count, retained local crash-history files, and the exact non-secret runtime policy
separately.

Raise the target until the first repeatable boundary appears in memory, CPU, threads, descriptors,
replication health, latency, or errors. A final sacrificial step may fail. Record both the failed
step and the last healthy step. Operational capacity is at most 80% of that first repeatable
boundary. Use a new `--run-prefix` for each independent repetition so the staircase creates a fresh
cell namespace without deleting prior bucket evidence; omitting it retains the original `c0`, `c1`,
… names for compatibility.

Pass `--resume-existing` to run the hold phase against the existing namespace starting at
`--start-per-node`, without reseeding those cells through their original owners. This is useful
after a stopped boundary or while observing pressure-triggered ownership transfer.

To repeat the empty-disk condition after a sacrificial boundary, stop the fleet and preserve every
node's local state under a unique label before restarting. This moves rather than deletes the old
directories and refuses to operate while a service is active:

```sh
./fleet.sh stop-all
./fleet.sh fresh-local-state boundary-1
./fleet.sh start-loaded
./fleet.sh wait-ready
```

After the small run, fill and freeze these fields in `~/.celld-lab/preregister.json` before the
scale-out proof:

- density step and hold duration;
- latency/error/resource stop bounds;
- observed boundary and 80% operational capacity;
- the resident hard cap and the RSS shedding ceiling; and
- spare absorption deadline.

Copy the preregistered values into `~/.celld-lab/config.env`, rerun `configure`, load the four nodes
to their operational capacity, then:

```sh
./fleet.sh start-spare
./fleet.sh diagnose
./fleet.sh collect spare-started
```

The gate passes when n5 acquires a meaningful share through normal requests after pressure-triggered
releases, all values remain readable, epochs advance, and no ownership record is edited manually.

## Durable chatroom and swarm

After the density boundary and shedding proof have been preserved, replace the density deployment
with the chatroom from the same exact commit:

```sh
./fleet.sh deploy-chat
```

One SQLite-backed Durable Object is one room. Its WebSocket path is
`/rooms/<room>?client_id=<stable-id>&after=<sequence>`. The browser UI at `/` uses the same path.
`/rooms/<room>/messages` provides bounded cursor history, `/verify` returns the count, final
sequence, and rolling checksum, and `/alarm` schedules an idempotent system message.

The swarm is an external Deno process. It writes the complete seeded trace before connecting, uses
absolute open-loop event offsets, chooses ingress independently of ownership, repeats ambiguous
message IDs, performs clean and abrupt disconnects, reconnects through a different ingress, leaves
whole rooms idle, pauses selected socket readers, and schedules an alarm cohort. At the end it reads
every room ledger and independently checks sequence continuity, message uniqueness, rolling
checksums, and the `/verify` result.

Build the ingress list as in the density section, then preregister a two-node/100-room dry trace:

```sh
stamp=$(date -u +%Y%m%dT%H%M%SZ)
deno run -A swarm.ts \
  "${ingresses[@]:0:2}" \
  --rooms 100 \
  --clients-per-room 2 \
  --duration-seconds 300 \
  --connect-ramp-seconds 30 \
  --message-rate 50 \
  --payload-bytes 128 \
  --churn-fraction 0.10 \
  --abrupt-fraction 0.25 \
  --duplicate-fraction 0.05 \
  --idle-room-fraction 0.10 \
  --idle-seconds 60 \
  --slow-client-fraction 0.02 \
  --slow-pause-ms 2000 \
  --alarm-room-fraction 0.01 \
  --seed 20260729 \
  --manifest "~/.celld-lab/results/chat-$stamp-manifest.json" \
  --results "~/.celld-lab/results/chat-$stamp.jsonl" \
  --generate-only
```

Remove `--generate-only` with every other argument unchanged to execute that exact trace. Direct
`swarm.ts` runs default their room prefix from the seed, so rerunning the same seed deliberately
exercises idempotency against the same rooms. Pass an explicit `--run-prefix` for a fresh namespace.

For a larger swarm, use `run-chat.ts`. It writes one immutable manifest, starts all driver processes
against a common future wall-clock instant, fails a late shard, assigns exactly one verifier,
preserves each shard's stdout, stderr, and raw JSONL, and joins every record into one
collector-ready `results.jsonl`. A nonzero shard, checksum disagreement, driver error, or
verification error makes the controller nonzero. A controller deadline terminates stuck shards and
still emits their partial or missing-output records; the final command sets the explicit 15-minute
bound.

The controller checks the driver's ephemeral TCP port range before launch and reserves 10% for other
traffic. A 20,000-client run therefore fails fast on the default macOS range of 16,384 ports instead
of starting and producing thousands of misleading `connect EINVAL` errors. Linux's usual 28,232-port
range has sufficient headroom. This is intentionally conservative even though TCP tuples can
theoretically reuse local ports across different destinations: the real 10,000-room run exhausted
the macOS range at exactly 16,384 simultaneous connections.

The controller supplies a unique timestamped `--run-prefix` unless one is explicitly provided. The
seed can therefore remain fixed to preserve the same stimulus distribution without accidentally
attaching a new experiment to durable rooms retained from an older run. The chosen prefix is part of
the manifest and aggregate summary.

`~/.celld-lab/preregister.json` records the fleet, density gates, and candidate intent. The
immutable workload manifest is the chat run's preregistration: it is generated before driver launch
and bound by SHA-256 in the aggregate result and collected snapshot. `fleet.sh collect` rejects a
result stream whose terminal trace checksum or aggregate manifest hash does not match the supplied
manifest, so two different runs cannot be accidentally packaged together.

Build ingress arguments from every configured loaded node:

```sh
source ~/.celld-lab/config.env
ingresses=()
while IFS= read -r ip; do
  ingresses+=(--ingress "http://$ip:8080")
done < <(
  jq -r --argjson count "${LAB_LOADED_NODE_COUNT:-4}" \
    '.[0:$count][].ip' ~/.celld-lab/overlay.json
)
```

The final workload keeps the shape already proven by the smaller hill-climb runs: two clients per
SQLite-backed room, 0.25 messages per room-second, churn, reconnects, duplicate IDs, idle cohorts,
paused readers, and alarms. Eight driver processes split the 20,000 WebSockets while the controller
records global connection and scheduling distributions. For 10,000 rooms, execute it from the first
spare VM rather than the operator workstation:

```sh
stamp=$(date -u +%Y%m%dT%H%M%SZ)
./run-chat-remote.sh "chat-10000-$stamp" 10000 20260735
```

The wrapper uploads only the exact committed harness source, uses the first configured spare as a
driver, runs Deno in a host-networked container with a one-million-file descriptor limit, and copies
the entire result directory back. `driver.json` binds the harness commit, Deno image digest, driver
identity, overlay address, ephemeral port range, file limit, and exit status. The driver receives no
R2 credential and runs no `celld`.

After preserving a green chat run, use its manifest as the durability oracle for process and machine
faults:

```sh
./run-fault-probe-remote.sh \
  "fault-process-$stamp" \
  "~/.celld-lab/results/<green-snapshot>/workload-manifest.json"
```

The remote probe first reads all 10,000 `/verify` endpoints, retrying activation until it has an
exact count, sequence, checksum, and retained-heap baseline for every room. It then prints
`fault_probe_ready` and sustains rotating-ingress reads at a fixed request rate. Inject the
preregistered fault only after that line appears. Transient transport and HTTP failures are measured
as timestamped outage evidence, and the first failure starts an immediate bounded recovery probe
instead of waiting for the next full-room sweep. Successful request latency is retained separately
so a slow restore is not confused with unavailability; any changed ledger is an immediate integrity
failure. Its final pass must recover and match every room before the command can succeed. The driver
remains credentialless, and `driver.json` binds the committed probe, image digest, duration, request
rate, concurrency, request/recovery timeouts, and recovery availability budget. The remote wrapper
defaults `FAULT_PROBE_MAX_RECOVERY_P99_MS` to 30,000. Exact eventual recovery is not sufficient for
a green run when p99 exceeds that budget. All workers in the final verification share one recovery
deadline, so a permanently unavailable fleet cannot multiply the timeout by the room count.

For a machine-loss run behind a health-checked ingress layer, exclude the fault targets from the
probe's direct ingress rotation while leaving every cell in the oracle:

```sh
FAULT_PROBE_EXCLUDE_INGRESSES=0,1 \
  ./run-fault-probe-remote.sh "fault-vm-n1-n2-$stamp" \
  "~/.celld-lab/results/<green-snapshot>/workload-manifest.json"
```

Indices are zero-based positions in the preserved manifest. This models endpoint withdrawal and
isolates ownership/R2 recovery. Run and preserve the unfiltered static-ingress case separately; it
measures dead-endpoint behavior and reports achieved versus target request rate.

The recurring-alarm staircase uses the same room corpus but a separate oracle:

```sh
ALARM_PROBE_GENERATIONS=3 \
ALARM_PROBE_FIRST_DELAY_SECONDS=120 \
ALARM_PROBE_JITTER_WINDOW_SECONDS=60 \
ALARM_PROBE_INTERVAL_SECONDS=60 \
./run-alarm-probe-remote.sh "alarm-10000-$stamp" \
  "~/.celld-lab/results/<green-snapshot>/workload-manifest.json"
```

Each room durably records an exact run ID, generation, scheduled time, firing time, and idempotent
message. The driver arms every room, then deliberately sends no request until the last generation
plus its grace period. Its final independent checks require consecutive generations, no early fire,
no duplicate or missing durable effect, matching chat ledger messages, no pending schedule, and a
bounded lateness p99. The default run spreads each generation over one minute so the waker sees a
realistic continuous due set rather than one synchronized spike.

The driver records every room's per-generation scheduled time, fired time, lateness, missing
generation list, and matching ledger message IDs. It also fails a run whose arming phase overlaps
the earliest due time. Increase `ALARM_PROBE_FIRST_DELAY_SECONDS` before scaling room count; do not
reinterpret schedules rejected as already past due.

The first 1,000-room wake attempt took about 371 seconds to baseline and arm at concurrency 16, so a
180-second first delay overlapped the due window. Use at least 600 seconds for the next 1,000-room
wake run unless the harness first separates prewarming from arming. The overlapped run is still
useful red evidence: it produced exactly 3,000/3,000 durable effects with no semantic errors, while
wake lateness was p50 11.9 seconds, p99 53.3 seconds, and max 304.8 seconds. Do not treat those
latencies as a clean capacity result because some alarms were already due before arming completed.
Bound evidence is `~/.celld-lab/results/20260801T040832Z-alarm-wake-1000-overlap-red`.

Repeating the same cohort with only the first delay changed to 600 seconds completed arming 259
seconds before the earliest due alarm. Fleet residency fell to 109 before the due edge and cycled
through repeated wake/idle eviction during the 60-second recurrence. The run observed exactly
3,000/3,000 durable effects with zero semantic or request errors; wake lateness was p50 9.79
seconds, p95 16.03 seconds, p99 18.72 seconds, and max 24.40 seconds. Driver output is
`~/.celld-lab/results/alarm-wake-1000-clean-20260801T041801Z`; bound evidence is
`~/.celld-lab/results/20260801T045021Z-alarm-wake-1000-clean-green`.

To exercise wake rather than only resident scheduling, preregister an alarm phase with
`LAB_IDLE_EVICT_S` shorter than the first delay and `LAB_ALARM_RESIDENT_MS=0`, run `configure`, and
restart nodes one at a time before arming. Preserve a resident control run separately. Do not poll
room status while the cadence is active: status requests themselves are valid wake sources and would
mask a broken alarm waker.

The first measured resident control used 1,000 rooms, three generations, a 60-second jitter window,
and a 60-second recurrence. It observed exactly 3,000/3,000 durable firings with no early, missing,
duplicate, pending, or ledger errors; lateness was p50 260 ms, p95 472 ms, p99 494 ms, max 500 ms.
Its bound evidence is `~/.celld-lab/results/20260801T033542Z-alarm-resident-1000-warm-green`.

Warm the corpus as its own preregistered phase before using that control as an alarm-semantic gate.
At 64-way concurrency, the first cold baseline had 18/1,000 requests exceed the 20-second request
budget even though every room was subsequently readable in 0.23-0.77 seconds. Preserve that cold
activation result separately; do not hide it by increasing the alarm probe's timeout or letting a
partially armed schedule proceed. The wrapper correctly stops before arming if any baseline fails.

Deployment changes and workload changes are separate axes too. A same-bucket switch from an actor
fixture to the chat fixture is a valuable lifecycle/migration test because old ownership records
remain discoverable. It is not a clean alarm-performance baseline: recovery may spend R2 work trying
to restore a class absent from the active deployment. Use a fresh bucket for isolated alarm capacity
measurements, and preserve the dirty-bucket switch as its own result.

The mostly-idle WebSocket density hill reuses the exact room names from a preserved chat manifest
without writing new messages:

```sh
./run-ws-density-remote.sh \
  "ws-density-20000-$stamp" \
  "~/.celld-lab/results/<green-snapshot>/workload-manifest.json" \
  2
```

Raise `CLIENTS_PER_ROOM` through a preregistered staircase such as 2, 4, 8, and 16. Every socket
replays and validates its room ledger, then remains open for the complete declared duration. The run
fails on an open/protocol/checksum error or any unsolicited close and records how many sockets are
still open at the hold boundary. Driver ephemeral-port capacity is assessed against the largest
planned cohort to one ingress, because Linux source ports can be reused for different destination
tuples.

The wrapper also samples `fleet.sh diagnose` during the hold and writes `diagnose-hold.txt` plus a
machine-readable `fleet-hold.json`. Ratchet a resident-density step with explicit gates:

```sh
WS_DENSITY_MIN_RESIDENT_CELLS=10000 \
WS_DENSITY_MIN_HOST_WEBSOCKETS=20000 \
WS_DENSITY_MAX_LOAD_AGE_MS=15000 \
./run-ws-density-remote.sh \
  "ws-density-20000-resident-$stamp" \
  "~/.celld-lab/results/<green-snapshot>/workload-manifest.json" \
  2
```

`WS_DENSITY_HOLD_SAMPLE_DELAY_SECONDS` selects how far into the hold the snapshot begins (default 20
seconds). Keep enough hold time for the fleet diagnostic to finish. A hibernatable WebSocket is
host-owned and intentionally does not pin its isolate: if `LAB_IDLE_EVICT_S` is shorter than the
test, the socket can remain alive while resident-cell count falls, and its next message reactivates
the cell at a new epoch. Use an idle threshold longer than the complete run when proving resident
density. Use a shorter threshold plus low-rate messages in a separate experiment when proving
hibernation/reactivation behavior. Stop increasing at the first repeatable error, resource, or
latency boundary.

Keep message activity independent from socket count. `WS_DENSITY_MESSAGES_PER_ROOM_SECOND` adds a
seeded fleet-wide Poisson stream while retaining the same connection shape. The driver records the
expected durable IDs, transport sends, broadcast observations, and final ledger count. With
`WS_DENSITY_VERIFY_DURABILITY=1`, it reads every ledger after the hold and fails if any traced
message is absent, any untraced message is present, or any sequence/checksum/verify endpoint
disagrees. Use a fresh run prefix when enabling exact verification so prior corpus messages cannot
be mistaken for untraced writes:

```sh
WS_DENSITY_MESSAGES_PER_ROOM_SECOND=0.01 \
WS_DENSITY_VERIFY_DURABILITY=1 \
WS_DENSITY_VERIFY_CONCURRENCY=64 \
WS_DENSITY_RUN_PREFIX="active-$stamp" \
WS_DENSITY_SEED=20260731 \
WS_DENSITY_MIN_SENT_MESSAGES=5000 \
WS_DENSITY_MIN_RESIDENT_CELLS=10000 \
WS_DENSITY_MIN_HOST_WEBSOCKETS=20000 \
WS_DENSITY_MAX_LOAD_AGE_MS=15000 \
./run-ws-density-remote.sh \
  "ws-active-20000-$stamp" \
  "~/.celld-lab/results/<green-snapshot>/workload-manifest.json" \
  2
```

At 10,000 rooms, `0.01` means about 100 messages/second across the fleet, not 100 per room. Restart
or otherwise clear the prior resident cohort before a fresh-prefix resident-density proof; leaving
both generations resident intentionally turns the run into a capacity-shedding experiment.

The working-set hill deliberately makes the durable population much larger than RAM capacity. For
ten loaded nodes, the following settings preserve room for a 10,000-resident floor and cap the fleet
at 12,500 residents. The RSS limit drives pressure shedding. The one-day idle interval ensures the
experiment measures pressure eviction rather than ordinary idle eviction:

```sh
./fleet.sh stop-all

# Set these in ~/.celld-lab/config.env before reconfiguring.
LAB_WORKERS=128
LAB_ACTIVATIONS=96
LAB_HIBERNATIONS=4
LAB_IDLE_EVICT_S=86400
LAB_MAX_RESIDENT_CELLS=1250
LAB_MAX_RSS_MB=6400
LAB_PRESSURE_OWNERSHIP=release

./fleet.sh configure
./fleet.sh fresh-local-state working-set-1
./fleet.sh start-loaded
./fleet.sh wait-ready 180 10
```

`LAB_PRESSURE_OWNERSHIP=release` makes pressure eviction a fleet handoff: celld hibernates the
runtime and conditionally publishes an unowned record so later demand can move to spare or newly
added capacity. `sticky` makes it a local residency-cache eviction instead: the continuously leased
owner retains its fenced epoch and can restore without an ownership GET/CAS. Use `release` for
rebalance and drain experiments; use `sticky` when measuring an oversubscribed durable population on
a fixed, already balanced fleet. Sticky mode is deliberately rejected with lazy node leases.

Validate the driver and the pressure path with a short 20,000-cell pilot first:

```sh
stamp=$(date -u +%Y%m%dT%H%M%SZ)
WORKING_SET_NAMESPACE="lru-pilot-$stamp" \
WORKING_SET_CELLS=20000 \
WORKING_SET_RESIDENT_TARGET=10000 \
WORKING_SET_HOT_CELLS=8000 \
WORKING_SET_PHASE_DURATION_SECONDS=30 \
WORKING_SET_SETTLE_SECONDS=15 \
WORKING_SET_FINAL_SAMPLE=1000 \
WORKING_SET_MIN_RESIDENTS=10000 \
./run-working-set-remote.sh "working-set-pilot-$stamp"
```

The default full run seeds 100,000 named cells with one unique durable message each, while admitting
at most 10,000 residents across the fleet. It then runs a stable 8,000-cell heavy-headed hot set,
shifts to a disjoint 8,000-cell cohort, and finally addresses the complete corpus uniformly:

```sh
stamp=$(date -u +%Y%m%dT%H%M%SZ)
WORKING_SET_NAMESPACE="lru-$stamp" \
WORKING_SET_MIN_RESIDENTS=10000 \
./run-working-set-remote.sh "working-set-100000-$stamp"
```

Each traffic phase defaults to five minutes at 200 exact reads/second followed by 30 seconds with no
traffic so pressure shedding can settle. Every read verifies the cell's sequence, checksum, retained
heap, and durable message. The final deterministic 10,000-cell sample checks the complete corpus
rather than only the hot cohorts. Seeding retries one cell for up to ten minutes by default because
a correctly enforced resident ceiling can temporarily reject cold admission until RSS shedding
releases capacity; `WORKING_SET_SEED_RETRY_SECONDS` changes that budget.

The driver captures every node's live `/state` at seed completion, after every traffic phase, and
after the final sample. Each snapshot records the exact resident Durable Object identities, so the
summary can reject cross-node duplicate residency and prove both the resident floor and set turnover
without depending on log wording. A green run requires zero request, durability, or state snapshot
failures; zero duplicate or unknown resident identities; zero activation failures or self-fences;
nonzero resident-set turnover; no ordinary idle eviction; every snapshot within the declared fleet
bounds; and at least 80% retention among the most recently touched resident-sized window. Preserve
the first red result before changing that threshold or any one workload axis.

The fleet advertises the recorded Tailscale IPs directly and leaves Tailscale DNS override disabled.
This keeps peer routing private without making MagicDNS and systemd-resolved each other's external
DNS upstream, a loop that otherwise makes R2 resolution hang while direct DNS probes remain healthy.

For smaller steps that fit the operator machine's port range, the equivalent direct command is:

```sh
deno run -A run-chat.ts \
  --shards 8 \
  --lead-seconds 15 \
  --start-tolerance-ms 1000 \
  --verification-delay-seconds 60 \
  --timeout-seconds 900 \
  --messages-per-room-second 0.25 \
  --output-dir "~/.celld-lab/results/chat-$stamp" \
  "${ingresses[@]}" \
  --rooms 10000 \
  --clients-per-room 2 \
  --duration-seconds 300 \
  --connect-ramp-seconds 120 \
  --payload-bytes 128 \
  --churn-fraction 0.10 \
  --abrupt-fraction 0.25 \
  --duplicate-fraction 0.05 \
  --idle-room-fraction 0.10 \
  --idle-seconds 60 \
  --slow-client-fraction 0.02 \
  --slow-pause-ms 2000 \
  --alarm-room-fraction 0.01 \
  --request-timeout-ms 10000 \
  --verify-concurrency 64 \
  --seed 20260730
```

Use fresh seeds and the same per-room rate at 1,000, 2,500, 5,000, 7,500, and 10,000 rooms. Preserve
a bound snapshot after every healthy step and the first failed step; do not tune through several
variables at once. For ten loaded nodes, set the hard resident cap to 1,250 before the staircase so
the website's 1,000 residents/node target retains 25% admission headroom. That is not sufficient for
an N-2 availability claim: after losing two nodes, 10,000 / 8 lands exactly on the 1,250 hard
ceiling. The measured N-2 policy uses a 1,563 cap, which leaves the 1,250-cell survivor equilibrium
at 80% of the hard limit. Record the resident cap and the RSS threshold in every fault result.

## Worker-only workloads

The Worker probe deliberately makes no Durable Object calls. It deploys a top-level Worker through
native `celld deploy`, restarts the ten loaded nodes onto that deployment, and runs a closed-loop
concurrency staircase from the spare driver VM:

```sh
stamp=$(date -u +%Y%m%dT%H%M%SZ)
WORKER_PROBE_DURATION_SECONDS=30 \
WORKER_PROBE_CONCURRENCIES=16,64,256 \
WORKER_PROBE_CPU_ITERATIONS=100000 \
  ./run-worker-probe-remote.sh "worker-$stamp"
```

The `noop` profile measures the HTTP server, top-level isolate dispatch, JSON response, and network
path. The `cpu` profile runs a deterministic integer checksum in user JavaScript and verifies it on
the driver, exposing scheduler saturation without storage or actor routing. Every step records RPS,
latency, exact response failures, and a simultaneous Docker resource sample for the driver and all
servers. A plateau is a celld result only when the driver sample retains CPU headroom; otherwise add
driver VMs or shard the generator before raising server-side conclusions.

If the central driver plateaus with CPU headroom, distribute one loopback generator onto each loaded
node. This intentionally spends host CPU on generation, so it is a lower bound on server capacity,
but it removes the single Tailscale/driver path and can prove whether aggregate Worker throughput
scales with nodes:

```sh
WORKER_PROBE_PROFILES=noop,cpu \
WORKER_PROBE_CONCURRENCIES=64 \
  ./run-worker-probe-local-fleet.sh "worker-local-$stamp"
```

The distributed summary sums exact request counts/RPS and reports the range of per-node latency
percentiles. Resource evidence contains simultaneous celld and generator samples on every host,
whether celld is the gated container or a fast-loop host binary; interpret their combined CPU
because the generator is deliberately colocated. The wrapper uses each provider's native SSH target,
including exe.dev hostnames when no public IPv4 address is assigned.

The first ten-node staircase on 2026-07-31 established the following lower bound. Each profile ran
for 30 seconds with one loopback generator and one celld process on every 4-vCPU loaded node; every
response was checked and all 7.94 million requests across the six steps succeeded:

| Profile              | Concurrency/node | Fleet RPS | Mean node p99 |
| -------------------- | ---------------: | --------: | ------------: |
| noop                 |               16 |    42,115 |       12.4 ms |
| noop                 |               64 |    53,741 |       29.2 ms |
| noop                 |              256 |    55,693 |       81.4 ms |
| CPU, 100k iterations |               16 |    33,539 |       14.5 ms |
| CPU, 100k iterations |               64 |    40,343 |       36.7 ms |
| CPU, 100k iterations |              256 |    39,205 |      128.1 ms |

Concurrency 64/node is the useful first operating knee: moving to 256 gains only 3.6% for `noop`,
loses 2.8% for the CPU profile, and greatly increases tails. The colocated generators consume about
0.8-1.0 CPU each, so these figures are not a clean maximum for four server cores. They do prove that
Worker throughput scales across the fleet. A central n11 driver had plateaued around 5,000 RPS with
CPU headroom, while one node's loopback probe independently reached the same rate; the central
Tailscale/network path, not aggregate celld dispatch, caused that plateau.

Raw driver results are `~/.celld-lab/results/worker-local-fleet-20260801T051057Z` (concurrency 64)
and `~/.celld-lab/results/worker-local-stair-20260801T051509Z` (16 and 256). Bound fleet evidence is
`~/.celld-lab/results/20260801T052115Z-worker-local-fleet-staircase-green`.

The CPU-intensity follow-up held the deployment and node count fixed. At one million iterations and
concurrency 64/node, the fleet sustained 11,246 RPS with zero failures and mean node p99 125 ms;
celld averaged 3.05 cores/node. At ten million iterations, c4/c16/c64 produced 1,858/2,000/1,951 RPS
and mean node p99 35.5/195.5/1,586 ms. c4 therefore retained 93% of maximum throughput with a 45x
smaller tail than c64. Concurrency is an offered-load control, not one universal Worker tuning
value: CPU-heavy requests need a much lower queue depth. Raw results are
`~/.celld-lab/results/worker-cpu-1m-20260801T052419Z`,
`~/.celld-lab/results/worker-cpu-10m-20260801T052710Z`, and
`~/.celld-lab/results/worker-cpu-10m-lowc-20260801T052940Z`.

Exercise native deployment separately from the throughput staircase. This deploys a versioned Worker
A, proves every node serves it, starts one continuous probe that accepts only exact A or B
responses, deploys B through `celld deploy`, and rolls the ten nodes one at a time before proving a
steady B fleet:

```sh
stamp=$(date -u +%Y%m%dT%H%M%SZ)
./run-worker-cutover-remote.sh "worker-cutover-$stamp" 15 120 64
```

The result records exact per-ingress A/B counts and first/last observation timestamps alongside an
action timeline for deployment and each node's restart/ready edge. Status and response-integrity
errors are never accepted. The cutover gate permits at most 10% transport errors because this probe
deliberately addresses each node directly and has no load balancer to remove a restarting endpoint;
steady A and B permit none. Treat the measured transport fraction and outage duration as evidence
for the future load-balancing/retry contract, not as an assertion that direct node addresses should
remain available through process restart.

The first A→B cutover completed 533,637 requests while all ten nodes restarted serially: 531,015
exact A/B responses, 2,622 direct-endpoint transport failures (0.49%), and zero status or integrity
errors. Successful-response p99 remained 27.5 ms, every node stopped returning A before returning B,
and each observed version gap was below 0.8 seconds. The steady A and B controls completed 171,503
requests with zero failures. Raw results are `~/.celld-lab/results/worker-cutover-20260801T054243Z`;
bound evidence is `~/.celld-lab/results/20260801T054732Z-worker-cutover-green`.

Start with the listed staircase and preserve the first failed or plateaued point. Then vary one
axis: CPU iterations at concurrency 64, node count, or deploy/node-loss under load. A clean maximum
throughput experiment needs generators on separate VMs or a generator demonstrably using less than
one core per server core under test. Use a fresh bucket for a clean Worker capacity claim; a bucket
containing old actor ownership is still useful as a noisy deployment-migration test, but background
recovery can contaminate CPU and R2 observations.

## Actor-call workloads

The actor benchmark isolates calls between Durable Objects from the larger chat workload. Deploy it
through the same standalone path a user runs, then restart the loaded processes so every node reads
the new deployment pointer:

```sh
./fleet.sh deploy-actor-bench
./fleet.sh stop-all
./fleet.sh start-loaded
./fleet.sh wait-ready 180 10
```

Start with the correctness gate. It hits every loaded ingress and requires A-to-A, A-to-B, and the
reentrant A-to-B-to-A cycle to return the exact hop count and final actor. A timeout is a failure;
the cycle must not deadlock while A awaits B's callback:

```sh
stamp=$(date -u +%Y%m%dT%H%M%SZ)
./run-actor-bench-remote.sh "actor-smoke-$stamp" smoke
```

The same actor code provides longer sequential waterfalls and wrapped rings. Change only one axis
per run and preserve the first failed point:

```sh
ACTOR_BENCH_ACTORS=1000 ACTOR_BENCH_HOPS=10 \
  ./run-actor-bench-remote.sh "waterfall-10-$stamp" waterfall 60 64

ACTOR_BENCH_ACTORS=1000 ACTOR_BENCH_RING_SIZE=100 ACTOR_BENCH_HOPS=100 \
  ./run-actor-bench-remote.sh "ring-100-$stamp" ring 60 64
```

In ring mode, `ACTOR_BENCH_ACTORS` is the number of disjoint ring prefixes (ring count), not the
number of cells: the addressable population is ring count × `ACTOR_BENCH_RING_SIZE`. Concurrency 64
with one ring sends 64 overlapping traversals through the same actors; 64 rings approximates one
in-flight traversal per ring; 1,000 rings of size 100 defines a 100,000-cell population that can
exercise activation and residency turnover without requiring 100,000 simultaneous clients. Compare
those shapes at fixed hops and concurrency before changing ring length.

The closed-loop scheduler deliberately does not cap concurrency per ring: when a fast traversal
finishes it can submit another request to a ring that still has an older traversal in flight. The
summary records the observed maximum in-flight count for every ring, how many rings made any
progress, an exact starvation count, and the twenty least-progressing rings. It also separates the
fixed offered-load window from the time spent draining requests that were still in flight at its
end. Use those teeth before interpreting aggregate RPS: a healthy ring run must attempt every ring,
and a throughput comparison is not a fairness result if some rings report zero successes.

WebSocket mode opens hibernatable sockets through independently selected ingress nodes and performs
one outstanding echo at a time on each socket. It reports TCP/WebSocket-open time, actor-ready time,
and steady-state echo RTT separately:

```sh
ACTOR_BENCH_ACTORS=1000 ACTOR_BENCH_SOCKETS=10000 \
  ./run-actor-bench-remote.sh "ws-ping-pong-10000-$stamp" websocket 300 256
```

Run small actor counts first to measure hot routing, then raise `ACTOR_BENCH_ACTORS` to force cold
activation, cross-node ownership, and residency turnover. Waterfall length, actor population,
concurrency, and socket count are independent axes; do not raise them together.

## Public-example workload matrix

The small projects in `celld/examples/` are executable release contracts, not merely snippets. Run
the exact checked-in project through native deployment with `./fleet.sh deploy-example NAME`, then
restart the loaded nodes and probe every ingress. Do not copy one into a lab-only fixture: drift
would allow the public example to be broken while its substitute stays green.

| Example   | Semantic oracle                                              | Scale axis                            | Fault/lifecycle axis                                |
| --------- | ------------------------------------------------------------ | ------------------------------------- | --------------------------------------------------- |
| `hello`   | exact URL-bearing response on every ingress                  | stateless RPS and body size           | A→B deploy during traffic                           |
| `webapi`  | URL, query, UTF-8, base64, and merged-header values          | query/header variation                | deploy cutover preserves response shape             |
| `counter` | concurrent results form one gap-free integer interval        | same-cell serialization               | restart owner and preserve the next value           |
| `async`   | timer advances, async state increments remain gap-free       | slow-event fairness versus fast cells | kill during timer/storage continuation              |
| `body`    | exact JSON echo and per-cell accumulated sum                 | cell count and request-body size      | cross-node proxy plus owner loss                    |
| `router`  | each path has an independent gap-free sequence               | many names, hot/cold/uniform traffic  | residency cycling and node loss                     |
| `wsecho`  | exact echo and durable monotonic message count               | sockets per actor and actor count     | hibernate between pings; reconnect after owner loss |
| `alarm`   | one arm produces one durable firing and clears pending state | independent due-time cohorts          | hibernate, restart, synchronized herd, retry        |

The first pass is a semantic deploy suite over all eight projects. The hills then reuse the most
discriminating shapes instead of treating every example as an RPS benchmark: `router` supplies the
100,000-cell residency corpus, `async` supplies scheduler head-of-line pressure, `wsecho` supplies
socket/hibernation churn, and `alarm` supplies timer herds. Every result needs a non-vacuity tooth
(all names attempted, every ingress observed, or every due generation accounted for) before its
aggregate latency or throughput is meaningful.

Run one exact-example gate from the spare driver with:

```sh
stamp=$(date -u +%Y%m%dT%H%M%SZ)
./run-example-probe-remote.sh "example-router-$stamp" router 1000 64 100
```

The wrapper deploys the selected public project, restarts the loaded fleet onto that deployment, and
preserves deployment/readiness/driver evidence. Request count, concurrency, and actor count are
independent. The semantic oracle is example-specific; for example, the router invocation above
requires each of 100 paths to produce its own gap-free sequence despite requests rotating over all
ten ingresses.

If a harness-only failure occurs after the exact deployment is already current and the nodes have
not changed version, retry without paying another deployment/restart cycle:

```sh
EXAMPLE_PROBE_REUSE_DEPLOYMENT=1 \
  ./run-example-probe-remote.sh "example-router-retry-$stamp" router 1000 64 100
```

This is deliberately opt-in and recorded in `driver.json`; never use it to claim that a newly
changed example was deployed.

The counter's restart contract has a dedicated wrapper. It runs one gap-free interval, serially
restarts the loaded fleet, runs a second interval against the unchanged deployment, and rejects a
reset, skipped value, or non-adjacent generation boundary:

```sh
./run-counter-restart-remote.sh "counter-restart-$stamp" 200 32
```

The two ordinary example-probe result directories preserve their independent semantic evidence; the
wrapper's result contains the transition log and the cross-generation proof. Escalate the same
oracle to a crash: `--kill` sends `SIGKILL` only to each loaded service's main process, waits for a
new authoritative process before moving to the next node, and then runs the adjacent interval:

```sh
./run-counter-restart-remote.sh --kill "counter-kill-$stamp" 200 32
```

To prove remote restore rather than same-host recovery, `--host-loss` first forces every registered
database through Litestream's `sync -wait`, stops the fleet, preserves and replaces
`/var/lib/celld`, then starts from empty local state before running the second interval:

```sh
./run-counter-restart-remote.sh --host-loss "counter-host-loss-$stamp" 200 32
```

The explicit sync is load-bearing. This mode proves restore from a known-remotely-durable point; it
does not disguise Litestream's asynchronous replication window as zero-RPO durability.

To cross a code deployment with live Durable Object state, deploy the private A/B fixture and run
three gap-free intervals: version A, version B after its deployment restart, and unchanged version B
after another process restart. The bounded semantic driver uses the spare when one exists and may
cohost with celld in a one-node development lab:

```sh
./run-stateful-cutover-remote.sh "stateful-cutover-$stamp" 200 32
```

The proof requires B to serve B code while retaining A's creation marker, and requires the counter
intervals to be exactly adjacent across both boundaries. A reset, skipped write, stale code image,
different actor identity, or vacuous phase fails the run.

Population phases print progress every 100 completed requests. Once any request fails, the driver
stops scheduling new work, drains only the at-most-concurrency requests already in flight, and
returns the first red result. A large corpus must not multiply one systemic timeout by every
remaining cell. For multi-cell `router` and `body` runs, the summary also separates initial
population from the verification pass, including elapsed time, throughput, and latency distributions
for each. Keep the idle threshold shorter than the population phase when the verification pass is
intended to measure hibernate/wake cycling.

## Evidence and cleanup

Collected snapshots live under `~/.celld-lab/results/` and intentionally exclude credential files.
Before publishing a report, verify:

- `diagnose.txt` contains the configured number of compatible, reachable overlay peers;
- all runtime and Litestream hashes match the candidate inventory;
- `*-egress-deny.txt` has zero packets for the celld.dev rule;
- the last healthy step and first failed step are both preserved;
- the spare's ownership and epoch transitions are visible; and
- no log contains a credential value.

Stop services without deleting evidence:

```sh
./fleet.sh stop-all
```

VM deletion is intentionally guarded and does not delete the R2 bucket or revoke the parent token:

```sh
./fleet.sh destroy --confirm cells-lab-20260729
```

Delete the dedicated R2 bucket only after its retained raw evidence has been copied to the report
location. Revoke the parent R2 token separately in the Cloudflare dashboard.
