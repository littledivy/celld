# OAuth-protected GitHub pull-request previews

**Status:** accepted direction; protocol spike required

**Decision:** a pull request gets an ephemeral, isolated Cells environment and
an HTTPS hostname under `previews.celld.dev`. CMCP terminates preview traffic at
Cloudflare and carries it over an outbound tunnel to a connected preview
runner. Every request requires GitHub OAuth authorization; public previews are
not supported. Normal production Cells traffic remains direct and CMCP stays
out of that data path.

## The experience

Install the Cells GitHub App, choose a repository and a preview runner, then
open a pull request. The app creates a check and posts one URL:

```text
https://1234-a8f31c.previews.celld.dev
```

The URL follows the pull request as its head commit changes. CMCP builds or
accepts the Wrangler bundle, starts the corresponding isolated `celld`
process on the selected runner, waits for readiness, and turns the check
green. Closing or merging the pull request tears the environment down after a
short retention window.

The hostname contains the PR number for recognition and a random suffix so
preview URLs are not usefully enumerable. The suffix is defense in depth, not
authorization. On first visit the edge requires GitHub login and verifies the
user against the repository's preview access policy before it forwards any
application traffic.

V1 permits repository collaborators by default. An installation may narrow
that to an organization or explicit GitHub users. It may not make a preview
public or mint a general-purpose application token.

## Why this is a separate path

A fleet still serves one current application. PR previews do not bring back
multiple named applications inside one fleet. Each preview is an ephemeral
environment with:

- one immutable deployment version;
- its own cell namespace and bucket state;
- one or more isolated `celld` child processes; and
- a hostname that resolves to exactly that environment.

The long-running machine process is a **preview runner**, not a single
multi-application `celld`. It supervises one child `celld` per active preview,
with a separate port, runtime directory, credentials, limits, and lifecycle.
This preserves the one-application-per-fleet model and makes teardown
physical rather than conventional.

CMCP is already optional and off-path for ordinary Cells serving. Preview
ingress is a separate, explicitly managed product where CMCP is intentionally
in the request path. Losing CMCP makes a preview URL unavailable; it does not
affect a production fleet's direct ingress, ownership, state, or bucket-backed
serving.

This managed path is intentional because a self-hosted runner may expose only
localhost, a private VPC address, or a private tailnet address. CMCP knows the
runner's identity and outbound control session, but it cannot dial such an
address and a reviewer may not belong to the same private network. Requiring
customer DNS, TLS, firewall, or tunnel setup would defeat the zero-configuration
preview experience.

The runner therefore opens a second outbound connection dedicated to preview
traffic. Application bytes never share the presence and command socket:

```text
control socket   deployments, presence, desired state, inspection
preview tunnel   OAuth-authorized ephemeral HTTP and WebSocket traffic
```

Customer-owned ingress remains an alternative for organizations that cannot
allow preview data through CMCP.

## Cloudflare edge setup

Cloudflare can proxy a wildcard DNS record and a wildcard Worker Route.
The edge setup is:

```text
*.previews.celld.dev  proxied wildcard DNS
*.previews.celld.dev/*  Worker route -> preview dispatch Worker
```

Cloudflare documents both [proxied wildcard DNS
records](https://developers.cloudflare.com/dns/manage-dns-records/reference/wildcard-dns-records/)
and [wildcard Worker
routes](https://developers.cloudflare.com/workers/configuration/routing/routes/).
The dispatch Worker reads the hostname, looks up the preview record, and
forwards the request to a `PreviewIngress` Durable Object keyed by preview ID.
We should use a Worker Route, not a Worker Custom Domain: [Custom Domains do
not support wildcard DNS
records](https://developers.cloudflare.com/workers/configuration/routing/custom-domains/).

There is one certificate wrinkle. `1234.previews.celld.dev` is deeper than the
first-level subdomains covered by a normal full-zone Universal SSL
certificate. Cloudflare says deeper names require Total TLS, an Advanced
certificate, or a custom certificate. The intended setup is one managed
certificate containing `*.previews.celld.dev`; [wildcards cover one level, so
that exact wildcard is
required](https://developers.cloudflare.com/ssl/edge-certificates/advanced-certificate-manager/).
If we do not want the Advanced Certificate Manager add-on initially, the
zero-cost fallback is a first-level name such as
`pr-1234-a8f31c.celld.dev`.

Cloudflare for SaaS is not required for our own `previews.celld.dev`
subdomains. It becomes relevant only if users later attach their own preview
domains.

## Components

```text
GitHub webhook
      |
      v
GitHub App / CMCP ---- build job ----> immutable Wrangler deployment
      |                                      |
      | creates preview                      | assigned to
      v                                      v
preview record <---------------------- preview runner
      |                                      |
      v                                      | outbound authenticated tunnel
wildcard dispatch Worker                     |
      |                                      |
      v                                      |
PreviewIngress Durable Object <--------------+
      |
      v
browser response
```

### GitHub App

Minimum repository permissions:

- metadata: read;
- pull requests: read;
- contents: read, if CMCP obtains source archives;
- checks: read/write;
- deployments and commit statuses: read/write.

The app consumes installation, pull-request, push, and repository webhooks.
Every webhook is signature-verified and handled idempotently by delivery ID.
The app records the repository, PR number, head SHA, and installation ID; it
does not use branch names as identity.

Build execution is deliberately separate from preview ingress:

1. **First implementation:** the repository's existing CI builds and uploads
   an ordinary Wrangler deployment using a short-lived, SHA-bound CMCP token.
   The GitHub App creates the check, token exchange, environment, and URL.
2. **Zero-configuration implementation:** CMCP runs the build in a disposable
   builder, never on the long-lived preview node. Same-repository PRs may run
   automatically. Fork PRs require explicit approval and receive no repository
   or production secrets.

The output of either path is the same immutable Cells deployment. The preview
runner executes that bundle; it does not clone repositories or run package
install scripts.

### Preview runner

`celld preview-runner` enrolls like a node but advertises a separate
`preview-runner-v1` capability. It owns no application state itself. CMCP can
send idempotent desired-state commands:

```json
{
  "preview_id": "prv_...",
  "generation": 7,
  "deployment_version": "sha256:...",
  "action": "ensure_running",
  "limits": {
    "memory_bytes": 536870912,
    "cpu_millis": 1000,
    "idle_seconds": 1800
  }
}
```

For each preview the runner:

1. obtains short-lived, preview-scoped storage and deployment credentials;
2. creates a private runtime directory;
3. starts one child `celld` on an unexposed loopback port;
4. waits for its readiness probe;
5. opens an authenticated outbound tunnel for that preview;
6. reports `starting`, `ready`, `draining`, `stopped`, or `failed`; and
7. kills the process and removes local state after the retention deadline.

Generation fencing makes repeated webhooks safe. A runner ignores commands
older than the generation it has already applied. Only the latest head SHA is
routable; an old child drains existing requests and then exits.

The first implementation may use one tunnel WebSocket per active preview. It
is simple and gives every preview its own Durable Object failure domain. A
later runner-wide multiplexed tunnel is an optimization, not part of the
protocol contract.

### Preview dispatch Worker

The dispatch Worker accepts only syntactically valid preview hostnames. It
looks up:

```text
hostname -> preview_id, generation, repository, state, expires_at
```

Unknown, expired, stopped, or superseded names return `404`; a preview that is
still starting returns a small `503` page with `Retry-After`. The Worker never
accepts a preview ID from a request header or query parameter.

Before contacting `PreviewIngress`, the Worker validates a short-lived,
HTTP-only preview session cookie. A missing or expired session redirects to
CMCP's GitHub OAuth flow. The callback verifies OAuth state, the GitHub
identity, current repository access, preview generation, and expiry before
setting a cookie scoped to the exact preview hostname. OAuth codes and bearer
tokens never enter the application tunnel or a preview URL.

The same cookie authorizes a browser WebSocket upgrade. V1 has no anonymous
mode and no long-lived service credential. Automated browser checks may later
exchange GitHub Actions identity for a generation-scoped token with the same
expiry and limits; that is a separate protocol decision.

The Worker forwards the request to the `PreviewIngress` Durable Object named
by an unguessable preview ID. D1 is lifecycle metadata; the Durable Object is
the live connection and request coordinator.

### PreviewIngress Durable Object

The node initiates an outbound WebSocket to its preview's Durable Object.
Cloudflare therefore sees an incoming server-side WebSocket, which can use the
[Durable Object WebSocket Hibernation
API](https://developers.cloudflare.com/durable-objects/best-practices/websockets/).
This matters: Cloudflare notes that outgoing WebSockets do not hibernate, so
CMCP must not make the Durable Object itself dial the node.

The tunnel carries framed, multiplexed HTTP:

```text
OPEN(request_id, method, path, headers)
REQUEST_BODY(request_id, sequence, bytes)
REQUEST_END(request_id)
RESPONSE_HEADERS(request_id, status, headers)
RESPONSE_BODY(request_id, sequence, bytes)
RESPONSE_END(request_id)
CANCEL(request_id)
WINDOW(request_id, available_bytes)
```

Binary frames carry bodies; a small versioned envelope carries routing
metadata. Per-stream credit windows provide backpressure. JSON base64 is not
acceptable for the data plane. Hop-by-hop headers are removed, `Host` is
derived from the preview record, and forwarded headers are constructed by the
edge rather than trusted from the client.

For a browser WebSocket upgrade, the edge accepts the client socket and maps
its frames to one tunnel stream. Close codes and backpressure are preserved.
Supporting streaming HTTP and WebSockets is an entrance criterion, not a
follow-up: a chat-app preview that only handles buffered requests is not a
credible preview system.

## Request and cold-start flow

1. The browser requests the preview hostname.
2. The dispatch Worker requires GitHub OAuth and repository authorization.
3. The Worker resolves the active, unexpired preview generation.
4. `PreviewIngress` finds a ready tunnel and opens a stream.
5. The runner forwards the request to the child's loopback listener.
6. Response headers and body stream back over the same tunnel.

If there is no ready tunnel:

1. `PreviewIngress` records a single idempotent start request.
2. CMCP asks an eligible runner to ensure the generation is running.
3. Concurrent browser requests wait behind the same start operation, bounded
   by a deadline.
4. The runner starts the child and attaches its tunnel.
5. Waiting requests continue, or receive `503 Retry-After` if the deadline is
   exceeded.

The start operation may be initiated eagerly after a successful build so the
first human click normally finds a warm process. Idle previews may stop their
child while retaining bucket state and restart on demand.

## Data and identity

Proposed records:

```text
github_installations
github_repositories
pull_request_previews
preview_generations
preview_runner_assignments
```

The durable identity is `(repository_id, pull_request_number)`. A generation
is `(preview_id, head_sha, generation_number, deployment_version)`. Hostnames
point to preview identity, not directly to a node, port, or mutable branch.

Each preview has an isolated Cells namespace. The safest initial managed
implementation uses an ephemeral logical fleet and its own bucket. If bucket
creation proves too slow or expensive, a shared physical bucket may be
partitioned by an unguessable prefix only after the credential mechanism can
enforce that prefix. Namespace convention without credential enforcement is
not isolation.

## Security boundaries

- A preview bundle is untrusted application code.
- Builds run in disposable builders with no production credentials.
- Fork PRs require approval; default branch policy is repository-configurable.
- Preview traffic always requires a short-lived GitHub-authenticated session;
  public previews are not a configuration option.
- Authorization is rechecked when a session is minted and sessions expire
  quickly. Removing repository access prevents a new session and revocation
  can invalidate outstanding sessions.
- Preview storage, deployment, runner, and tunnel credentials are all
  short-lived and scoped to one preview generation.
- The runner launches each child with OS-level memory, CPU, process, file, and
  network limits. A separate process is necessary but not sufficient; the
  implementation should use the strongest sandbox available on the host.
- The hostname's random suffix prevents useful enumeration but grants no
  access by itself.
- The edge enforces request-body, response-body, header, concurrency,
  bandwidth, idle, and WebSocket-duration limits before forwarding.
- The tunnel authenticates both the enrolled runner and the exact preview
  generation. A runner cannot attach itself to another user's preview by
  guessing an ID.
- Closing a PR revokes routing before asynchronous process and bucket cleanup,
  so teardown fails closed.

OAuth constrains exposure but does not make CMCP disappear from the preview
data path. CMCP and Cloudflare transiently handle application headers, bodies,
cookies, uploads, and WebSocket frames. The service must:

- be explicitly enabled per fleet;
- never log request or response bodies, cookies, authorization headers, or
  arbitrary application headers;
- redact URLs according to a documented query-string policy;
- publish retention and subprocess-isolation behavior before availability;
- impose hard per-preview lifetime, byte, concurrency, and request limits; and
- describe itself as authenticated preview ingress, not production hosting.

These controls reduce accidental production use; they cannot prove that an
authenticated user has not put production-like data in a preview.

## Product limits

Managed preview ingress is deliberately unsuitable for production:

- it is bound to an open GitHub pull request and immutable head SHA;
- it expires automatically after a short maximum lifetime;
- authentication cannot be disabled;
- custom domains are not accepted;
- availability and stable addressing are not promised;
- traffic and resource quotas are intentionally small; and
- PR close, repository uninstall, or access revocation fences routing
  immediately.

This is a product boundary rather than a claim that OAuth can classify data.
Customers needing durable, anonymous, machine-to-machine, or high-volume
traffic must use their own ingress to a normal Cells fleet.

## Failure behavior

| Failure | Result |
|---|---|
| GitHub retries a webhook | Idempotent delivery/generation update |
| Build fails | Failing check; previous generation remains addressable only if policy permits |
| Runner is offline | Preview shows unavailable; CMCP may reassign to another eligible runner |
| Tunnel disconnects | In-flight streams fail; preview state remains; runner reconnects |
| Child crashes | Runner reports failure and restarts within a bounded budget |
| CMCP/Cloudflare outage | Preview URLs fail; normal self-hosted production continues |
| PR closes | Host immediately becomes unroutable; cleanup follows |
| New commit arrives during start | Old generation is fenced and drained; only newest generation becomes current |

No retry may silently replay a non-idempotent application request. Tunnel
reconnect retries connection establishment, not completed or ambiguous HTTP
streams.

## Observability and billing

One wide request event at the edge should include preview ID, repository ID,
generation, runner, status, request/response bytes, first-byte latency,
duration, cold-start time, and termination reason. It must not include request
or response bodies.

Runner events cover desired generation, child PID, resource-limit exits,
readiness, tunnel state, and cleanup. GitHub check annotations link to a
bounded operator log without exposing deployment or storage credentials.

Preview ingress is managed data-plane traffic and can be metered independently
from resident cell-months:

- active preview runner time;
- edge request count and bytes;
- tunnel bytes;
- retained preview storage.

Pricing is out of scope for the first implementation, but the meter dimensions
must exist before broad availability.

## Rollout

### Phase 0 — ingress spike

- Manually create one preview record and wildcard hostname.
- Start one loopback HTTP fixture on a connected node.
- Require GitHub OAuth before the first application byte is forwarded.
- Prove buffered HTTP, streaming response, cancellation, and WebSocket echo
  over the outbound tunnel.
- Measure first-byte overhead, sustained throughput, and memory per stream.

### Phase 1 — explicit preview runner

- Add `preview-runner-v1` enrollment and desired-state commands.
- Supervise one `celld` child per preview.
- Upload an existing Wrangler bundle manually and receive a stable preview
  URL.
- Enforce isolation and cleanup limits.

### Phase 2 — GitHub App

- Installation and webhook lifecycle.
- SHA-bound deployment token exchange.
- Checks, commit deployment status, PR comment, update, and teardown.
- Same-repository PRs only.

### Phase 3 — automatic builds and policy

- Disposable builds.
- Explicit fork approval.
- Repository and organization authorization policies.
- Runner pools, reassignment, quotas, and billing meters.

## Entrance criteria

The design is ready to implement beyond a spike only when all of these are
true:

1. A preview never causes one fleet to serve multiple current applications.
2. Production self-hosted serving works unchanged with preview ingress down.
3. A streaming HTTP response and hibernatable chat WebSocket survive the
   tunnel.
4. Backpressure keeps a slow browser from creating unbounded runner or Durable
   Object memory.
5. Closing a PR makes its hostname unroutable before cleanup begins.
6. A stale webhook or runner cannot replace a newer generation.
7. Fork code receives no repository, production, fleet, or long-lived CMCP
   secret.
8. The browser-visible URL is created without requiring inbound ports, DNS, or
   TLS configuration on the self-hosted node.
9. No application request reaches a preview tunnel before GitHub OAuth and
   repository authorization succeed.
10. Public access cannot be enabled by repository configuration or a deploy
    manifest.

## Open questions

- Whether `*.previews.celld.dev` justifies Advanced Certificate Manager at v1,
  or whether to launch on first-level `pr-<id>.celld.dev` names.
- Whether the first build path should require a tiny GitHub Actions workflow
  or use a managed disposable builder immediately.
- Which host sandbox is the minimum supported boundary for untrusted preview
  code.
- Whether stopped previews retain state until PR close or use a shorter
  inactivity TTL.
- When multiple eligible runners exist, whether assignment is sticky,
  capacity-based, or user-selected.
- The exact collaborator, organization, and explicit-user policy model and
  revocation latency.
