# compose

A local [celld](https://celld.dev) playground: MinIO as the S3 bucket, a
one-shot deploy of a small Durable Object worker, two celld nodes, and an
nginx gateway that round-robins across them. Adapted from
[connyay/celld-compose](https://github.com/connyay/celld-compose) by
Connor Hindley.

The deployed worker is a **Rust Durable Object** (`worker-rs/`), built
with [workers-rs](https://github.com/cloudflare/workers-rs) and compiled
to Wasm — see [the WebAssembly docs](../../docs/wasm.md). The original JS
worker is in `worker/` — point the `deploy` service's volume back at it
to compare.

Build the Rust worker first (needs `rustup target add
wasm32-unknown-unknown` and `cargo install worker-build`):

```sh
(cd worker-rs && worker-build --release)
```

Then bring the stack up (the first build compiles celld from the
repository source, which takes a while):

```sh
docker compose up --build
```

Startup order: MinIO → `create-bucket` makes the `cells` bucket →
`deploy` runs `celld deploy` on the mounted worker → the `celld`
replicas start → `gateway` serves them on port 8080.

The `celld` service is a scalable replica set. Compose gives every replica
the same DNS name, so each one advertises its own container IP
(`hostname -i`) instead — that address is what peers and the gateway's
target node use to forward a request to whichever node owns a cell. Each
replica also gets its own anonymous work-dir volume; only the bucket is
shared. Scale it live:

```sh
docker compose up -d --scale celld=3
```

Inspect the fleet (node leases, peer probes, resident cell counts):

```sh
docker compose run --rm deploy diagnose \
  --bucket s3://cells --endpoint http://minio:9000 --region us-east-1
```

Try it:

```sh
curl http://localhost:8080/c/hello   # {"lang":"rust","n":1,"name":"hello"}
curl http://localhost:8080/c/hello   # n increments — state lives in the cell
curl http://localhost:8080/c/other   # a different cell, its own counter
```

The MinIO console is at http://localhost:9001 (minioadmin / minioadmin) —
browse the `cells` bucket to see deployments, SQLite replicas, and leases.

After editing `worker-rs/`, rebuild the Wasm, redeploy, and restart the
nodes:

```sh
(cd worker-rs && worker-build --release)
docker compose run --rm deploy
docker compose restart celld
```

After a node restarts or dies, a cell it owned can briefly return
`DurableObjectRoutingError` while its lease in the bucket expires; another
node then takes ownership, restores the cell's SQLite replica from the
bucket, and the counter resumes where it left off. Try it:

```sh
docker kill celld-compose-celld-1   # or -2, whichever owns your cell
curl http://localhost:8080/c/hello  # recovers within a few seconds
```

Reset everything, including cell state:

```sh
docker compose down -v
```
