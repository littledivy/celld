# P0-H: wrangler deploy to a non-Cloudflare endpoint, end to end

G0.7 proved wrangler _routes_ its whole deploy path to a custom endpoint with
zero leaks, but the stub threw the body away. This proves the next thing: **the
control plane can receive a real deployment, understand it, and land it in the
bucket** the way [[deployments]] specifies — the first working slice of the
control plane, built without celld's runtime.

Host and setup as [`RESULTS.md`](RESULTS.md). wrangler 4.113.0, MinIO, `p0/p0h`
(Rust/axum deploy receiver).

---

## What `wrangler deploy` actually sends

Captured the real multipart PUT to
`/client/v4/accounts/{acct}/workers/scripts/{name}`:

- **Content-Type**: `multipart/form-data; boundary=----formdata-undici-…`
- **`metadata`** part (JSON) — the deployment contract:
  ```json
  {
    "main_module": "index.js",
    "bindings": [
      {
        "name": "COUNTER",
        "type": "durable_object_namespace",
        "class_name": "Counter"
      }
    ],
    "migrations": {
      "new_tag": "v1",
      "steps": [{ "new_sqlite_classes": ["Counter"] }]
    },
    "compatibility_date": "2026-01-01",
    "compatibility_flags": []
  }
  ```
- **one file part per module** — `index.js`,
  `Content-Type:
  application/javascript+module`, the esbuild-bundled worker
  (736 bytes here).

**Everything celld needs to run the deployment is in the metadata**: which DO
classes exist (`bindings[].class_name` where
`type ==
durable_object_namespace`), which are SQLite-backed
(`migrations.steps[].
new_sqlite_classes`), and the entry module.

## What the receiver does

`p0h` implements the 9-endpoint wrangler surface (from G0.7) but the PUT does
real work:

1. parse the multipart body → metadata + modules,
2. extract DO classes, SQLite classes, main module,
3. write each module to `deploy/{name}/{version}/{module}`,
4. write a normalised `manifest.json` (the flat thing celld reads, plus the raw
   metadata) alongside,
5. CAS `deploy/{name}/current.json` → `{version, prefix, rollout}`.

## Result — it works

```
$ wrangler deploy
Uploaded cells-do-test (0.07 sec)
Deployed cells-do-test triggers (0.01 sec)

# receiver:
DEPLOYED cells-do-test version=810e9817… do_classes=["Counter"] sqlite=["Counter"] modules=1

# bucket:
deploy/cells-do-test/810e9817…/index.js        736B   ← the real Counter DO
deploy/cells-do-test/810e9817…/manifest.json   847B
deploy/cells-do-test/current.json              127B   ← the CAS pointer
```

The stored `index.js` contains the actual DO logic (`class Counter`,
`storage.get`/`storage.put`); the manifest carries `do_classes`,
`sqlite_classes`, `main_module` and the raw metadata; the pointer is what a node
reads on activation. **The full path — `wrangler deploy` → parse → bucket — is
proven, and nothing Cloudflare touches it.**

## Finding — version must hash module _contents_, not the upload

Deploying **identical code twice** produced **different version hashes**
(`810e9817` vs `1249faef`) because I hashed the whole multipart body — and
wrangler's framing (boundary string, and likely a build id) is
non-deterministic. But the stored `index.js` bytes were **identical** across
both (`sha 98f377e4…`), and differed only when the code actually changed
(`572cd406…`).

⇒ **The content-addressed version must be
`hash(sorted module contents +
normalised metadata)`, never
`hash(raw upload)`.** Otherwise every redeploy of unchanged code churns a new
version and defeats the whole point of content-addressing (idempotent redeploys,
dedup, "is this already deployed?"). Small fix, and exactly the kind of thing
that only shows up when you run the real client. Not yet fixed in `p0h` —
recorded for the real implementation.

## Did wrangler make unexpected requests? (ry asked — good instinct)

My receiver only logged endpoints it had _routes_ for, so I re-ran with a
logging proxy in front capturing **every** request, and re-armed the iptables
leak trap (canary-verified) around the real receiver, not just the G0.7 stub.

**Complete sequence, one deploy — nine requests, all local, zero leaks:**

```
GET  /workers/services/{name}                 ← diff against existing
GET  /workers/scripts/{name}/secrets
GET  /workers/scripts/{name}/deployments
GET  /workers/scripts
GET  /workers/scripts/{name}/settings
PUT  /workers/scripts/{name}?excludeScript=true&bindings_inherit=strict   ← the upload
GET  /workers/subdomain
GET  /workers/scripts/{name}/subdomain
POST /workers/scripts/{name}/subdomain        ← enable workers.dev subdomain
```

Leak trap: **0 outbound attempts** to any non-loopback 80/443 during the deploy.

Three things I'd missed by logging only routed endpoints:

1. **Query params I wasn't inspecting**: the PUT carries
   `?excludeScript=true&bindings_inherit=strict`. Despite the name,
   `excludeScript=true` does **not** mean the module is absent — the multipart
   body **always** carried the module (`modules=1`) across first and repeat
   deploys. It is a server-side diff/versioning hint, harmless to us because we
   route on path. Worth knowing, not worth handling.

2. **The "triple PUT" I saw once was retries, not normal behaviour.** It
   appeared only when the receiver 500'd (my S3 backend was down). **wrangler
   retries the script upload on a 5xx** — so the receiver **must be
   idempotent**: a retry after a partial write (some modules stored, pointer not
   yet CAS'd) must converge, never leave a corrupt half-deploy.

3. The subdomain GET/POST tail (enable `workers.dev`) — routed, no-ops for us.

### The retry finding and the version-hash finding are the same fix

Idempotent retry **requires** content-addressed versions. If
`version =
hash(upload)`, each retry computes a _new_ version (non-deterministic
framing), writes a _new_ prefix, and orphans the partial one — retries pile up
garbage. If `version = hash(module contents + normalised metadata)`, a retry
recomputes the _same_ version, re-writes the _same_ idempotent objects, and
CASes the pointer to the same value. **Content-addressing by module content is
what makes wrangler's retries safe** — the two findings are one requirement seen
twice.

## What this establishes

- **wrangler compatibility is real and complete for the deploy path** — a DO
  developer changes two env vars and their existing `wrangler deploy` lands in
  our bucket. Combined with G0.7 (no leaks) and the 9-endpoint surface, the
  wrangler story in [[deployments]] is validated, not asserted.
- **The bucket-as-deploy-store design works**: versioned bundle + CAS pointer,
  exactly as specified, and it means deploys are just objects — a node reads the
  pointer on activation with no control-plane call, so **deploys survive the
  control plane being down** ([[product-shape]]).
- **The receiver is ~230 lines of Rust.** The control plane's deploy half is
  small, which matches the "architecturally thin" reading — most of the work is
  understanding wrangler's format, which is now done.

## Not yet done (the honest edges)

- **Version hashing fix** (above) — required before this is correct.
- **Multi-module** bundles (a worker that imports other files, or ships WASM/
  assets) — only single-module tested. The parser handles N file parts but the
  path hasn't been exercised.
- **Actually running the stored module** — this proves _receive and store_, not
  _execute_. Instantiating the `Counter` class in rusty_v8 from the stored
  bundle is the Stage 2 runtime task and the real proof of DO compatibility.
- **The local shim path** — `p0h` is the `celld.dev` variant (code transits the
  receiver). The no-custody default is the localhost shim ([[deployments]]);
  same parser, different process, not yet built.
- **Migrations semantics** — we capture `new_sqlite_classes` but do nothing with
  the migration _tag_ sequencing (rename/delete class steps). Enough to know
  what to run; not enough to enforce migration ordering.

## Reproducing

```sh
# receiver
cd p0/p0h && S3_ENDPOINT=http://127.0.0.1:9500 cargo run --release
# deploy against it
CLOUDFLARE_API_BASE_URL=http://127.0.0.1:8787/client/v4 \
CLOUDFLARE_API_TOKEN=test CLOUDFLARE_ACCOUNT_ID=acct-test \
  wrangler deploy
```


