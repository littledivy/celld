# Three-node celld cluster on exe.dev: DX field report

2026-07-30. Built a real multi-VM fleet from the shipped v0.0.1 release
artifacts on exe.dev VMs, deployed a novel app (Pollhouse: live polls, one
DO per poll, WebSocket broadcast, alarm auto-close), benchmarked it, and
used it from a browser. Cluster: `fable-celld-n{1,2,3}.exe.xyz` plus
`fable-celld-minio.exe.xyz` (tag `fable-celld-cluster`; remove with
`ssh exe.dev rm`). The app: <https://fable-celld-n1.exe.xyz>.

## Topology that worked

exe.dev VMs are NAT-isolated (no shared private network, no inbound ports,
identical `10.42.0.42` addresses) and the HTTPS proxy is TLS-only,
Host-routed, one public port per VM. celld's peer protocol is plain HTTP,
so peers cannot dial each other's proxies directly. The working overlay:

- Storage: MinIO on its own VM, public proxy port — every node and the
  deploying laptop reach it as a normal https S3 endpoint. No mesh needed.
- Peers: each node runs nginx with one loopback-alias listener per peer
  (`127.0.0.1N:8001` → `https://fable-celld-nN.exe.xyz`, rewriting Host,
  forwarding WebSocket upgrades), plus `/etc/hosts` names `nN.mesh`.
  `CELLD_ADVERTISE=nN.mesh:8001` is then the same valid string fleet-wide.
  celld's hostname-advertise design carried this without complaint, and
  HMAC peer auth survived two TLS proxy hops untouched.

## What worked well

- The shipped binaries ran unmodified; the fleet formed on first boot
  after config fixes; leases, signed probes, cross-node HTTP routing,
  alarms, hibernatable WebSockets, and live broadcast all behaved.
- `celld deploy` from a laptop against the public MinIO endpoint, entirely
  via `CELLD_BUCKET`/`S3_ENDPOINT` env vars — the 2026-07-30 deploy
  env-var fix, validated in the field.
- The 15-second alarm poll closed itself on schedule with zero attention.

## Benchmarks (2-vCPU/4GB VMs, zero errors in every run)

| path | throughput | p50 | p99 |
| --- | --- | --- | --- |
| DO read, owner-local (50 conns) | 11,417 req/s | 4.2 ms | 9.6 ms |
| DO read, cross-node via mesh (30 conns) | 965 req/s | 27 ms | 79 ms |
| vote write+broadcast, owner-local (16 conns) | 581 req/s | 22 ms | 82 ms |
| public path (laptop → edge → owner) | — | 129 ms | — |

Cross-node latency is dominated by the exe.dev edge round trip the mesh
imposes; on a real LAN expect single digits. Writes look fsync-bound.

## DX/UX issues, ranked

1. **Cross-node WebSocket routing (known v0.0.1 gap) bites hard.** Behind
   any load-balanced ingress, WS upgrades fail for every non-owner node —
   2/3 of connections in this fleet. `limitations.md` mentions it quietly;
   it deserves a loud statement plus guidance (owner-sticky ingress, or
   client retry across nodes).
2. **The peer protocol being plain-HTTP-only forced the entire mesh.** An
   optional TLS peer transport (or docs for exactly this
   nginx-unwrap pattern) would make proxy-fronted fleets — common on
   agent-VM platforms — a config file instead of an afternoon.
3. **installer failure UX**: `curl … | sh` on a VM died with a bare
   `curl: (22) … 404` (repo still internal). The installer should say
   what it failed to fetch and hint at likely causes.
4. **`celld diagnose` run on a fleet node rejects the self-probe**
   ("node … rejected the signed probe") — apparently the probe reuses the
   daemon's own identity and trips anti-impersonation. Diagnose should use
   an ephemeral identity or explain the self-probe case; today it exits
   nonzero on a healthy fleet.
5. **Port-bind interplay**: celld's `0.0.0.0:8000` collides with any
   loopback-alias listener on the same port (mesh first attempt); the
   errors were clear, but a startup hint naming the conflicting bind would
   have saved a restart-limit dance with systemd.
6. **Stale `ops/exe.dev` config**: still used pre-rename `CELLS_*` env
   names months after the `CELLD_*` audit; refreshed alongside this report
   to match the working cluster shape.

## Residual shape

The mesh nginx trusts exe.dev's public proxy, so each node's peer port is
public HTTPS — acceptable here because peer requests are signed,
clock-bounded, and replay-protected, but it is exactly the topology the
README warns about; a production fleet should still prefer a real overlay.

## Addendum: fixes verified on the same cluster (later that day)

All six findings were acted on; the engine fixes were rolled onto the same
fleet from a source-exact build of `main` and re-verified in place.

- **Cross-node WebSockets fixed.** Root cause was not the suspected
  routing gap: the owner signaled WS acceptance by answering the internal
  `/__do` POST with a literal HTTP 101, which standards-compliant
  intermediaries cannot carry (nginx dropped the custom headers). The
  acceptance now travels as 200 + `x-celld-ws-target` and the peer
  protocol bumped to 2. Verified: WS opens through all three ingresses,
  and one vote broadcast reached listeners connected via every node
  through the signed tunnels.
- **Write path 4.6–7.4x faster.** The single-cell write budget was the
  per-commit WAL fsync (SQLite's silent `synchronous=FULL` default;
  measured 1,397µs vs 19µs under `NORMAL` on the same disk). celld now
  sets `NORMAL`, which Litestream's own docs recommend under replication.
  Same node, same DO: puts c=1 856 → 3,928/s; puts c=16 1,526 → 6,591/s;
  full votes (get+put+broadcast) 581 → 4,292/s. The remainder is
  bridge/dispatch, not disk.
- `celld diagnose` is fully green fleet-wide at protocol 2 (the
  self-probe failure was a proxied-502-mislabeled-as-rejection plus a
  cluster nginx hairpin misconfig; both fixed).
- The daemon now verifies Litestream at boot and logs its version; the
  fleet nodes log `version=v0.5.15` on startup.
