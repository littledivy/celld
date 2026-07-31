# Cells v2 — Plan of action

2026-07-22. Zero → shipped service. Grounded in `wiki/`; predictions and
tolerances in `wiki/spec-sheet.md`; methodology in `wiki/measurement-plan.md`.

> **Execution status — 2026-07-24.** This remains the forward plan, not a
> completed-stage checklist. Stage 0 produced measured results, and the active
> prototype now spans parts of Stages 2–4: raw-`rusty_v8` Worker execution,
> SQLite storage and alarms, Litestream restore, multi-node dispatch,
> hibernatable WebSockets, streaming, and real Agents/Dactyl compatibility.
> Stage 1's production core and deterministic simulator, several numeric stage
> gates, migration, packaging, and release work remain open. Development
> intentionally jumped ahead to retire runtime-compatibility risk early.

> **The overarching gate is [north-star](north-star.md):** an agent given
> *"create me a vite chat room app, deploy with celld.dev and exe.dev"*
> reaches a working deployment unaided, bar one human click. Stage gates
> below measure the engine; that sentence measures whether any of it is
> usable.

**Rule for every stage: the gate is a number, not a judgement.** A stage is done
when its measurements land inside the tolerances below. Anything outside is
falsification — correct the wiki page named, then decide whether to proceed.

---

## Technology choices

| component                                                       | language / tech                                                                | notes                                                                                       |
| --------------------------------------------------------------- | ------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------- |
| `store` — CAS trait, S3/R2/Tigris/file impls, conformance suite | **Rust**                                                                       | `aws-sdk-s3` (native `If-Match`/`If-None-Match`), `tokio`                                   |
| `core` — lifecycle state machines                               | **Rust, sans-IO**                                                              | no I/O deps; enforced by a build check                                                      |
| `sim` — deterministic simulation                                | **Rust**                                                                       | custom scheduler over the CAS-KV + clock traits; `turmoil` for network faults               |
| `host` — JS runtime embed                                       | **Rust + raw `rusty_v8`**                                                       | settled; owns the event loop and DO semantics (`wiki/runtime-choice.md`)                    |
| cell storage                                                    | **SQLite via `rusqlite`** (bundled, static)                                    | WAL mode, one DB per cell                                                                   |
| replication                                                     | **litestream 0.5.x** (Go sidecar) → own LTX writer in Rust if Stage 0 fails it | risk register: `wiki/litestream-05.md`                                                      |
| `gateway` — HTTP/WS, proxy, redirect                            | **Rust**, `axum` + `hyper`                                                     | plaintext HTTP; TLS only outbound                                                           |
| `celld` — the binary                                            | **Rust**, static musl via `cargo-zigbuild`                                     | single artifact, no runtime deps                                                            |
| `cli` — `cells`                                                 | **Rust**                                                                       | includes the local wrangler-API shim                                                        |
| client SDK                                                      | **TypeScript**, published to npm                                               | `@cells/sdk`                                                                                |
| `CellExport` (DO migration)                                     | **TypeScript** Worker class                                                    | runs in the customer's account                                                              |
| control plane API + console                                     | **TypeScript on Cloudflare Workers + D1**                                      | closed-source `celld.dev` sibling project; Google OAuth                                     |
| landing page + docs                                             | **React + Vite**, statically rendered with Deno                                | the spec sheet _is_ the marketing                                                           |

**Providers.**

| purpose                 | provider                                                                        |
| ----------------------- | ------------------------------------------------------------------------------- |
| us-west / eu-west nodes | **Hetzner** (Hillsboro OR, Falkenstein DE) — CX22/CX32/CX52                     |
| tokyo / sydney nodes    | **Vultr** (no Hetzner APAC presence)                                            |
| primary bucket          | **Cloudflare R2** — CAS support, zero egress (mandatory for multi-region)       |
| conformance matrix      | **AWS S3**, **Tigris**, **GCS**, local `file://`                                |
| control plane hosting   | **Cloudflare Workers**                                                          |
| geo-DNS                 | Cloudflare DNS                                                                  |
| billing                 | **Stripe Billing** first; **Orb** only when usage metering exists (see Stage 7) |
| error/uptime            | self-hosted on cells once it works; Sentry before that                          |

---

## Stage 0 — Falsification (1–2 weeks)

**No celld is written in this stage.** Off-the-shelf litestream, a bare runtime
harness, and wrangler. Any of these can kill or reshape the project for the cost
of one VM.

Build: `p0-litestream` (bash + Rust writer), `p0-isolates` (Rust harness, two
arms), `p0-wrangler` (a stub HTTP server + firewall rules).

| gate     | measurement                                          | pass                       |
| -------- | ---------------------------------------------------- | -------------------------- |
| **G0.1** | litestream idle bucket ops per DB per hour, N=10,000 | **== 0** (per cell; fleet adds O(1)/wake-tick since 2026-07-25, [[alarms]]) |
| G0.2     | litestream RSS per DB at N=10,000                    | ≤ 500 KB                   |
| G0.3     | litestream startup to steady, N=10,000               | ≤ 300 s                    |
| G0.4     | isolate dRSS/dN, 100 KB retained heap                | ≤ 100 MB                   |
| G0.5     | isolates live in one process before failure          | ≥ 100                      |
| G0.6     | RSS after 10,000 hibernate/wake cycles               | ≤ 110% of baseline         |
| G0.7     | `wrangler deploy` with `api.cloudflare.com` blocked  | **zero** escaping requests |

**Decision output**: the implementation ultimately selected raw `rusty_v8`
instead of either proposed arm. It provides runtime control without workerd's
embedding cost or `deno_core`'s event-loop constraints.

**Failure branches**: G0.1 non-zero ⇒ write our own LTX writer in Rust (+4–6
weeks, and the idle-cost story needs rewriting). G0.4/G0.5 materially bad ⇒
rewrite `wiki/do-cost-crossover.md`, `wiki/pricing.md`, `wiki/market-size.md`
before proceeding. G0.7 leaks ⇒ wrangler compatibility becomes shim-only.

---

## Stage 1 — Core + simulation (3–4 weeks)

Crates: `store`, `core`, `sim`. Every line survives into everything later.

| gate | measurement                                                                                            | pass                                                                     |
| ---- | ------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------ |
| G1.1 | randomized schedules with fault injection (412/409 races, ABA ETags, clock skew, crash at every await) | **≥ 10⁷ runs, zero exactly-once violations, zero lost committed writes** |
| G1.2 | `celld check-bucket` conformance                                                                       | passes on R2, S3, Tigris, GCS, `file://`                                 |
| G1.3 | `core` purity                                                                                          | zero I/O dependencies (build-enforced)                                   |

---

## Stage 2 — Single-node celld (4–6 weeks)

Crates: `host`, `gateway`, `celld`. SQLite + replication + hibernation + alarms

- the local waker.

| gate     | measurement                      | pass                                             |
| -------- | -------------------------------- | ------------------------------------------------ |
| **G2.1** | bucket ops during a warm request | **== 0**                                         |
| G2.2     | warm request p50                 | ≤ 5 ms                                           |
| G2.3     | cool activation p50, same region | ≤ 400 ms                                         |
| G2.4     | hibernated cells on one 8 GB box | ≥ 5,000 (ceiling measured ~6k, litestream RSS-bound; alarm-bearing cells count since 2026-07-25) |
| G2.5     | resident cells on one 8 GB box   | ≥ 60                                             |
| **G2.6** | LTX PUTs/cell/hour vs write rate | **flat above the sync cap** (bounded-cost claim) |

G2.6 is the one that decides whether `wiki/pricing.md` persona D survives.

---

## Stage 3 — Multi-node + SDK (4–6 weeks)

Ownership handoff, proxy/redirect, `linger`, LRU shedding, `@cells/sdk`,
fork/PITR.

| gate     | measurement                                           | pass                                            |
| -------- | ----------------------------------------------------- | ----------------------------------------------- |
| G3.1     | failover: SIGKILL → cell served elsewhere             | p99 ≤ 60 s                                      |
| **G3.2** | committed-write loss over 1,000 random kills          | **== 0**                                        |
| G3.3     | partitioned node                                      | self-fences ≤ TTL; epoch increments on takeover |
| G3.4     | split brain across 10⁶ simulated + 10³ real takeovers | **== 0**                                        |
| G3.5     | new node absorbs load from a saturated node           | shedding demonstrably works                     |

---

## Stage 4 — Compatibility + migration (3–4 weeks)

CF API subset, local wrangler shim, `CellExport`, `cells migrate`.

| gate     | measurement                                      | pass                                                 |
| -------- | ------------------------------------------------ | ---------------------------------------------------- |
| **G4.1** | `cloudflare/agents` own test suite against celld | **≥ 90% pass**, every failure triaged and documented |
| G4.2     | `wrangler deploy` end-to-end                     | works; zero leaks (re-run G0.7)                      |
| G4.3     | migrate a real DO namespace                      | checksums match source; source tombstoned            |

G4.1 below ~75% ⇒ the migration promise is a reimplementation project; re-plan.

---

## Stage 5 — Four-region cluster (1–2 weeks)

Hetzner us-west + eu-west, Vultr tokyo + sydney, R2 bucket in us-west. ~$112/mo.

| gate | measurement                | pass                                                            |
| ---- | -------------------------- | --------------------------------------------------------------- |
| G5.1 | measured latency table     | every row inside `spec-sheet` min–max, or the page is corrected |
| G5.2 | 30-day cost reconciliation | counter-computed vs invoiced within **5%**                      |
| G5.3 | node join                  | byte-identical command, ≤ 60 s to serving                       |
| G5.4 | 4-region warm request      | still zero bucket ops                                           |

---

## Stage 6 — Control plane MVP (3–4 weeks)

Cloudflare Workers + D1 at `console.celld.dev`, with Google OAuth. Console
(fleet, cells, alarms, stuck fibers, version skew), deploy history + rollback,
node connections. (The "hosted waker" is dead: the waker is in-engine,
[[alarms]].) The closed-source implementation lives in the
separate `celld.dev` repository; the Rust workspace retains only the open
local deploy shim.

| gate     | measurement                               | pass                                        |
| -------- | ----------------------------------------- | ------------------------------------------- |
| **CP-3** | celld.dev blocked at firewall             | **zero** impact on serving, deploys, alarms |
| CP-1     | node→CP bytes/hour idle                   | ≤ 50 KB                                     |
| CP-2     | node telemetry required to render console | **0 fields**                                |
| CP-4     | LTX read with CP credentials              | denied                                      |
| CP-5     | reconnect after CP restart                | jittered, no synchronised storm             |
| CP-6     | deploy nudge → all nodes                  | ≤ 60 s                                      |

---

## Stage 7 — Go to market (2–3 weeks, slim)

**Landing page** (Fresh, static): one-sentence pitch, `curl | sh` above the
fold, the **public spec sheet with measured tolerances** — including misses —
and an interactive cost calculator that takes cells / duty cycle / write rate
and outputs cells-vs-DO. The calculator is the pitch; it is checkable
arithmetic, which is the strongest form the argument takes.

**Docs**: quickstart, the two-node guide, the Tailscale recipe, migration guide,
the trust-boundary warning (plaintext HTTP), `check-bucket` matrix.

**Billing**: build the resident-cell-time meter and replay-safe CMCP usage
ledger first (`wiki/pricing.md`). The published optional-control-plane rate is
`$0.01` per 30-day resident cell-month; the proposed executable crossover is
a two-cell-month monthly account allowance. Stripe can collect a first linear
usage invoice. The previous condition for evaluating Orb is now satisfied:
resident cell-time is a real usage dimension. Shadow Orb and Stripe for at
least two billing periods, reconcile from the internal ledger, and choose Orb
only if its quote and correction/versioning value justify it—especially once
managed storage adds more metrics. Billing remains off the serving and
ownership paths.

**Launch**: OSS repo public with the sim harness and seeds, one flagship demo
agent, HN/Discourse post led by the spec sheet and the migration tool.

| gate | measurement                                  | pass                                           |
| ---- | -------------------------------------------- | ---------------------------------------------- |
| G7.1 | external adoption — users we did not recruit | ≥ 1 fleet migrated by a stranger               |
| G7.2 | install success on a clean box               | ≥ 95% across Debian/Ubuntu/Fedora/Amazon Linux |

---

## Repository maintenance debt

- [ ] Rename `tests/cmcp/` to a runtime-oriented name. It contains the private
  standalone, managed, deploy, replication, and runtime-mode integration
  corpus; the current path incorrectly suggests that standalone `celld`
  behavior depends on CMCP. Preserve the private/public test boundary and
  update release scripts and CI references atomically when doing the rename.

---

## Timeline

| stage                | weeks | cumulative                |
| -------------------- | ----- | ------------------------- |
| 0 Falsification      | 1–2   | 2                         |
| 1 Core + sim         | 3–4   | 6                         |
| 2 Single node        | 4–6   | 12                        |
| 3 Multi-node + SDK   | 4–6   | 18                        |
| 4 Compat + migration | 3–4   | 22                        |
| 5 Cluster            | 1–2   | 24                        |
| 6 Control plane      | 3–4   | 28                        |
| 7 GTM                | 2–3   | **~31 weeks (~7 months)** |

Stages 5 and 6 can overlap. The estimates remain planning inputs rather than a
forecast from the current prototype date.

---

## Explicitly not in this plan

Multi-tenancy; TLS termination; static assets; KV/D1/Queues emulation; a routing
plane or tunnels; cross-region consensus; pgwire; self-serve compute of any
kind. Each was considered and rejected on the record in `wiki/`.

## Kill criteria (pre-committed)

- Stage 0 G0.4/G0.5 catastrophic (density ≥ 3× worse than the 100 MB max) with
  no path to improvement ⇒ **stop**; the cost thesis is the product.
- Stage 4 G4.1 below 75% _and_ workerd embedding also infeasible ⇒ re-scope to a
  library (`designs/design-b-library.md`) rather than a DO-compatible runtime.
- Stage 7 + 3 months with no external adoption ⇒ archive with the wiki intact
  (the standing criterion in `designs/comparison.md`).

