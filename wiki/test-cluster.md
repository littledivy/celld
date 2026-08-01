# Test cluster history

This page originally proposed a four-region cluster before celld had a mature
runtime or lab harness. Its single-box falsification goals were completed or
superseded, and the active multi-node program now lives in:

- [`release-lab.md`](release-lab.md) — executable hill climb, current evidence,
  and red frontiers;
- [`measurement-plan.md`](measurement-plan.md) — measurement method;
- [`spec-sheet.md`](spec-sheet.md) — predicted and measured values; and
- [`global-topology.md`](global-topology.md) — the still-open regional design.

The original proposal is recoverable from Git history. Its lasting gates are:

- adding a node requires no seed list or membership transaction;
- warm local requests perform zero bucket round trips;
- bucket loss causes self-fencing before another writer may take over;
- node loss preserves exact durable ledgers and increments fencing epochs;
- deploys converge without content mixing; and
- every public cost/latency number names its topology and bucket region.

A multi-region experiment is still valuable, but it is a distinct topology
hill. It should follow the same exact-commit and preregistered evidence rules as
the current Vultr lab rather than reviving this old standalone plan.
