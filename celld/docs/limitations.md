# Limitations

The boundaries of the current alpha:

- A fleet runs one application deployment. There is no multi-tenant
  scheduler, account service, managed ingress, or global placement layer.
- Peer HTTP does not terminate TLS. Run the fleet on a private network or
  encrypted overlay, and terminate public TLS in an ingress proxy.
- The fleet bucket is administrative authority. Scope its credentials
  accordingly; celld does not make shared object-store credentials safe.
- Bucket credentials come from the `AWS_*` environment (or explicit managed
  credentials), including instance metadata and web identity tokens. `~/.aws`
  config profiles and SSO logins are not read.
- What celld runs of the Workers platform — the implemented APIs, the deploy
  contract, and what is out of scope (KV, R2, `wrangler.toml`, routes) — is
  documented API-by-API in
  [Cloudflare compatibility](cloudflare-compat.md). Unsupported keys and APIs
  fail loudly; silent gaps are bugs.
- Any node can serve as WebSocket ingress for any cell via the signed peer
  tunnel, but close-code propagation and reconnect edge cases across nodes
  have thinner coverage than same-node sockets; latency-sensitive
  deployments benefit from owner-sticky ingress.
- An outbound Durable Object WebSocket keeps its cell resident and does not
  survive node migration: persist connection intent and reconnect after
  activation. (A Worker's outbound socket dies with its request, as on
  Cloudflare.) A node bounds how much residency outbound sockets may pin.
- Windows is not yet supported. Intel Macs get no prebuilt binaries;
  building from source works.
- Pressure shedding is opt-in until release measurements establish safe
  defaults. New nodes receive cells through ordinary traffic; there is no
  central placement controller.
- Updates are explicit: the installer keeps immutable releases behind one
  `current` pointer, so installing a previous SHA is the rollback. There is
  no unattended update agent.
