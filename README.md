# Cells Managed Control Plane (CMCP)

The Managed Control Plane for [Cells](https://github.com/denoland/cells), running on Cloudflare.
Cells compute and customer traffic remain on the user's machines; this service handles enrollment,
managed storage setup, deployments, and fleet operations. This repository is separate from the MIT
engine because CMCP is the closed-source convenience layer; `celld` remains complete without it.

Current foundation:

- Google OpenID Connect login with state and PKCE.
- Verified Google profiles persisted in D1.
- Random, revocable server-side sessions; only a token is stored in the cookie.
- One-time celld activation into a managed fleet and environment.
- Private-beta automatic creation of one managed R2 bucket per fleet and a long-lived, bucket-scoped
  credential per enrolled installation.
- Environment-scoped Wrangler deploys with R2-backed artifacts and D1 deploy history.
- Leased deployment commands: one connected celld writes the normalized bundle to the fleet bucket.
- One hibernating presence Durable Object per fleet, with distinct advisory node sessions beneath
  durable installations; the bucket remains the lease and ownership authority.
- A light authenticated console at `/control`.
- A statically rendered React landing page at `/`.
- Private runtime conformance and simulation in `tests/`.
- Internal design, research, and operating memory in `wiki/`, with source material in `raw/`.

## Private runtime verification

`tests/` contains the Workerd-derived compatibility corpus, deterministic simulator, and
falsification harnesses. They drive the engine at `cells/` — the MIT runtime lives in this monorepo
(`raw/cells-monorepo-design.md`) and is exported to a public repo per release; tests never ship with
it. The rationale, coverage index, and results live in `wiki/`.

```sh
deno task test:runtime
deno task test:sim
```

## Web application

One `celld-dev` Worker serves both surfaces at <https://celld.dev>. Vite prerenders the marketing
page from `landing/`; the Worker handles the control plane, OAuth, and API routes. Version preview
URLs are enabled.

## Local development

Create a Google OAuth 2.0 Web application with these redirect URIs:

```text
http://localhost:5173/control/google/callback
https://celld.dev/control/google/callback
```

Then:

```sh
cp .dev.vars.example .dev.vars
# Fill in the Google credentials and generate SESSION_SECRET:
openssl rand -base64 48
# Keep MANAGED_STORAGE_ALLOWLIST=* for local development. Production uses a
# comma-separated list of invited Google emails or internal user IDs.
# CLOUDFLARE_ANALYTICS_TOKEN needs account Analytics Read permission. It is
# separate from the isolated provisioner's account/R2 token.

deno task db:migrate:local
deno task dev
```

Open <http://localhost:5173> for the marketing page or <http://localhost:5173/control> for the
control plane. The Cloudflare Vite plugin runs both from one development server.

The installer is served at `/install.sh`, selects a prebuilt Linux or macOS `celld` plus its pinned
Litestream sidecar, verifies both published checksums, and installs them without executing either.
The user then runs argument-free `celld` to enroll with CMCP, or the explicit standalone command.
Set `CELLD_CHANNEL=edge` for the latest privately verified `main`, or
`CELLD_VERSION=<full-commit-sha>` to pin an immutable release. The private Actions-to-R2 release
train and first-release bootstrap are documented in [`wiki/releases.md`](wiki/releases.md).

## Deployment path

Each environment is presented to Wrangler as a Cloudflare account ID. The authenticated control
panel shows the environment ID and a one-year API token:

```sh
CLOUDFLARE_API_TOKEN=... \
CLOUDFLARE_ACCOUNT_ID=... \
CLOUDFLARE_API_BASE_URL=https://celld.dev/client/v4 \
wrangler deploy
```

The Worker normalizes Wrangler's multipart upload, stores immutable modules in R2, and queues one
leased deployment command in D1. A connected celld instance downloads and verifies those modules,
writes `deploy/<script>/<version>/...` into the fleet's S3-compatible bucket, and advances
`deploy/<script>/current.json` last. Other nodes discover the deployment through that shared bucket;
BYO-bucket credentials are never sent to CMCP. For a CMCP-managed bucket, an isolated provisioner
creates a per-bucket credential and stages it only until `celld` atomically saves and acknowledges
the handoff. Lost responses return the same credential instead of rotating it. Object traffic still
goes directly from `celld` to R2.

## Cloudflare setup

The isolated `celld-provisioner` Worker has no public route. It needs a Cloudflare API token with
only `Workers R2 Storage Write` and `Account API Tokens Write`, plus the account ID and the current
`Workers R2 Storage Bucket Item Write` permission-group ID. A small Durable Object keyed by
provisioning operation serializes token reconciliation; it is not involved in runtime storage,
ownership, or serving. The operation object also holds the one-time secret until acknowledgment and
revokes abandoned handoffs after their deadline. Deploy the provisioner before the public Worker:

```sh
deno task wrangler login
deno task wrangler secret bulk .provisioner.prod.vars \
  --config provisioner/wrangler.jsonc
deno task wrangler deploy --config provisioner/wrangler.jsonc
deno task db:migrate:remote
# .prod.vars must include MANAGED_STORAGE_ALLOWLIST, CLOUDFLARE_ACCOUNT_ID,
# and CLOUDFLARE_ANALYTICS_TOKEN. Omit "*" from the production allowlist; list
# only invited emails/user IDs until free-tier accounting is ready.
deno task wrangler secret bulk .prod.vars
deno task deploy
```

The public Worker has a service binding to the provisioner but cannot read its Cloudflare
credentials. The configuration also includes the `celld.dev` custom domain, production D1, and one
hibernating `FleetPresence` Durable Object namespace keyed by fleet ID. Managed bucket enrollment
fails closed unless the authenticated account appears in `MANAGED_STORAGE_ALLOWLIST`.

The public Worker runs an hourly R2 analytics ingest at minute 7. It re-reads the last 12 closed
hourly windows, replaces each D1 window transactionally, and keeps raw action/status groups
alongside the current Class A/Class B/free classification. Unknown provider actions remain
explicitly unclassified; they are never silently treated as free. The source datasets are
`r2OperationsAdaptiveGroups` and `r2StorageAdaptiveGroups`. Cloudflare documents these analytics as
observed consumption rather than provider billing usage, so this ledger is for allowance and abuse
controls until real-account lag, longer-outage backfill, and invoice reconciliation gates pass.
