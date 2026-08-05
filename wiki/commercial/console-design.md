# Console design record

*Historical, 2026-07-24. The distilled current position is [console.md](console.md).*

## Original: Cells Console — shape

One sentence: a multi-tenant web product that is a READ-MOSTLY LENS on the
customer's bucket plus an opt-in outbound channel from their nodes — Tailscale's
business shape (data plane yours, pane of glass ours) on an even cleaner
architecture, because in cells the bucket already IS the control plane.

## The core insight

Everything the console needs to show already exists in the bucket in a
documented format: node leases (who's alive), ownership records (which cell
lives where, with full epoch history = a migration audit trail), LTX streams
(sizes, growth, compaction health, PITR timelines), config objects (quotas,
egress allowlists). So:

- **Connection mode 1 — bucket-credential (zero-touch)**: customer grants a
  scoped read-only credential (AWS external-ID role assumption / R2 or Tigris
  scoped token). Console renders the whole fleet WITHOUT any change to celld,
  any inbound firewall hole, or any agent. The MVP works against a bucket whose
  nodes have never heard of the console.
- **Connection mode 2 — connected (opt-in)**: `console: <org-token>` in celld
  config opens an OUTBOUND wss from each node (Tailscale/ Buildkite pattern — no
  inbound access ever). Adds the live niceties: log tail, streaming metrics,
  sub-second command RTT.
- **Management actions work through the bucket**: drain node, edit quotas,
  trigger canary upgrade = console CAS-writes command/config objects that nodes
  already watch. Console down ⇒ fleet fine; commands still possible via CLI
  against the bucket. The two permanent guardrails hold by construction: never
  load-bearing, never required.

## Feature pillars (in order of willingness-to-pay)

1. **Verify — the differentiated pillar.** Continuous restore drills:
   console-operated runners restore cells from the customer's bucket on
   schedule, run integrity checks, and produce SIGNED ATTESTATION reports ("all
   48,211 cells recoverable as of date, p95 restore 210ms") — an exportable
   compliance artifact (SOC2 evidence) that the DST harness makes credible. PITR
   browser with a per-cell timeline slider; fork-to-staging button. Nobody else
   in the category can sell this sentence.
2. **Observe.** Fleet overview (clusters, nodes, lease health), cell explorer
   (search, size, last-active, owner, migration history), upcoming-wakes
   timeline (the alarm schedule is visible state!), storage analytics (biggest
   cells, growth, compaction lag), cost lens (bucket-op spend and awake-density
   — the DESIGN.md operator economics, productized as a live dashboard).
3. **Operate.** Node drain/decommission, fleet-wide quota and spend-cap editing,
   egress-allowlist management, upgrade canary orchestration (drain →
   conformance watch → proceed), alert rules (lease flapping, replication lag,
   hibernation-blocked cells, error rates) → Slack/PagerDuty.
4. **Govern (enterprise).** SSO/SCIM, RBAC (who may fork/restore prod cells),
   audit log of operator actions, multi-org.

## What the console NEVER does

Route requests, hold leases, sit in any activation path, or store cell data (it
reads the customer's bucket; drill artifacts are written back to the customer's
bucket). Its own application state runs ON cells — dogfooding as the credibility
demo.

## OSS boundary (keeps the tool lovable)

celld ships excellent LOCAL introspection free forever: `celld
status`,
single-cluster CLI/TUI views, a documented bucket layout anyone can script
against. Paid = the FLEET dimension (multi-cluster, teams, RBAC), the TIME
dimension (history, trends, alerting), and the TRUST dimension (signed
attestations). Someone will eventually build a Headscale-equivalent OSS console;
Tailscale's answer (be the convenient, hosted, attested one) is the answer.
Never move capability out of celld to defend the console.

## Pricing shape

- Free: 1 cluster, small fleet, 7-day history, manual drills.
- Team: per-cluster/mo + active-cell band; alerting, full history, scheduled
  drills.
- Enterprise: self-host console license, SSO/RBAC/audit, signed attestation SKU,
  bundled support/SLA (DESIGN.md money path 3).
- Fraud surface ~zero throughout: nothing here is resellable compute.

## Sequencing

Console is a post-M4 product (needs fleets to exist), but it lands TWO
requirements on celld now, both cheap: (1) the bucket layout is a versioned,
documented, stable format — it is the console's API; (2) config/command objects
(quotas, drain, allowlists) are bucket-resident and node-watched from day one,
so "manage through the bucket" is native, not retrofitted. Because mode 1 needs
zero celld changes, the console MVP is itself a small, independently shippable
product (read bucket → render fleet) — buildable by agents against the
simulator's generated buckets before a single real customer exists.

## Open questions

- Bucket-credential reluctance: RESOLVED for CMCP customers (we hold the
  bucket — DESIGN.md money path 2, ry 2026-07-16); remains for BYO-bucket
  consoles → "reporter mode" (nodes push snapshot summaries outbound) if
  demanded.
- Drill runners execute restores on OUR infra (small, ours, fixed cost — this is
  running our own service, not selling compute); at enterprise scale, offer
  customer-side runners with our signer.
- Console self-hosted build: same binary discipline as celld or a separate
  licensed artifact? Lean: licensed build of the same app.


