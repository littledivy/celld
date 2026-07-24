# Cells Cloud

The hosted control plane for [Cells](https://github.com/denoland/cells), running on Cloudflare
Workers. This repository is separate from the MIT engine because Cells Cloud is the closed-source
convenience layer; `celld` remains complete without it.

Current foundation:

- Google OpenID Connect login with state and PKCE.
- Verified Google profiles persisted in D1.
- Random, revocable server-side sessions; only a token is stored in the cookie.
- One-time celld activation into a user-owned fleet and environment.
- Environment-scoped Wrangler deploys with R2-backed artifacts and D1 deploy history.
- Leased deployment commands: one connected celld writes the normalized bundle to the fleet bucket.
- Instance heartbeats with control-plane peer visibility; the bucket remains the routing authority.
- A light authenticated console at `/control`.
- A statically rendered React landing page at `/`.
- Private runtime conformance and simulation in `runtime-tests/`.
- Internal design, research, and operating memory in `wiki/`, with source material in `raw/`.

## Private runtime verification

`runtime-tests/` contains the Workerd-derived compatibility corpus, deterministic simulator, and
falsification harnesses. It drives those assets against a sibling Cells checkout without shipping
them in the open-source engine repository. The rationale, coverage index, and results live in
`wiki/`.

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

deno task db:migrate:local
deno task dev
```

Open <http://localhost:5173> for the marketing page or <http://localhost:5173/control> for the
control plane. The Cloudflare Vite plugin runs both from one development server.

The installer is served at `/install.sh`, selects a prebuilt Linux or macOS binary, verifies its
published checksum, then runs `celld connect --env prod`. Set `CELLD_NO_CONNECT=1` to install
without starting enrollment, `CELLD_CHANNEL=edge` for the latest privately verified `main`, or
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
Cells Cloud never receives the fleet's bucket credentials.

## Cloudflare setup

Authenticate Wrangler, upload the production secrets, migrate D1, and deploy:

```sh
deno task wrangler login
deno task wrangler secret bulk .prod.vars
deno task db:migrate:remote
deno task deploy
```

The Worker configuration includes the `celld.dev` custom domain and the production `cells-cloud` D1
binding.
