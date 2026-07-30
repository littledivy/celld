# Standalone release lab

This directory operates the pre-workload release gate: four loaded `celld` nodes, a fifth spare,
Tailscale peer networking, and one dedicated R2 bucket. There is no CMCP enrollment, installation
record, presence socket, or managed storage provisioning anywhere in the path.

The lab deliberately reuses the small density fixture in `tests/p0/perf`. It retains a controlled
amount of heap per cell, rotates requests across all ingress nodes, and performs an idempotent
SQLite write on a fixed cadence. The chatroom and its WebSocket swarm come after this test has
exposed the substrate boundary.

## Fixed resources

- R2 bucket: `cells-release-lab-20260729`
- loaded VMs: `<prefix>-n1` through `<prefix>-n4`
- spare VM: `<prefix>-n5`
- VM tag: `cells-release-lab`
- candidate: exact successful `release-edge.yml` artifact for the checked-out commit
- Litestream: version and commit from `cells/litestream-release.env`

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

The operator machine holds a 30-day R2 user token restricted to object read/write on the lab bucket.
`mint-r2-credentials.sh` derives seven-day temporary S3 credentials restricted to the same bucket.
Only those temporary credentials are copied to the VMs. See Cloudflare's
[temporary credential documentation](https://developers.cloudflare.com/r2/api/s3/temporary-credentials/).

Every `celld` service runs as an unprivileged `celld` user. On each VM, `celld.dev` resolves to a
dedicated loopback address and an owner-scoped iptables rule rejects and counts any connection
attempt from that user. The result collector preserves those counters.

## Prepare

Requirements on the operator machine:

- authenticated `ssh exe.dev`;
- authenticated `gh`;
- authenticated Tailscale client with access to the intended tailnet;
- Deno, `jq`, `curl`, `gzip`, and `shasum`;
- a clean checkout on the exact candidate commit.

Initialize ignored state and inspect the defaults:

```sh
cd tests/release-lab
./fleet.sh init
$EDITOR .state/config.env
$EDITOR .state/preregister.json
```

Create a Cloudflare R2 user token named for the run with:

- Object Read & Write;
- the `cells-release-lab-20260729` bucket only; and
- a bounded parent TTL.

Store the two values needed to derive temporary credentials:

```sh
install -m 600 /dev/null .state/r2-parent.env
$EDITOR .state/r2-parent.env
```

The file format is:

```sh
R2_PARENT_API_TOKEN='the token value'
R2_PARENT_ACCESS_KEY_ID='the access key ID'
```

Do not put the parent secret-access key in this file; the Temporary Credentials API does not need
it. Then mint the VM credential:

```sh
./mint-r2-credentials.sh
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

The resulting `.state/overlay.json` contains only node names, MagicDNS names, and Tailscale IPs. It
contains no key material.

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

## Configure, deploy, and start

```sh
./fleet.sh configure
./fleet.sh deploy
./fleet.sh start-loaded
./fleet.sh diagnose
./fleet.sh collect empty-spare
```

The spare is configured but stopped. Starting the first four nodes directly from R2 proves the
standalone path before load is introduced.

## Density staircase

Build ingress arguments from the Tailscale inventory:

```sh
ingresses=()
while IFS= read -r ip; do
  ingresses+=(--ingress "http://$ip:8080")
done < <(jq -r '.[0:4][].ip' .state/overlay.json)
```

Run a conservative first staircase. It seeds ownership evenly across the four loaded nodes;
subsequent sweeps deliberately choose ingress independently of ownership.

```sh
deno run --allow-net density-ramp.ts \
  "${ingresses[@]}" \
  --owner-nodes 4 \
  --start-per-node 25 \
  --target-per-node 250 \
  --step-per-node 25 \
  --hold-seconds 60 \
  --heap-kb 100 \
  --write-every-seconds 10 \
  --concurrency 64 \
  | tee ".state/results/density-$(date -u +%Y%m%dT%H%M%SZ).jsonl"
```

At each healthy step, collect host and fleet state:

```sh
./fleet.sh status
./fleet.sh diagnose
./fleet.sh collect density-healthy
```

Raise the target until the first repeatable boundary appears in memory, CPU, threads, descriptors,
replication health, latency, or errors. A final sacrificial step may fail. Record both the failed
step and the last healthy step. Operational capacity is at most 80% of that first repeatable
boundary.

After the small run, fill and commit these fields in `.state/preregister.json` before the scale-out
proof:

- density step and hold duration;
- latency/error/resource stop bounds;
- observed boundary and 80% operational capacity;
- resident high and low watermarks; and
- spare absorption deadline.

Copy the preregistered values into `.state/config.env`, rerun `configure`, load the four nodes to
their operational capacity, then:

```sh
./fleet.sh start-spare
./fleet.sh diagnose
./fleet.sh collect spare-started
```

The gate passes when n5 acquires a meaningful share through normal requests after pressure-triggered
releases, all values remain readable, epochs advance, and no ownership record is edited manually.

## Evidence and cleanup

Collected snapshots live under `.state/results/` and intentionally exclude credential files. Before
publishing a report, verify:

- `diagnose.txt` contains five compatible, reachable overlay peers;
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
