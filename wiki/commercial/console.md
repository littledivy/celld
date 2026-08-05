# Console

The commercial console is a read-mostly lens on the customer's bucket plus
an opt-in outbound channel from their nodes — Tailscale's business shape
(data plane yours, pane of glass ours) on a cleaner architecture, because
in Cells the bucket already is the control plane. Everything the console
needs exists in the bucket in a documented format: node leases, ownership
records with full epoch history (a migration audit trail), LTX streams,
and config objects. The full design is
[`console-design.md`](console-design.md).

## Connection modes

- **Bucket-credential (zero-touch):** the customer grants a scoped
  read-only credential and the console renders the whole fleet with no
  celld change, no inbound hole, no agent. The MVP works against a bucket
  whose nodes have never heard of the console.
- **Connected (opt-in):** an org token in celld config opens an outbound
  WebSocket from each node, adding log tail, streaming metrics, and
  sub-second command RTT. No inbound access ever.

Management actions work through the bucket: drain, quota edits, and canary
upgrades are CAS-written command/config objects that nodes already watch.
Console down means the fleet is fine and the CLI still works against the
bucket. The console never routes requests, holds leases, sits in an
activation path, or stores cell data; its own application state runs on
cells.

## Feature pillars (by willingness to pay)

1. **Verify — the differentiated pillar.** Continuous restore drills:
   console-operated runners restore cells from the customer's bucket on
   schedule, run integrity checks, and produce signed attestation reports
   ("all 48,211 cells recoverable as of date, p95 restore 210 ms") — an
   exportable compliance artifact that the DST harness makes credible.
   Plus a PITR browser with a per-cell timeline slider and a
   fork-to-staging button. Nobody else in the category can sell this
   sentence.
2. **Observe.** Fleet overview, cell explorer (search, size, last-active,
   owner, migration history), upcoming-wakes timeline (the alarm schedule
   is visible state), storage analytics, and a cost lens.
3. **Operate.** Node drain/decommission, fleet-wide quota and spend-cap
   editing, egress allowlists, upgrade canary orchestration, and alert
   rules to Slack/PagerDuty.
4. **Govern (enterprise).** SSO/SCIM, RBAC over fork/restore of production
   cells, operator audit log, multi-org.

## OSS boundary

celld ships excellent local introspection free forever: `celld status`,
single-cluster CLI views, and a documented bucket layout anyone can script
against — the layout is the console's API and must stay versioned and
stable. Paid is the fleet dimension (multi-cluster, teams, RBAC), the time
dimension (history, trends, alerting), and the trust dimension (signed
attestations). Someone will eventually build a Headscale-equivalent OSS
console; the answer is Tailscale's: be the convenient, hosted, attested
one. **Never move capability out of celld to defend the console.**

## Pricing shape

Free: one cluster, small fleet, short history, manual drills. Team:
per-cluster plus an active-cell band; alerting, full history, scheduled
drills. Enterprise: self-host license, SSO/RBAC/audit, the signed
attestation SKU, bundled support/SLA. The fraud surface is near zero;
nothing here is resellable compute.

## What actually shipped

The deployed CMCP console is the seed of the Observe pillar:
[`control-plane/html.ts`](../../control-plane/html.ts) renders the
customer console around nodes, cells, deploy, and system, and
[`control-plane/explorer.ts`](../../control-plane/explorer.ts) is a
per-cell SQLite explorer. Verify, Operate, and Govern are unstarted. The
console's two cheap requirements on celld — a versioned documented bucket
layout, and bucket-resident node-watched config/command objects — should
be honored in engine work now so "manage through the bucket" stays native
rather than retrofitted.
