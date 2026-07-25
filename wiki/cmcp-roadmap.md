# Managed Control Plane roadmap

**Status: execution roadmap, 2026-07-24.**

This is the implementation roadmap for the product and architecture in
[[cmcp]]. It turns the intended first-run flow into independently shippable
milestones with explicit exit gates.

Public product and CLI copy says **Managed Control Plane**. Internal design
documents may use **Cells Managed Control Plane (CMCP)**.

## Product flow

The target experience is:

```text
curl -fsSL https://celld.dev/install.sh | sh
  │
  └─ installs celld; does not execute it

celld
  │
  ├─ existing managed installation enrollment
  │    └─ new node session → next loopback port → start from bucket
  │
  └─ no managed enrollment
       ├─ open https://celld.dev/control/auth/<code>
       │    └─ sign in → choose/create fleet → provision R2 bucket
       │       → deliver installation credentials → save enrollment
       │       → new node session → start
       │
       └─ celld --no-control-plane --bucket s3://...
            └─ use flags + operator credential chain → validate → start
```

After enrollment, both branches converge on the same bucket-backed runtime:

```text
managed installation enrollment OR standalone flags
  → normalized runtime settings → bucket credentials → deploy pointer
  → node lease → cell ownership/fencing → SQLite/LTX → serve
```

The managed connection starts alongside that path. It may improve deployment
delivery and discovery, but it never grants ownership or decides whether a
node may continue serving.

### Network contract

The bucket and CMCP discover owner addresses; neither makes those addresses
reachable. A single home node works locally or over the operator's chosen
ingress. Multiple nodes must share a routable VPC, LAN, WireGuard, or Tailscale
network. The CMCP connection is outbound and works behind NAT, but it is not a
traffic relay or NAT-traversal service.

This boundary is deliberate: relaying requests through celld.dev would put CMCP
on the data path and turn its outage into a fleet outage. See [[adding-nodes]].

### Dashboard contract

The dashboard must not collapse durable enrollment, ephemeral process presence,
and authoritative runtime state into one green dot.

| concept | lifetime and authority | dashboard meaning |
| --- | --- | --- |
| fleet | durable CMCP record plus fleet bucket | the customer's cluster and storage boundary |
| installation | durable CMCP record and local credential | one enrolled machine/user installation |
| node session | one running `celld` process; advisory presence | a currently connected runtime node |
| lease/ownership | authoritative bucket record | which node may own and serve a cell |

The existing durable `instances` model is closest to **installations**. CMCP
needs a separate node-session model keyed by installation and the process's
random node-session ID:

- D1 stores fleets, environments, installations, credential metadata,
  deployments, and audit events.
- The per-fleet presence DO holds currently connected node sessions without
  writing every ping to D1.
- R2 remains the source of truth for leases, ownership, deployment state, and
  durable cell data.

The first dashboard navigation is:

```text
Overview | Nodes | Deployments | Storage | Installations
```

The Overview is optimized for the zero-argument demo:

```text
Fleet: My fleet
Environment: prod

Installation: Ryan's MacBook
  Node A  127.0.0.1:8080  connected · owns 1 cell
  Node B  127.0.0.1:8081  connected · idle · no lease required
```

Status vocabulary is part of the correctness contract:

- **CMCP connected** means the advisory socket is alive.
- **Peer reachable** means a direct signed peer probe succeeded.
- **Lease/owner** comes from the bucket, not presence.
- **Serving** is a node report, not an ownership grant.
- **Control connection lost; serving status unknown** is used after presence
  disappears. The dashboard must not claim the node or fleet is down.
- **Connected · idle · no lease required** is healthy after lazy leases.

The activity stream may report observations such as acquire, proxy, disconnect,
lease expiry, restore, and new epoch. It is explicitly advisory: viewing or
losing the dashboard cannot cause any transition.

Installation controls show enrollment time, credential status, active node
sessions, rotate, and revoke. Revocation warns that every local process sharing
that installation record will lose access. Secrets are never displayed.

## Product priorities

These priorities decide ambiguous product and implementation choices:

1. **Performance and correctness in every mode.** Managed and standalone
   behavior share one runtime implementation and one release gate. CMCP may
   improve operations and discovery latency, never ownership semantics or the
   serving hot path.
2. **Self-hosted compute is the deployment model in every scenario.** Managed
   and standalone users both run `celld` and customer traffic on their own
   machines and networks. CMCP is a companion to self-hosting, not a hosted
   compute mode or a future migration away from it.
3. **CMCP is the default companion and requires an explicit opt-out.**
   Argument-free `celld` offers and uses managed enrollment. A user explicitly
   opts out with `--no-control-plane`; CMCP is not a feature they must discover
   and enable later.
4. **Standalone is complete, not deliberately inconvenient.** Every managed
   capability has a documented standalone/manual boundary where practical.
   CMCP wins by automating work, integrating the pieces, and presenting them
   well—not by withholding runtime correctness or portability.
5. **Optimize the local demo.** Two bare `celld` commands, one browser
   approval, no bucket setup, and an immediately legible two-node dashboard
   are the primary product acceptance test.
6. **Free should lead naturally to paid.** The free managed bucket proves the
   product without a card. Paid conversion removes real limits and operational
   work without migrating compute, changing APIs, or trapping data.
7. **Prefer features that compound CMCP value.** For every runtime or storage
   capability, ask whether CMCP can make it meaningfully easier through
   automation, history, diagnostics, visualization, policy, or billing while
   preserving the open engine and bucket format.

The preferred product pattern is:

```text
open engine primitive + documented manual operation
  → CMCP automation, visibility, history, and support
```

Examples include deploy versus deploy history/rollback, bucket credentials
versus automatic provisioning/rotation, raw LTX versus restore workflows, and
node leases versus a legible fleet dashboard. This is an upsell through saved
work and confidence, not artificial friction.

## Sequencing principles

1. **Build standalone first.** Managed enrollment and standalone flags should
   feed the same normalized in-memory runtime settings. A general user-authored
   configuration file is not required.
2. **Prove outage independence before adding advisory presence.** A cached
   managed installation must cold-start with every celld.dev route blocked.
3. **Keep one authority.** R2 remains authoritative for node leases, cell
   ownership, fencing epochs, deployments, and durable state in both modes.
4. **Add tests with each milestone.** Managed and standalone behavior must not
   drift into two implementations.
5. **Do not launch an unbounded free resource.** Provisioning can ship to an
   allowlist before quotas, metering, and abuse controls are ready.
6. **Preserve the ordinary path.** Enrollment, presence, metering, and billing
   must add no per-request lookup, allocation, channel, task, or bucket
   operation to the buffered and unsignaled serving path.
7. **Optimize only from evidence.** A cost reduction does not justify a new
   correctness authority, and a functional pass does not excuse a throughput,
   latency, or RSS regression.
8. **Review the CMCP opportunity.** Every milestone records:
   - the complete standalone result;
   - the additional managed convenience;
   - the dashboard or operational surface it enables;
   - whether it creates an honest free-to-paid conversion reason.

## Non-negotiable reliability, correctness, and performance gates

These gates apply to every milestone. Passing the milestone-specific exit gate
is not sufficient by itself.

### Reliability and correctness

- The bucket remains the only authority for node leases, cell ownership,
  fencing epochs, deployment state, and durable data.
- CMCP and its presence DO are treated as unavailable, delayed, duplicated,
  reordered, and stale inputs. None may cause takeover, extend ownership, or
  suppress self-fencing.
- Managed and standalone modes use the same runtime state machine after
  configuration is loaded. Managed mode supplies configuration and advisory
  signals; it does not fork the storage or ownership implementation.
- Existing binary invariants remain hard gates:
  - at most one writer to a cell prefix;
  - zero acknowledged writes lost under process kill;
  - self-fence within the established TTL/evaluation bound;
  - zero warm-request bucket operations;
  - zero idle per-cell bucket operations (amended 2026-07-25: plus O(1) per
    fleet per wake tick while hibernated alarms are pending — the wake
    index and advisory waker, [[alarms]]);
  - bounded async operations with no orphan tasks or unresolved promises.
- Every bug found during development becomes a deterministic regression test
  or a permanent simulator seed before the fix merges.
- No retry is allowed to make a test green. Retry behavior belongs in the
  modeled system; tests themselves remain deterministic.

### Performance

- Before changing runtime startup, routing, leases, deployment discovery, or
  the request path, capture the current baseline on the fixed benchmark host.
- After the change, report the full [[http-performance]] set:
  - RPS as a same-session ratio to Deno/Bun;
  - p50, p99, and max latency;
  - idle and peak RSS.
- Benchmark hello, direct Durable Object fetch, small JSON, and large JSON.
  Lease work additionally reports bucket operations per idle and active node.
- A functional feature may not silently tax every request. Exceptional
  semantics may pay for their own channels/tasks; ordinary buffered and
  unsignaled operations retain their direct path.
- A regression blocks rollout until it is understood and explicitly accepted
  with a written budget. Shared-runner noise may alert, but release performance
  decisions use dedicated hardware and same-session controls.

### Change and rollout discipline

1. Write or identify the invariant and its failing test before changing the
   mechanism.
2. Make the smallest change that satisfies it; do not combine a safety change
   with an unrelated topology or performance rewrite.
3. Run public unit/integration tests, the private Workerd-derived corpus, the
   simulator seed corpus, and the milestone failure matrix.
4. Measure the affected performance and operation-count paths.
5. Introduce changes to routing, presence, or lease lifecycle behind an
   off-by-default switch.
6. Run shadow mode first when possible: observe the proposed decision while
   the existing bucket mechanism remains authoritative.
7. Canary one internal fleet, then a bounded allowlist, before broad rollout.
8. Keep the prior path available for immediate rollback until the new path has
   survived the defined soak and fault-injection window.

The release gate records the exact public `cells` SHA, private test result,
benchmark result, feature state, and rollback procedure. “Seems equivalent” is
not an acceptance criterion.

## Current foundation

- [x] Four-platform checksum-verified installer artifacts and R2 release
  channels.
- [x] Installer installs without executing `celld`.
- [x] Publish the four-platform pinned `celld`/Litestream runtime pairs and
  prove the installer verifies both, executes neither, preserves an existing
  install on a corrupt second artifact, and still installs legacy releases.
- [ ] Negotiate enrollment capabilities explicitly. CMCP must not report a
  managed-storage claim as connected unless that client can consume and
  persist the storage handoff. Deploy the compatible stable client before
  enabling a new required server-side handoff.
- [x] Argument-free `celld` creates a one-time browser activation claim.
- [x] Google login, fleet/environment creation, one-time claim consumption,
  and revocable instance credentials.
- [x] Managed Wrangler deploy ingestion, immutable R2 artifacts, deployment
  history, and leased deployment commands.
- [x] A connected `celld` can poll for a deployment, verify it, and publish it
  into the fleet bucket.
- [x] Runtime configuration is validated before the S3 client starts.
- [x] User-facing `--bucket` and `--endpoint` configuration.
- [x] Managed R2 bucket and credential provisioning implementation. A deployed
  provider-real gate verifies scoped S3 access, deliberately lost provision
  and cancellation responses, retry recovery, provider revocation, and
  terminal fencing against credential remint.
- [x] Provisioning operations serialized per installation so simultaneous
  claim polls cannot create credentials concurrently.
- [x] Multiple argument-free nodes from one managed installation enrollment.
- [x] Required black-box managed/standalone startup-mode matrix: standalone
  makes zero control-plane requests, and two cached managed nodes cold-start
  and serve from the bucket while CMCP returns errors. Full semantic parity
  across managed R2 and managed + BYO is release-gated in Milestone 4.
- [x] Per-fleet push/presence WebSocket implementation. Outage and load gates
  remain before broad rollout.
- [ ] Lazy authoritative node leases.
- [ ] Free-tier usage controls and paid managed-storage billing.
- [x] Landing-page Managed Control Plane benefits updated from the former
  “Cells Cloud” story to the actual self-hosted-compute, managed-convenience
  product.
- [ ] Keep the landing page synchronized with each release checkpoint.
  - [x] At checkpoint C, make the tested two-terminal demo the primary quick
    start.
  - [ ] At checkpoints E/F, publish only the free allowance and paid benefits
    that the product actually enforces.

## Milestone 1 — one runtime settings path

Create the normalized in-memory settings path used by both standalone and
managed installations. Standalone operation uses flags plus the standard
credential chain and does not persist a general celld configuration file.

### Work

- [x] Define one normalized runtime settings type containing:
  - bucket URL/name;
  - optional S3-compatible endpoint and region;
  - credential source;
  - script/deployment selector;
  - optional managed identity supplied by the enrollment layer;
  - no secret values in diagnostic output or debug formatting.
- [x] Implement:

  ```sh
  celld --no-control-plane --bucket s3://your-bucket --script your-worker
  celld --no-control-plane --bucket s3://your-bucket \
    --endpoint https://objects.example.com --script your-worker
  ```

- [x] Use the standard AWS credential chain for standalone credentials.
- [x] In managed zero-argument mode, bind the first free loopback port in a
  bounded range beginning at 8080 and retain that bound listener before any
  bucket, lease, replication, or CMCP side effect. Fail clearly when the range
  is exhausted.
- [x] Add explicit `--listen` and `--advertise` flags for production. An
  explicit listen conflict fails; it never silently selects another port.
- [x] Never infer that a loopback or private address observed by CMCP is
  reachable by peers on another machine. Presence stores and displays the
  address as advisory data with peer status `Not probed`; runtime routing reads
  owner addresses only from authoritative bucket leases. Diagnostics label
  loopback/private scope explicitly and require a direct signed challenge.
- [x] Use `--script NAME` as the explicit standalone deployment selector.
- [x] Retain existing environment variables as compatibility overrides with a
  documented precedence order.
- [x] Reject unknown arguments and incomplete standalone invocations.
- [x] Validate configuration and bucket access once before starting deploy,
  lease, replication, alarm, or serving tasks.
- [x] Do not save standalone flags automatically. Repeated standalone starts
  remain explicit and reproducible from their invocation/service definition.
- [x] Add a diagnostic command that checks bucket access, listen binding,
  advertised-address validity, and direct signed peer reachability without
  changing ownership. `celld diagnose` uses an existing managed enrollment, or
  the normal `--no-control-plane --bucket ...` flags, without requiring a
  deployment selector. Repeated `--peer NODE_ID` probes read the live node
  lease, connect directly to its advertised address, and verify a fresh
  Ed25519 challenge against the public key in that lease. The process matrix
  covers managed and standalone diagnostics, zero managed control requests,
  and byte-identical cell ownership before and after the probe.

### Exit gate

- A fresh machine can start and serve a deployed Worker with celld.dev blocked
  at the network layer.
- Missing bucket, credentials, endpoint, or deployment produces one specific
  error and no retry loop.
- CLI parsing, precedence, conflict handling, and redaction have unit tests.
- A single node behind NAT can enroll and serve local/LAN requests without an
  inbound CMCP connection.

### Signed-peer diagnostic gate record

Public `cells` commit `13c511a` passed the 2026-07-24 gate. The fixed host used
Deno 2.9.4 and Bun 1.3.14 anchors of 152.4k and 123.6k RPS. Results below are
the median of interleaved baseline/candidate runs against public parent
`a1695d2`; hello and large JSON use 30-second samples, and the other paths use
15-second samples with 20 connections.

| path | parent → candidate RPS | candidate / Deno · Bun | p50 · p99 · max | idle · peak RSS | bucket ops during load |
| --- | --- | --- | --- | --- | --- |
| hello | 56.0k → 57.0k (+1.8%) | 37.4% · 46.1% | 0.311 · 1.04 · 9.03 ms | 38.6 · 59.7 MB | 0 |
| direct Durable Object | 32.2k → 32.8k (+1.6%) | 21.5% · 26.5% | 0.518 · 1.71 · 8.90 ms | 43.2 · 62.6 MB | 0 |
| small JSON | 20.0k → 21.3k (+6.8%) | 14.0% · 17.2% | 0.819 · 2.23 · 18.67 ms | 52.1 · 64.3 MB | 0 |
| large JSON | 3.57k → 3.59k (+0.6%) | 2.36% · 2.91% | 5.08 · 9.65 · 40.81 ms | 55.6 · 67.0 MB | 0 |

The node-lease payload gained one public key but no new operation or cadence.
The private matrix still proves zero lazy-idle node-lease writes, acquisition
before the first active request is served, and no renewal after final-cell
hibernation. The exact commit also passed public workspace tests and strict
Clippy, 202 private runtime tests (two explicitly ignored), the three-mode
process matrix, and 300,000 simulator schedules with zero violations.

Feature state: the command runs only when an operator invokes `celld diagnose`;
its probe neither supplies routing hints nor changes lease or ownership state.
Rollback is a revert of `13c511a`. Older readers ignore the added lease field,
and an older node simply cannot satisfy a signed diagnostic until upgraded.

## Milestone 2 — managed provisioning vertical slice

Make browser enrollment produce a usable installation whose processes can
become independent runtime nodes.

### Work

- [x] Add CMCP records for managed storage placement, bucket lifecycle,
  installation/credential identity, provisioning attempts, and audit events.
- [x] Build an isolated provisioner with no public route and the minimum
  Cloudflare account authority needed to:
  - create one opaque R2 bucket per fleet;
  - create a long-lived object-read/write credential scoped to that bucket and
    enrolled installation;
  - revoke and rotate that credential.
- [x] Make fleet creation and provisioning idempotent across browser retries,
  Worker retries, and partial Cloudflare API failures.
- [x] Extend claim approval so it waits for or starts provisioning. Browser
  approval starts the deterministic provisioner operation; agent polling
  safely retries it after a Worker or browser failure.
- [x] Replace the dashboard's ambiguous instance presentation with the durable
  installation concept while preserving a safe migration for current rows.
- [x] Show provisioning as explicit browser states:
  - fleet selected/created;
  - R2 bucket provisioned;
  - installation enrolled;
  - waiting for `celld`;
  - one or more nodes connected.
- [x] If two processes share the first claim, transition from one installation
  approval to two connected nodes without a second approval.
- [x] Extend claim consumption to return the full installation payload:
  - fleet and environment identity;
  - bucket and endpoint;
  - the newly created installation bucket credential exactly once;
  - the CMCP installation credential.
  - [x] The local process matrix exercises a provisioning-pending poll followed
    by the complete payload, verifies every saved identity/storage field,
    requires one post-save handoff acknowledgement, and proves a repeated
    `celld connect` makes no claim or poll request.
  - [x] The deployed provider-real matrix deliberately returns `504` only
    after the isolated provisioner has completed a real Cloudflare operation.
    A repeated provision returns the same staged credential without another
    token, the credential lists its scoped R2 bucket, and an independently
    lost cancellation response recovers idempotently. Provider access is then
    denied, while delayed provision and acknowledgement attempts remain fenced
    by a secret-free cancellation tombstone.
- [x] Make one-time credential delivery retry-safe: the isolated operation
  object stages one handoff, repeated polls receive the identical credential,
  and `celld` acknowledges only after its atomic local save. D1 atomically
  races first delivery against cleanup: an abandoned handoff is revoked only
  when delivery never began. Once delivery starts, a timer cannot distinguish
  a lost response from a durable local save and therefore never revokes it.
- [x] Define a versioned managed installation record containing fleet,
  environment, installation ID, control URL, bucket endpoint, and scoped
  credentials.
- [x] Write the installation record atomically with owner-only permissions and
  secrets excluded from logs and diagnostics.
- [x] Serialize only enrollment and credential rotation with a local lock.
  Runtime processes share the completed installation record concurrently.
- [x] If multiple processes start before first approval, create one claim,
  display the same URL, and let every waiter continue after enrollment.
- [x] Generate a cryptographically random node-session ID for each process;
  never use PID, port, or installation ID as the bucket lease identity.
- [x] Derive a distinct local runtime directory for each node session and
  retain crash leftovers safely until the recovery/cleanup policy permits
  removal.
- [x] Authenticate each CMCP presence connection with the installation
  credential plus its distinct node-session ID.
- [x] Enroll another physical machine as a new installation with its own
  bucket-scoped credential.
- [x] Treat the current `cloud.json` as an implementation detail to migrate
  into the managed-installation schema, not as the beginning of a general
  config language.
- [x] Never store the returned R2 secret in normal D1 application state or
  logs.
- [x] Add explicit rotation, revocation, disconnect, and abandoned-provision
  cleanup paths. Rotation retains the old credential through atomic local save
  and provider finalization; dashboard and agent revocation are idempotent;
  `celld disconnect --yes` revokes before archiving the local record; scheduled
  cleanup cancels only initial or rotation handoffs D1 proves were never
  delivered.
- [x] Initially restrict provisioning to an operator allowlist. Production
  fails closed when the allowlist secret is absent; local development may use
  `*`.
- [x] Rewrite the landing-page managed-product section and remove the former
  “Cells Cloud” framing. It must explain:
  - the runtime and customer traffic remain on the user's machines/network;
  - argument-free `celld` uses the Managed Control Plane by default;
  - browser approval provisions the bucket and enables the two-command local
    cluster demo;
  - CMCP is off the serving and correctness path;
  - `--no-control-plane` and BYO bucket remain complete escape paths.
- [x] Clearly label shipped, beta, and planned benefits. Do not advertise
  automatic R2 provisioning, presence, or outage guarantees as shipped until
  their corresponding gates pass.
- [x] At checkpoint C, promote the tested two-terminal flow to the landing-page
  primary demo. It shows installation, bare `celld` in two terminals, one
  browser approval, shared-fleet operation, and lease-bounded failover.
- [ ] At checkpoints E and F, replace private-beta copy with the actual free
  allowance and paid benefits; do not pre-announce limits or pricing that the
  product does not yet enforce.

### Exit gate

A clean end-to-end test performs:

```text
install → celld → open link → sign in → create fleet and bucket
→ receive credential → deploy hello Worker → serve request
```

Repeating any browser or API step does not create a second fleet bucket or
leak another live credential.

The one-machine home demo is the required vertical slice: run bare `celld` in
two terminals. Both join the enrolled fleet, print distinct loopback addresses,
and appear as distinct nodes. A request through the non-owner proxies to the
owner; after the owner is killed and its lease expires, the survivor restores
and serves the committed state.

The landing-page demo and Managed Control Plane claims match this exact tested
flow.

Checkpoint C is covered by a black-box two-process test. With a saved managed
enrollment, it starts both `celld` processes without arguments, verifies that
the second process proxies to the first without moving ownership, kills the
owner, and verifies that the survivor returns `owner_unreachable` while the
old lease is live. Only after lease expiry may the survivor advance the epoch,
restore the committed SQLite state, and continue the counter from `2` to `3`.
The same release gate separately proves managed cold start while CMCP is
unavailable and both immediate same-host and settled remote crash recovery.

## Milestone 3 — managed operation without CMCP

Establish the availability boundary before adding more managed behavior.

### Work

- [x] On subsequent starts, load the managed installation record and create a
  unique node session before attempting any CMCP request.
- [x] Load the current deployment directly from the bucket.
- [x] Start the managed command channel in the background with bounded,
  jittered reconnects.
- [x] Ensure CMCP connection failures are concise status events, not noisy
  per-attempt warnings.
- [x] Define user-visible states for:
  - managed and connected;
  - managed but control plane unavailable;
  - bucket unavailable;
  - credential revoked.
  `celld` emits the transition-only `managed_runtime_state` event with the
  stable values `connected`, `control_plane_unavailable`,
  `bucket_unavailable`, and `credential_revoked`. The process matrix requires
  all four. A rejected control credential is visible but does not stop a node
  whose bucket credential remains valid; an unavailable bucket or rejected
  storage credential fails startup with its specific state and error.
- [x] Ensure loss of CMCP presence renders “serving status unknown,” never
  “fleet down.” A dashboard reconstruction after an outage must not invent a
  fleet outage for the missing interval.
- [x] Document backup, export, rotation, and recovery of the local
  configuration. The documentation distinguishes the secret-bearing
  installation record from bucket data. Managed-R2 read-only object export is
  now implemented separately; live BYO migration remains unshipped.

### Exit gate

- A running managed fleet continues serving, storing, firing alarms, and
  renewing authoritative leases while all celld.dev routes are blocked.
- A stopped managed node cold-starts and serves from its installation record
  while all celld.dev routes are blocked.
- The same bucket outage causes the same fencing behavior in managed and
  standalone modes.

The process gate now exercises both directions of this boundary. A cold
managed node starts while every control request returns `503`. Separately, a
connected node completes its authenticated presence handshake, then loses the
socket while every reconnect returns `503`; it must still commit the next
SQLite Durable Object write, fire an alarm, echo a WebSocket, and renew its
authoritative bucket lease. Its logs transition from `connected` to
`control_plane_unavailable` without a serving interruption. The shared
three-mode active-owner failure gate separately proves that the same bucket
lease outage self-fences standalone, managed-online, and managed-offline
processes with exit code 3.

This is the first milestone suitable for a small managed-storage alpha.

## Milestone 4 — dual-path continuous verification

Turn the architectural boundary into an executable contract.

### Work

- [x] Parameterize the runtime integration suite over:
  - standalone/BYO bucket;
  - CMCP-provisioned bucket with CMCP reachable;
  - CMCP-provisioned bucket with CMCP blocked.
  - [x] One shared process-level Worker/bucket fixture now starts and serves
    through all three configuration modes. Managed-online must complete a real
    advisory WebSocket handshake; managed-offline must attempt CMCP yet serve
    the identical Worker directly from the bucket. The deeper semantic suites
    below still need the same parameterization.
  - [x] That shared fixture now also dispatches a SQLite-backed Durable Object
    in every mode, requires one new authoritative ownership record, and
    observes the persisted counter sequence `1, 2` across two requests. It
    then arms an alarm in that object and requires the handler's committed
    storage update, then completes a regular Durable Object WebSocket echo in
    every mode. This closes configuration-path drift for namespace dispatch,
    acquisition, in-process storage, the resident alarm path, and basic socket
    transport; replication, restart, fencing faults, hibernation, and the full
    semantic suites remain below.
  - [x] The same three-mode fixture now kills each real `celld` process with
    `SIGKILL`, waits for the old authoritative node lease to expire, starts a
    different node-session identity with a fresh epoch directory, restores the
    highest available prior epoch, and requires an acknowledged counter value
    of `3` to advance to `4` after restart, the committed alarm update to
    remain `1`, the ownership-object count to remain stable, and a new
    WebSocket echo to succeed. A private
    SQLite-backup-based Litestream double replicates through the same mock-S3
    API; its build and strict Clippy are release-gated. The runtime also holds
    an exclusive lock in each node directory. After takeover advances the
    ownership epoch, it may copy the newest lower SQLite epoch only from an
    unlocked sibling directory, using SQLite backup so committed WAL state is
    included. The matrix pauses remote replication, acknowledges one more
    write, kills immediately, and requires that write to reappear through this
    local crash path. It then lets value `4` reach the replica, kills again,
    discards the entire local runtime root, and requires a third node-session
    to restore from mock S3 and return `5`. This proves same-host
    process-kill recovery plus settled host-loss recovery, not machine-loss
    RPO zero.
  - [x] With experimental lazy leases enabled, an active owner now loses
    authoritative node-lease renewal in standalone, managed-online, and
    managed-offline modes. Every real process self-fences with exit code `3`;
    CMCP connectivity cannot preserve authority or change the failure result.
    Trusted gate `30144835575` passed private commit `69a9d39` against exact
    public commit `7edebe5`.
  - [x] The private Workerd-derived JavaScript storage fixture now has a
    process-only RPC driver and runs through real `celld` in all three modes.
    It checks atomic batch rollback, ordered async and synchronous KV ranges,
    the complete actor-KV surface, reserved SQL names, SQL cursor bindings and
    row forms, structured-clone values, alarm transaction rollback/commit,
    Durable Object IDs and cross-object stubs, and the
    `blockConcurrencyWhile()` depth boundary. Each mode uses a distinct actor
    identity except for the deliberately stable named-stub target; the matrix
    waits for the prior authoritative lease to expire instead of allowing a
    configuration change to steal that target. Trusted run
    [30146960575](https://github.com/denoland/celld.dev/actions/runs/30146960575)
    passed private commit `f75c2e6` against exact public commit `787a973`.
- [x] Run the same ownership, fencing, alarms, replication, crash recovery,
  WebSocket, and Workerd-derived compatibility suites against both storage
  origins.
  - [x] Parameterize the complete real-process parity layer over managed R2
    and managed + BYO. Each origin now runs the same SQLite Durable Object
    ownership, resident alarm, regular WebSocket, immediate local-crash
    restore, settled bucket restore, live-CMCP-loss, authoritative
    lease-self-fencing, streaming/cancellation, hibernatable WebSocket, actor
    reset, SQL, ID/stub, and Workerd-derived compatibility assertions. The
    object-service double also inspects SigV4 credential IDs: managed R2 must
    use the delivered installation key and must not use the standard chain;
    managed + BYO must do the inverse. The focused and complete local gates
    pass. Restart chains use one explicit stable listener so the harness cannot
    confuse a newly bound process with a recently exiting auto-port process;
    zero-argument port selection retains its separate process tests. This
    Trusted run
    [30155889900](https://github.com/denoland/celld.dev/actions/runs/30155889900)
    passed private commit `1f35d91` against exact public runtime `de075e8`.
  - [x] Add the CMCP + BYO enrollment and cached-offline-start vertical slice.
    `celld --bucket` keeps CMCP enabled but uses the standard AWS credential
    chain; the claim contains only bucket/endpoint/region. The private API
    never calls the provisioner or returns storage secrets, and a real process
    serves the same Worker after a bare restart with CMCP unavailable. Target
    and origin changes fail explicitly. Managed-R2 metering, export,
    suspension, containment, and provider credential controls reject BYO
    fleets. Migration `0016`, Worker version
    `c23c2c12-2b1b-4b35-8b90-3e7532c9e1e7`, and public runtime
    `de075e8` are deployed. Trusted run
    [30154518722](https://github.com/denoland/celld.dev/actions/runs/30154518722)
    passed and advanced `edge` to that exact runtime. See
    [[cmcp-byo-storage]]. Full semantic parameterization remains open.
  - [x] Basic acquisition, one committed alarm-handler update, and a regular
    Durable Object WebSocket echo now run in the shared three-mode process
    fixture. This is a vertical slice, not a substitute for parameterizing the
    complete ownership/alarm/WebSocket suites.
  - [x] Settled process-crash recovery now runs in all three modes through the
    same replicated SQLite restore path and a different post-crash
    node-session identity. An immediate post-acknowledgement kill with remote
    replication paused also runs through the locked local-crash path. A second
    takeover from a new local root proves settled bucket restore in all three
    modes. The pinned real-Litestream candidate below remains release-gated.
  - [x] A representative Workerd-derived storage/SQL/ID/stub/concurrency
    semantic layer now runs through each process configuration and its
    bucket-backed ownership path. The complete direct private corpus still
    runs once per public SHA. Alarm scheduling/deletion, regular and
    hibernatable WebSockets, request/response cancellation, streaming SQL
    ingestion, and actor-reset failure cases are also promoted below. The
    test-hook-only critical SQLite exhaustion cases, corrupt-wire seeding, and
    full Web-platform suites remain direct-harness tests, so this parent
    remains open.
  - [x] Actor failure and recovery semantics now run through real `celld` in
    standalone, managed-online, and managed-offline modes. The shared fixture
    proves a failed `blockConcurrencyWhile()` poisons only the in-memory actor,
    committed state survives the reset, `ctx.abort()` and `process.exit()` are
    uncatchable, unflushed writes and `finally` effects are discarded, a
    failed constructor retries with a fresh object, and abort/exit poison only
    the observing stub until `namespace.get()` creates a replacement. SQL
    CHECK/deferred-foreign-key failures are transactional in every mode. The
    same bounded suite passes with inline dispatch enabled and with
    `CELLS_NO_INLINE=1`. Critical `SQLITE_FULL` injection stays in the direct
    private corpus because its `setMaxPageCountForTest` hook is intentionally
    absent from the production process. Trusted run
    [30151069382](https://github.com/denoland/celld.dev/actions/runs/30151069382)
    passed private commit `98f28de` against exact public commit `8db972e`.
- [x] Gate the pinned production Litestream binary against deterministic
  object-service failures.
  - [x] The release gate builds Litestream `v0.5.15` from exact commit
    `4e3f0c0f98a8808788c721b3637b41e7f9ce4a9c`, verifies the embedded version,
    and runs it with real `celld` and SQLite Durable Object state against a
    controlled S3-compatible service. Two injected `503` uploads must retry
    before a disk-empty successor restores and advances the counter.
  - [x] Publish that same pin beside `celld` on all four supported platforms;
    bind the pin to the public runtime commit and make sibling discovery
    independent of `PATH`. Trusted run
    [30160738663](https://github.com/denoland/celld.dev/actions/runs/30160738663)
    passed hidden conformance and all four native runtime-pair builds for
    public `1297ff076472da331673b10db45f50e37163e3ac`. The publisher uploaded
    the schema-2 manifest, eight immutable artifacts, and checksums and advanced
    `edge` before GitHub incorrectly labeled the completed cleanup canceled.
    Independent HTTPS verification found all eight manifest entries and both
    macOS ARM artifacts. Stable was advanced to the same immutable SHA.
  - [x] A provider-completed upload held past `celld` `SIGKILL` lands only in
    the dead epoch. A fresh owner advances the epoch and persists different
    state; a third disk-empty node must restore the newer epoch, proving that
    the late stale upload cannot override it.
  - [x] An object service that stores half an LTX body but returns success
    produces a non-empty corrupt replica. A disk-empty successor must return
    HTTP 500 during activation, never manufacture empty state.
  - [x] Process lifecycle is explicit. Linux launches Litestream directly with
    `PR_SET_PDEATHSIG`, closing the fork race and adding no helper process.
    macOS uses a keepalive-pipe supervisor because it has no equivalent kernel
    primitive; its measured physical footprint is 3.7 MiB (9.8 MiB raw RSS,
    mostly shared file-backed pages). Both paths kill a deliberately stubborn
    replicator after `celld` `SIGKILL`. A 250 ms node-level health poll
    self-fences with exit code 3 if the replicator later exits; it adds no
    request-path operation, per-cell task, or bucket request.
  - [x] Push the integrated public/private candidates and pass the complete
    trusted Ubuntu gate. That gate must prove the Linux direct-parent
    relationship, reaping, sidecar-death self-fence, all runtime modes, the
    real-binary fault matrix, private compatibility, and simulation before
    this parent item closes. Trusted run
    [30146614842](https://github.com/denoland/celld.dev/actions/runs/30146614842)
    passed private commit `99bbc04` against exact public commit `787a973`,
    built all four release targets, published the immutable artifacts, and
    advanced `edge` to the tested public SHA.
- [x] Add packet-level assertions that `--no-control-plane` never contacts
  celld.dev.
- [x] Test a routable two-node VPC/mesh path and an unreachable-NAT path. An
  unreachable live owner must return a typed routing failure, never trigger
  ownership acquisition or theft. The process gate activates a cell on one
  explicitly advertised loopback node, proves a second node can proxy to it,
  kills the owner while its authoritative lease remains live, and requires
  repeated peer calls—including a fresh bucket resolution—to return
  `DurableObjectRoutingError` without changing the ownership record.
- [x] Add fresh enrollment, warm start, cold-offline start, expired claim,
  partial provisioning, simultaneous first starts, repeated local nodes,
  second-machine enrollment, credential rotation, and revoked-credential
  cases.
  - [x] Fresh process enrollment now covers a provisioning-pending response,
    complete credential delivery and acknowledgement, network-free reuse of
    the saved installation, and a distinct HTTP 410 expired-claim failure that
    leaves no installation/storage credential. The pending response is the
    partial-provisioning case: the process retains the claim and polls it to a
    complete payload rather than saving incomplete credentials.
  - [x] Cached cold-offline start and two repeated local node processes.
  - [x] A warm managed restart now reuses the same saved installation and
    local runtime root without touching enrollment endpoints. Both processes
    load the deployment from the bucket and connect advisory presence, while
    the restarted process publishes a fresh node-session identity.
  - [x] Two simultaneous first-start `celld connect` processes sharing one
    installation directory now create and poll exactly one claim, display the
    same approval URL, receive one credential handoff, and converge on one
    atomically saved installation record.
  - [x] Two independent machine directories now enroll as distinct
    installations with distinct CMCP and bucket credentials while receiving
    the same fleet and environment identity. Each credential handoff is
    acknowledged by only its own installation token.
  - [x] Process-level two-phase credential rotation, explicit disconnect, and
    revoked-credential failure. The gate verifies the on-disk replacement,
    provider acknowledgement, revoke-before-archive sequence, and that a
    rejected refresh preserves the local recovery record.
- [x] Model managed presence as delayed, missing, duplicated, and incorrect in
  the private deterministic simulator.
- [x] Assert that no presence input can change ownership or fencing outcomes.
  Every seed runs with and without adversarial presence using an independent
  RNG and compares the complete authority fingerprint.
- [x] Make these tests required in the private trusted-main release gate.
  `.github/workflows/release-edge.yml` checks out the exact public `main` SHA
  beside the private corpus and runs `deno task test:private`; that task
  includes private conformance, strict private Clippy, the process-level mode
  matrix, and the deterministic simulator before any platform build can run.
  A manual `force_gate` validates private-only CMCP/test changes even when the
  selected public SHA is already the current edge release; unchanged platform
  artifacts are not rebuilt or republished.

### Same-host crash recovery release gate

Public `cells` commit `7edebe5` passed the 2026-07-24 gate against
`a94b2ee`. Every runtime directory now holds an exclusive process lock. After
the old node lease expires and cell ownership advances, activation considers
lower local epochs only from unlocked sibling directories. It uses SQLite
backup rather than copying files, so committed WAL state is included. A local
epoch is preferred only when it is at least as new as the latest replicated
epoch; an unreadable sole local source fails activation. R2 listing and
pagination errors also fail activation instead of being treated as an empty
cell.

The process matrix pauses its SQLite-consistent Litestream double, waits until
the pause is observed, acknowledges counter value `3`, and immediately sends
`SIGKILL`. After the old one-second authoritative lease expires, a different
node-session and fresh epoch must log local crash recovery, return `4`, retain
the committed alarm update, preserve the ownership-object count, and serve a
fresh WebSocket. The sequence passes in standalone, managed-online, and
managed-offline modes. A lock regression test proves a live sibling directory
is ignored, and a SQLite test proves backup includes committed WAL state.

Each recovered process then runs long enough to replicate counter value `4`
and is killed. Its successor uses a completely separate temporary root, so no
local epoch exists; after lease expiry it must log replicated restore and
return `5`. This settled host-loss phase also passes in all three modes. The
release-gated implementation injects delayed, truncated, and failed uploads
against pinned Litestream `v0.5.15` and a controlled S3-compatible object
service. It also fences an unexpected post-start replicator exit and prevents
orphaned replicators after `celld` `SIGKILL`.

The fixed host used the same Deno 2.9.4 and Bun 1.3.14 session anchors of
142.6k and 142.5k RPS. Hello is a four-sample interleaved median; other rows
are reverse-order pairs. Hello, direct DO, and large JSON use 30-second
samples; small JSON uses 15-second samples.

| path | parent → candidate RPS | candidate / Deno · Bun | candidate p50 · p99 · max | idle · peak RSS | bucket ops during load |
| --- | --- | --- | --- | --- | --- |
| hello | 56.6k → 55.7k (−1.6%) | 39.1% · 39.1% | 0.316 · 1.08 · 18.86 ms | 38.4 · 58.6 MB | 0 |
| direct Durable Object | 33.4k → 33.9k (+1.3%) | 23.8% · 23.8% | 0.485 · 1.70 · 29.75 ms | 43.3 · 62.9 MB | 0 |
| small JSON | 20.0k → 21.0k (+5.0%) | 14.8% · 14.8% | 0.816 · 2.38 · 14.66 ms | 50.0 · 64.3 MB | 0 |
| large JSON | 3.58k → 3.74k (+4.4%) | 2.62% · 2.62% | 5.00 · 8.38 · 24.18 ms | 55.2 · 65.6 MB | 0 |

The exact candidate passed 42 public tests (one explicitly ignored), strict
workspace Clippy, 206 private runtime tests (two explicitly ignored), all 42
CMCP tests, the expanded process matrix, and 300,000 deterministic simulator
schedules with zero violations. Recovery is an activation-only path and adds
no request task, channel, allocation, or bucket operation.

Feature state: this closes same-host process-kill loss after authoritative
takeover. It does not claim zero RPO after host or disk loss; that boundary
remains the latest completed Litestream replication, whose settled restore is
now exercised in every runtime mode. Rollback is a revert of `7edebe5`;
existing lock files and crash directories are inert to older binaries, which
continue using replicated restore only.

### Production Litestream fault release gate

Trusted run
[30146614842](https://github.com/denoland/celld.dev/actions/runs/30146614842)
passed private commit `99bbc04` against exact public commit `787a973`. The
Ubuntu job built the exact pinned Litestream source and passed 56 ordinary
plus 21 privileged Worker tests, installer and immutable-publisher matrices,
46 public workspace tests with one known ignore, 210 private runtime tests
with two known ignores, the CMCP/standalone process matrix, the real
Litestream replication fault matrix, and four lazy-corpus unit tests.

The deterministic smoke run executed 300,000 ownership schedules, 300,000
lazy decision snapshots, and 300,000 lazy lifecycle transitions with zero
violations. Because the trusted process runner is Linux, the lifecycle matrix
also proved that Litestream's direct parent is `celld`, the kernel
parent-death fence reaps a deliberately stubborn child after `SIGKILL`, and
an unexpected later sidecar exit self-fences the node with code `3`. The
real-binary matrix proved retry after transient upload rejection, isolation of
a provider-completed upload from a dead epoch, and fail-closed restore from a
truncated acknowledged LTX object.

All four release builds passed, the immutable R2 artifacts were published,
and the public `edge` channel resolved to
`787a973f7b828747cb7d2f30ec7e8b415b030439`. Linux adds no helper process.
macOS retains the measured 3.7 MiB physical-footprint supervisor because the
platform has no parent-death primitive. The 250 ms health poll is one
node-level task and adds no request-path, per-cell, or bucket work. The fixed
benchmark host was not reused for this change because its filesystem was at
99% capacity; this record therefore makes no new throughput claim. Rollback
is a public revert of `787a973` and promotion of the prior immutable edge
artifact `7edebe5`; the prior runtime can read the same SQLite and LTX state.

### Exit gate

No release can advance to `stable` unless standalone, managed-R2 online and
offline, and managed + BYO online and offline paths pass their shared behavior
and failure matrix.

## Milestone 5 — per-fleet deployment push and presence

Replace polling with a cheaper, faster advisory channel only after offline
operation is proven.

### Work

- [x] Add one hibernating Durable Object per fleet, never one global DO.
- [x] Add ephemeral node sessions beneath their durable installation in the
  per-fleet presence DO; avoid a D1 write per ping.
- [x] Replace two-second deployment polling with a WebSocket carrying:
  - a new-deployment notification;
  - deployment completion acknowledgement;
  - advisory instance presence and advertised addresses.
- [x] Keep durable deployment commands in D1/R2 so a DO restart or lost
  notification cannot lose a deployment.
- [x] Make reconnects bounded and jittered.
- [x] Label console presence as advisory and distinguish it from authoritative
  bucket-lease health.
- [x] Distinguish “connected outbound to CMCP” from “directly reachable by
  fleet peers”; do not infer the latter from the former.
- [x] Build the Overview and Nodes screens with separate CMCP-connection,
  direct-peer-reachability, reported-serving, and bucket-authority fields.
- [x] Add an advisory activity stream for acquire, proxy, disconnect, lease
  expiry, restore, and epoch observations; no dashboard action or missing event
  may drive the ownership state machine. `celld` increments fixed cumulative
  atomics only on successful activation/takeover/restore and cross-node proxy
  paths; the existing per-process fleet socket samples them with its normal
  heartbeat. The per-fleet presence DO turns monotonic deltas into a bounded
  in-memory advisory stream, deduplicates replayed or reordered reports, adds
  socket disconnect observations, and exposes the current stream on Overview.
  It has no command path back to routing, leases, epochs, or storage.
- [x] Add an Installations screen with credential status and active node
  sessions.
- [x] Add installation rotation and revocation controls with explicit
  blast-radius confirmation. Both require the exact installation ID;
  revocation explains that all local processes sharing the installation lose
  access while other installations remain unaffected.
- [x] Fall back to the bucket for deployment discovery and routing information
  whenever push/presence is unavailable. Routing never consumes presence, and
  startup loads an existing deployment directly from the bucket.
- [x] Run presence in shadow mode first and compare its hints with bucket
  truth; never act on a disagreement. `CELLS_PRESENCE_SHADOW=on` makes the
  existing per-process presence heartbeat independently read that node's
  authoritative bucket lease and send the observation beside its advisory
  lease hint. The presence DO classifies agreement, disagreement, or an
  unavailable comparison, logs one bounded event per transition into
  disagreement, and shows the result on Nodes. It has no command path back to
  routing, ownership, lease renewal, or fencing. The switch is off by default;
  while enabled it adds one Class B bucket read per connected presence
  heartbeat and no request-path operation.
- [x] Verify that the fleet socket adds no ordinary local-request work and no
  task per cell or request. Activity uses one process-global bank of relaxed
  atomics, sampled by the one existing per-process socket task. Acquisition,
  restore, and successful remote proxy paths increment counters; resident
  local dispatch and stateless requests do not touch them. The fixed-host gate
  below found no material throughput, latency, RSS, or bucket-operation
  regression.

### Advisory activity release gate

Public `cells` commit `0201b84` passed the 2026-07-24 gate against parent
`db97a65`. A first implementation put an additional `Arc` in the hot runtime
context and measured about 6% lower direct-DO throughput; it was rejected.
The accepted implementation restores the hot context layout and records from
the already-exceptional ownership, restore, and remote-proxy functions.

The fixed host used same-session Deno 2.9.4 and Bun 1.3.14 anchors of 152.7k
and 143.1k RPS. Each row is the median of an interleaved, reverse-order pair;
hello and large JSON use 30-second samples, direct DO uses a separate
30-second reverse-order confirmation, and small JSON uses 15-second samples.

| path | parent → candidate RPS | candidate / Deno · Bun | candidate p50 · p99 · max | idle · peak RSS | bucket ops during load |
| --- | --- | --- | --- | --- | --- |
| hello | 56.9k → 56.3k (−1.2%) | 36.8% · 39.3% | 0.314 · 1.06 · 14.10 ms | 38.6 · 59.7 MB | 0 |
| direct Durable Object | 31.8k → 32.2k (+1.1%) | 21.0% · 22.5% | 0.520 · 1.78 · 24.10 ms | 42.9 · 62.7 MB | 0 |
| small JSON | 19.6k → 19.6k (−0.1%) | 12.8% · 13.7% | 0.854 · 2.56 · 12.10 ms | 49.4 · 63.7 MB | 0 |
| large JSON | 3.61k → 3.65k (+0.9%) | 2.39% · 2.55% | 5.04 · 9.32 · 44.23 ms | 55.6 · 67.1 MB | 0 |

The exact candidate also passed public workspace tests and strict Clippy, 203
private runtime tests (two explicitly ignored), the expanded three-mode
process matrix, and 300,000 deterministic simulator schedules with zero
violations. The process gate observes a real acquisition counter over the
managed WebSocket; presence tests prove cumulative replay/reorder
deduplication and dashboard tests require the advisory-only wording.

Feature state: activity cannot drive a runtime or bucket transition, and its
bounded current-window history may disappear with presence-DO memory. Rollback
is a revert of `0201b84`; older CMCP readers ignore the added JSON object, and
new CMCP readers default missing counters to zero.

### Presence shadow release gate

Public `cells` commit `a94b2ee` passed the 2026-07-24 gate against
`0201b84`. Shadowing is explicitly enabled with
`CELLS_PRESENCE_SHADOW=on`; absent that exact value, the heartbeat payload and
bucket-operation profile are unchanged. An enabled heartbeat performs one
independent GET of `nodes/<node-session>.json`. Missing, expired, and
unavailable records are observations, not failures, and the comparison is
performed only in the advisory presence DO.

Measurement rejected two layouts before accepting this one. Leaving all new
code in the ordinary layout correlated with 3.7% lower hello throughput.
Marking the entire presence session cold moved unrelated hot code and measured
2.3% lower direct-DO and 9.7% lower small-JSON throughput. The accepted layout
keeps the original presence session layout and puts only the off-by-default
bucket observation out of line.

The fixed host used same-session Deno 2.9.4 and Bun 1.3.14 anchors of 142.6k
and 142.5k RPS. Hello and large JSON are four-sample interleaved medians with
30-second samples; direct DO is a 30-second reverse-order pair and small JSON
is a 15-second reverse-order pair.

| path | parent → candidate RPS | candidate / Deno · Bun | candidate p50 · p99 · max | idle · peak RSS | bucket ops during load |
| --- | --- | --- | --- | --- | --- |
| hello | 56.3k → 57.8k (+2.8%) | 40.5% · 40.6% | 0.304 · 1.04 · 14.25 ms | 38.5 · 59.2 MB | 0 |
| direct Durable Object | 31.7k → 33.0k (+4.4%) | 23.2% · 23.2% | 0.496 · 1.74 · 24.78 ms | 43.3 · 63.1 MB | 0 |
| small JSON | 19.7k → 20.6k (+4.5%) | 14.5% · 14.5% | 0.836 · 2.37 · 20.90 ms | 47.3 · 64.1 MB | 0 |
| large JSON | 3.64k → 3.67k (+0.7%) | 2.57% · 2.58% | 5.00 · 8.57 · 26.94 ms | 55.3 · 66.8 MB | 0 |

The exact candidate passed public workspace tests and strict Clippy, 203
private runtime tests (two explicitly ignored), all 42 CMCP tests, the
three-mode real-process matrix, and 300,000 deterministic simulator schedules
with zero violations. The process test enables shadowing, observes a real
bucket lease through the managed WebSocket, and matches its node identity,
advertised address, and live expiry. The presence test injects a disagreement
twice and proves that lease/activity ownership hints do not change and only
one advisory warning/event is emitted.

Feature state: shadowing is a canary diagnostic, not an alternate source of
truth. The Nodes screen says when it is off, agrees, disagrees, or cannot read
the bucket. Rollback is removal of `CELLS_PRESENCE_SHADOW=on` with no process
restart dependency beyond the operator's normal configuration rollout; code
rollback is a revert of `a94b2ee`. Older CMCP readers ignore the added JSON
field, and newer readers treat its absence as shadowing off.

### Exit gate

- Destroying or disabling every presence DO pauses push and makes the console
  stale, but cannot interrupt serving, storage, alarms, restart, ownership, or
  failover.
- Lost and duplicate deployment notifications converge on the same bucket
  deployment pointer.

## Milestone 6 — lazy authoritative leases

Remove open-ended idle R2 write cost without moving safety into CMCP.

### Work

- [x] Refactor the node lease into an explicit lifecycle manager.
- [x] Acquire the lease before the node may own or serve its first cell.
- [x] Reference-count or otherwise track locally owned cells.
- [x] Release the lease after the final cell is durably hibernated/released and
  the configured linger expires.
- [x] Default managed lazy mode to zero ownership linger. The black-box test
  omits `CELLS_LEASE_LINGER_MS` and proves the managed default releases after
  durable hibernation, then performs no periodic node-lease reads or writes.
  Standalone lazy mode retains a one-TTL default linger, and operators may
  override either mode explicitly. This chooses the future free-tier policy
  without enabling lazy mode by default before its canary/soak gates pass.
- [x] Ensure alarms, WebSockets, in-flight requests, restore, and replication
  prevent premature release in the implementation. Eviction uses an atomic
  closing/activity gate; lazy mode pins host-held WebSockets; restore precedes registry
  insertion; and the lease reference is released only after successful durable
  hibernation. The black-box process matrix now holds an in-flight request, a
  pending alarm, and a host-held hibernatable WebSocket across multiple renewal
  intervals and proves each keeps the lease live. It also proves persisted
  SQLite state survives release/reacquisition through the replicated restore
  path. A seeded lifecycle model now exercises pending and committed
  activations, aborts, hibernation, acquisition failure, renewal success,
  renewal error, lease takeover, release, restart, and self-fencing. It is a
  model rather than the real process, so multi-node lazy soak remains open.
  (2026-07-25: alarm-bearing cells no longer pin — they hibernate behind
  durable wake entries with replica-verified fail-closed eviction and wake
  via heap/boot-scan/waker, on by default, [[alarms]]. The matrix's
  pending-alarm-keeps-lease case now applies only within the stay-resident
  threshold.)- [x] Instrument each node's active lease time plus node-lease Class A writes
  and Class B reads, report them over the existing advisory fleet socket, and
  expose them on Nodes without adding request-path telemetry.
- [x] Aggregate and persist the per-node lease measurements into a
  replay-safe per-fleet operational series. The per-fleet presence DO writes
  five-minute cumulative samples keyed by fleet, node session, and window.
  Monotonic `MAX` upserts make duplicate/restarted flushes replay-safe; normal
  pings add no D1 write, while a final disconnect flush limits tail loss. The
  series is advisory and cannot affect leases or ownership.
- [x] Ship the lifecycle manager behind an off-by-default switch; first record
  proposed acquire/release decisions in shadow mode while the existing lease
  remains continuously held. `CELLS_LAZY_NODE_LEASE=shadow` observes and
  `CELLS_LAZY_NODE_LEASE=on` enables the experimental lazy path. The black-box
  matrix now proves shadow mode keeps renewing while idle, emits one release
  proposal per active lifecycle, resets that proposal after activation, and
  never emits or executes an authoritative release.
- [ ] Add every shadow disagreement to the simulator corpus before enabling
  lazy release.
  - [x] Commit a versioned private decision corpus and replay it in the release
    gate. The initial ten cases include the real-process shadow transitions,
    activation-before-authority, linger, renewal, inactive expiry, release,
    and fencing. Each smoke run also checks 300,000 seeded decision snapshots
    and 300,000 seeded lifecycle transitions.
  - [x] Capture each real-process shadow release observation as the exact
    simulator snapshot/expected pair. `celld` replays a bounded eight-decision
    sequence over authenticated advisory presence; CMCP idempotently stores it
    by fleet/node/sequence, exposes pending observations to exact-allowlisted
    operators, and permits replay-safe audited completion only after the
    operator names an already committed corpus case. Buffer overflow becomes a
    separate visible gap that can be cleared only by recording a distinct
    replacement session; a later overflow reopens it. D1 or CMCP failure cannot
    affect authority or serving. See
    [[lazy-lease-shadow-triage]]. The fixed-host gate rejected the first field
    layout after a 6.8% direct-DO median regression despite the telemetry being
    logically cold. Keeping the advisory buffer after all authoritative lease
    fields preserved their existing offsets; the accepted binary measured
    +4.9% hello, -1.6% direct DO, +0.1% small JSON, and -0.5% large JSON with
    matched latency/RSS and zero bucket operations during load. Trusted run
    [30152542135](https://github.com/denoland/celld.dev/actions/runs/30152542135)
    passed private `cb47c7b` against exact public `c2f051f`, built all four
    native artifacts, and advanced `edge` to the exact public SHA.
  - [ ] Feed every new canary disagreement into that corpus automatically or
    through the required triage step, then complete the documented seven-day
    bounded shadow soak. The intake and required workflow are implemented; no
    real canary soak has yet been claimed. Until it completes, keep lazy
    release experimental and off by default.

### Exit gate

- An enrolled `celld` with no owned cells produces no periodic authoritative
  lease writes.
- First activation cannot serve before lease acquisition.
- Last-cell release stops renewal without creating overlapping owners under
  crash, partition, delayed replication, or alarm races (alarm wake now
  exists to exercise this gate — [[alarms]]; the p0f corpus covers the
  hibernate/wake/waker schedules).
- The deterministic simulator preserves the one-writer invariant.
- Request-path throughput, latency, and RSS remain inside the accepted
  baseline, and idle-node Class A operations fall as predicted.

The black-box private matrix now proves the first activation boundary and idle
operation shape with `CELLS_LAZY_NODE_LEASE=on`: zero node-lease writes before
the first cell request, zero node-lease reads as well as writes while idle, at
least one acquisition write before that request is served, and no further
lease reads or writes after the final cell hibernates. The test deliberately
omits the linger override, proving the managed zero-linger default. A failed
lease acquisition returns HTTP 500 without creating cell ownership; restoring
the lease store permits a later activation. Stateful release/reacquisition
advances the cell from `1` to `2`, proving the new epoch restores the replicated
SQLite state. In-flight request, pending-alarm, and hibernatable-WebSocket
cases continue renewing until their pin is gone. Once idle and released, lease
storage failure does not stop stateless serving; while a cell is owned, the
same failure self-fences the process with exit code 3. The process-level gate
now proves that identical fence in standalone, managed-online, and
managed-offline modes, so CMCP availability cannot weaken or strengthen bucket
authority. This is necessary but not sufficient to enable the mode by default.

The private deterministic gate supplements that process evidence with ten
committed decision cases, 300,000 arbitrary decision snapshots, and 300,000
stateful lifecycle transitions per smoke run. The lifecycle model restarts
after fences so later steps continue exploring activation and hibernation
instead of becoming dead-process no-ops. It asserts that serving never exists
without a lease, shadow mode never releases authority, active references never
release, lazy idle nodes perform no periodic writes, and acquisition precedes
serving. The existing multi-node ownership schedule separately runs 300,000
adversarial steps and preserves the one-writer invariant. This does not replace
real-process soak, real-provider failure injection, or the required canary
disagreement intake.

The fixed-host request-path gate also caught and removed an accidental
per-event alarm query introduced with the lifecycle fence. Public commit
`c5cda0e` restored direct DO throughput from 24.5k to 32.7k RPS in the measured
sequence, with 520 µs p50, 1.65 ms p99, 42/62 MB idle/peak RSS, and zero bucket
operations during load. Full lazy-mode fault injection and soak remain open.

The shadow-intake gate caught a subtler physical-layout regression before
merge. An advisory replay mutex inserted between existing lease-manager fields
reduced the three-sample direct-DO median by 6.8%, even though no ordinary
request called it. Moving the cold field to the end retained every established
authority-field offset. Against public parent `8db972e`, the final candidate's
interleaved medians were 61.8k versus 58.9k hello (+4.9%) and 36.9k versus
37.5k direct DO (-1.6%); paired small/large JSON were +0.1%/-0.5%. All rows
made zero load-time bucket operations. Same-session Deno 2.9.4/Bun 1.3.14
anchors were 150.8k/146.0k RPS. The canary soak, rather than performance, is
the remaining shadow-intake gate.

### Ingress-cancellation release gate

Public commit `489192e` propagated a dropped HTTP ingress request into the
Worker or Durable Object's `request.signal`. The semantic change passed the
public and private suites, but the fixed-host gate rejected its first layout:
every request allocated and formatted a 128-bit request ID, created a second
abort controller, and inserted it into a JavaScript map before calling the
handler. Across two 30-second hello pairs, throughput fell by about 7.6% and
peak RSS rose from 66–67 MB to 98–101 MB.

Public commit `8db972e` keeps request IDs lossless but leaves the synchronous
path unsignaled. A request uses the signal it already owns; only a handler that
returns a pending promise formats and registers its ID for cross-thread
cancellation. The actual mid-flight abort test still observes the JavaScript
`abort` event, and cancellation remains available to async Worker, inline
Durable Object, non-inline pool, forwarded-response, nested-service, and
streaming-response paths.

Same-session anchors were Deno 2.9.4 at 156.8k RPS and Bun 1.3.14 at 151.5k
RPS. Hello is the median of three interleaved 30-second samples; the other rows
are reverse-order 20-second pairs.

| path | parent → candidate RPS | candidate / Deno · Bun | candidate p50 · p99 · max | idle · peak RSS | bucket ops during load |
| --- | --- | --- | --- | --- | --- |
| hello | 59.1k → 60.0k (+1.5%) | 38.2% · 39.6% | 0.295 · 0.98 · 9.46 ms | 38.6 · 60.2 MB | 0 |
| direct Durable Object | 33.4k → 34.0k (+1.7%) | 21.6% · 22.4% | 0.507 · 1.60 · 7.81 ms | 42.9 · 62.4 MB | 0 |
| small JSON | 23.4k → 24.5k (+4.8%) | 15.6% · 16.2% | 0.726 · 2.05 · 11.48 ms | 52.5 · 64.9 MB | 0 |
| large JSON | 5.70k → 5.87k (+2.9%) | 3.74% · 3.88% | 3.27 · 5.58 · 20.98 ms | 55.5 · 67.6 MB | 0 |

The benchmark itself exposed a lease-identity hazard: assigning parent and
candidate different node IDs while reusing one bucket and loopback address
made the second process observe the first process's live cell lease and proxy
recursively to itself. The private harness now gives a script's paired binaries
one stable node identity. This is a harness correction, not a relaxation of
the production ownership model.

Local evidence for the corrected candidate is 46 public tests with one known
ignore, strict workspace Clippy, 210 private runtime tests with two known
ignores, and both the default and `CELLS_NO_INLINE=1` real-process matrices.
Trusted run
[30149867285](https://github.com/denoland/celld.dev/actions/runs/30149867285)
then passed the exact public SHA: 56 ordinary and 21 privileged Worker tests,
the installer/publisher matrices, the three-mode process matrix, real
Litestream faults, four lazy-corpus tests, and 300,000 ownership schedules,
300,000 lazy snapshots, and 300,000 lazy transitions with zero violations. All
four native artifacts built, their published hashes were independently
verified, and `edge` advanced to
`8db972e0f386f0134df779ba9ae4191a4b7a8d44`. No performance result changes
CMCP's advisory-only role or bucket authority.

## Milestone 7 — bounded free managed storage

Open managed provisioning beyond an allowlist with a quantified maximum loss.

### Work

- [ ] Set and publish the initial free allowance:
  - one account/fleet/bucket;
  - at least two active nodes so the local cluster/failover demo is real;
  - storage, Class A, and Class B operation limits;
  - no uptime SLA;
  - export/BYO migration path.
- [ ] Ingest per-bucket R2 storage and operation analytics into an idempotent
  usage ledger. The hourly account-wide GraphQL ingester, fixed-window D1
  schema, replay/upsert behavior, raw action preservation, and strict unknown
  classification are implemented. A durable account cursor now replays the
  oldest missing hours in bounded batches while independently refreshing the
  recent provider-delay window; only contiguous successful hours advance it,
  and concurrent/repeated runs cannot regress it. Fourteen deterministic tests
  and the complete local migration chain pass. Real-account schema/lag
  validation and comparison with a provider billing source are still required
  before this item is complete. The customer Storage screen reads the same
  ledger: it shows latest observed bytes/objects plus trailing-30-day Class A,
  Class B, free, and unclassified operations. Cloudflare says GraphQL Analytics
  is observed consumption, not billing authority.
- [ ] Measure analytics delay and calculate the maximum unbilled abuse window.
  - [x] Validate the real-account query path with an object-specific probe. One
    successful `PutObject` appeared in R2 Analytics after 66 seconds on
    2026-07-24, and the disposable object was deleted and confirmed absent.
  - [ ] Record a distribution across time and measure credential-revocation
    propagation. One sample is not a provider maximum or SLO.
  - [x] Establish that the current architecture has no hard per-user maximum:
    direct credentials can bypass `celld`, Analytics is delayed, and R2
    publishes no aggregate S3 object-operation limit. See
    [[managed-storage-abuse-bound]].
- [ ] Resolve the free-tier liability boundary before removing the allowlist:
  require recoverable billing, use customer-owned R2, or obtain a
  provider-enforced per-token/bucket quota. A synchronous CMCP/DO quota gateway
  is not acceptable as the default because its outage would become a Cells
  storage outage.
- [ ] Add verified-account requirements, anomaly alerts, rate limits, and
  deterministic suspension/revocation policy.
  - [x] Require Google `email_verified=true`, enforce one fleet per user with a
    database uniqueness constraint, and retain the explicit storage allowlist.
  - [x] Add a durable, atomic private-beta admission ceiling before fleet or
    bucket creation. The current operator limit is 25 fleets; a migration
    preserves existing fleets, concurrent first admissions cannot exceed the
    cap, invalid/missing configuration fails closed, and lowering the cap does
    not evict an already admitted account. This bounds cohort exposure only,
    not one malicious credential's spend.
  - [x] Persist replay-safe anomaly alerts from each closed usage window.
    Initial private-beta signals are more than 10,000 Class A/hour, more than
    100,000 Class B/hour, more than 1 GB observed storage, or any unclassified
    operation. Re-fetching a window updates the same deterministic alert and
    never duplicates it. These are early-warning thresholds, not allowances.
  - [x] Expose alerts to operators and define acknowledgement/escalation. A
    separate exact-allowlisted `/control/operator` view lists every open alert
    with its fleet, source observation, threshold, and provider time. A
    same-origin acknowledgement atomically changes only the alert status and
    writes one replay-safe audit event; tests prove fleet storage state and
    installation credentials are unchanged. During private beta, escalation
    is deliberate human incident review against provider analytics/billing.
    It is not automatic suspension, credential revocation, or storage-path
    authority; repeated source windows create new visible alerts.
  - [x] Define deterministic soft suspension and credential-revocation policy.
    No asynchronous policy may be described as a hard request rate limit.
    - [x] Implement an operator-only, replay-safe soft provisioning hold.
      Same-origin requests require an exact fleet confirmation and fixed reason;
      each real transition increments a durable policy version and writes one
      audit event. It atomically refuses to race provider provisioning or
      credential rotation. Existing bucket credentials, presence, deployments,
      leases, ownership, and serving are unchanged, and tests prove an enrolled
      agent still authenticates while the hold is active. This is not a hard
      storage-write or spend limit. See [[managed-storage-suspension]].
    - [x] Implement fleet-wide hard containment only after deterministic
      per-credential retry/progress, failure injection, and the read-only export
      gate are complete. It must remain a separate human-confirmed action and
      must never trigger directly from delayed Analytics. The implementation
      and local gate now snapshot the exact credential set, bound work to ten
      targets per request, retain one provider operation ID per target, expose
      partial progress, recover stale in-flight claims, and inject provider
      rejection, ambiguous response, process death, and replay. It requires an
      acknowledged export unless a confirmed security incident explicitly
      overrides it, and cannot race provider-to-D1 credential delivery.
      Trusted gate `30143532413` passed against exact public commit `7edebe5`;
      migration `0013` and Worker version
      `0f4e93b3-e0cd-45db-b1c8-2740e8a1975e` are deployed; both action paths
      converged to stable authentication redirects; and production contains
      zero operations or targets. No customer credential was revoked as a
      rollout probe. See [[managed-storage-containment]].
- [x] Preserve a reasonable read/export path when write service is suspended.
  The owner-scoped workflow, metadata-only D1 lifecycle, isolated
  provisioner/DO handoff, seven-day bucket-scoped `object-read-only` session,
  direct `aws s3 sync` command, explicit consistency warning, acknowledgement,
  expiry tombstones, and deterministic failure tests are complete. A dedicated
  read-only parent is installed; a disposable real-R2 probe proved
  list/head/get and byte identity while put/delete returned `AccessDenied`;
  and the live isolated-provisioner path proved same-session retry,
  acknowledgement erasure, and post-ack irretrievability. Migration `0012`
  and the authenticated customer route are deployed. No managed production
  fleet existed at rollout, so the first real customer export remains an
  explicit operational follow-up rather than fabricated production evidence.
  See [[managed-storage-export]].
- [x] Add an exact-allowlisted operator dashboard for cohort admissions,
  fleet/provisioned/ready bucket counts, latest closed-hour Class A/Class B
  and unknown operation rates, latest per-fleet stored bytes, provisioning
  failures, live provider-credential count, open alerts, and an explicitly
  non-billing marginal window estimate. The view reads delayed D1
  observations only, exposes no storage secret, and has no ownership or
  serving action.
- [ ] Add the customer Storage screen with allowance, storage, Class A/Class B
  usage, bucket status, and export/BYO migration. Never display bucket secrets.
  - [x] Show bucket status/endpoint, latest provider-observed storage and object
    count, trailing-30-day operation classes, the sample timestamp, and
    analytics-delay/billing-authority warnings from the idempotent ledger.
  - [x] Keep allowance and export/BYO sections visible but explicitly label
    them private-beta/not-shipped rather than inventing limits, prices, or a
    migration guarantee. No storage credential enters the view model.
  - [x] Replace the read-only object-export placeholder with the tested,
    owner-confirmed workflow after its local and real-provider gates pass.
    Allowance enforcement and live BYO migration remain explicit planned work;
    they are not implied by this completed subitem.
- [ ] Run a bounded beta and compare actual per-user cost to the `$0.01`
  advisory-presence target plus bucket usage.
- [ ] Make upgrade state visible before it is urgent: show allowance,
  projected exhaustion, paid limits, and what operational work paid CMCP
  removes.
- [ ] Upgrade the existing fleet and bucket in place. Do not require moving
  compute, changing application APIs, or replacing installation credentials
  merely to become paid.
- [ ] Instrument the bounded funnel from install → enrollment → second local
  node → first deploy → first durable cell → allowance pressure → paid. Do not
  add request-path telemetry.
  - [x] Migration `0015` records at most two events per installation and five
    per fleet with first-observation-preserving replay semantics. Existing
    claims, enrollments, deployments, and classified usage alerts are
    conservatively backfilled; ephemeral milestones are not inferred.
  - [x] Record managed start (the first honest, correlatable install proxy),
    enrollment, two concurrent node sessions sharing one installation, first
    deployment, first ownership acquisition, and configured Class A/Class
    B/stored-byte pressure. Activation/deployment/presence writes run out of
    band; every failure is advisory. Standalone and cell request paths contain
    no funnel telemetry.
  - [x] Show fixed-unit stage totals to exact-allowlisted operators without
    computing a false conversion rate across installation and fleet subjects.
    Public installer downloads are deliberately not tracked.
  - [ ] Replace the current private-beta usage-alert proxy with the exact
    shipped free-allowance boundary, and emit `paid` only from a durable,
    replay-safe billing activation. Until both exist, the parent item remains
    open. See [[product-funnel]].

### Exit gate

The maximum free-user liability is documented and acceptable even if one user
consumes at the limit until delayed analytics detect it.

This gate is **not met**. The current maximum is unbounded from published
provider limits, so delayed enforcement may support a deliberately small
verified beta but not a public no-card tier.

## Milestone 8 — paid managed R2

Sell managed storage only after its accounting and exit semantics are clear.

### Work

- [x] Offer both Managed Control Plane + BYO bucket and Managed Control Plane +
  managed R2.
  - [x] Implement the CMCP + BYO product path through CLI mode selection,
    descriptor-only enrollment, local credential resolution, dashboard
    labeling, control-token-only revocation, and cached offline restart.
    Managed R2 remains the argument-free default. Migration `0016`, the API,
    dashboard, and exact public runtime `de075e8` passed trusted run
    [30154518722](https://github.com/denoland/celld.dev/actions/runs/30154518722)
    and are deployed together.
- [ ] Publish a versioned Cells rate card and included allowance rather than
  attempting exact Cloudflare invoice pass-through.
- [ ] Bill average Standard GB-month, Class A operations, Class B operations,
  and any explicit managed-storage base price.
- [ ] Make usage windows idempotent, backfillable, customer-visible, and
  reconcilable against the Cloudflare invoice.
- [ ] Define delinquency, retention, read-only, export, deletion, and credential
  revocation policies.
- [ ] Exercise bucket/account migration without changing public fleet identity.
- [ ] Present paid features at natural operational moments—higher allowances,
  team access, longer history, restore workflows, and support—without blocking
  the free fleet or manufacturing setup friction.

### Exit gate

Replaying or delaying usage collection cannot double bill, lose usage, or
affect serving. A customer can understand the bill and leave with their data.

## Release checkpoints

| checkpoint | user value | audience |
| --- | --- | --- |
| A — standalone CLI | clean production startup without environment-variable ceremony | open-source users |
| B — managed vertical slice | click a link and receive a working bucket-backed fleet | operator allowlist |
| C — offline-proven alpha | managed fleet survives CMCP outage/cold restart; bare-command two-node home demo passes | invited alpha |
| D — push + lazy leases | fast deploys/presence with bounded idle coordination cost | broader beta |
| E — bounded free tier | no-card onboarding with explicit resource limits | public |
| F — paid managed R2 | managed storage, metering, billing, and support | paying customers |

## Non-goals for this roadmap

- Making a Durable Object authoritative for node liveness or cell ownership.
- Providing transparent NAT traversal, a request relay, or public ingress
  through CMCP.
- Pooling customers into one physical bucket to avoid the one-million-bucket
  limit.
- Requiring periodic CMCP credential refresh for an enrolled fleet to keep
  serving.
- Making the installer execute the downloaded daemon.
- Hiding standalone mode or allowing it to receive less runtime verification.
- Exact pass-through allocation of Cloudflare's account-level invoice.
