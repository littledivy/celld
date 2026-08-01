# Managed Control Plane roadmap

**Status: private foundations exist; managed product is not release-ready,
2026-08-01.**

This roadmap follows the architecture in [`cmcp.md`](cmcp.md). It is separate
from [`first-release-roadmap.md`](first-release-roadmap.md): v0.0.1 ships and is
explained as a standalone engine, without requiring or teasing CMCP.

## What already exists

The private codebase has working vertical slices for:

- Google sign-in, browser activation claims, fleets, environments,
  installations, and revocable control credentials;
- managed R2 bucket/credential provisioning through an isolated provisioner;
- managed + customer-owned bucket enrollment without sending storage secrets
  to CMCP;
- immutable deployment ingestion, history, runtime delivery, and bucket
  publication;
- a per-fleet advisory WebSocket for deployment push and presence;
- cached managed startup while CMCP is blocked;
- shared managed/standalone runtime settings and semantic process tests;
- delayed R2 usage ingestion, anomaly alerts, operator views, soft
  provisioning holds, hard credential containment, and read-only export; and
- private-beta cohort admission bounds.

These mechanisms are useful foundations, but they do not yet compose into a
public product. In particular, delayed storage analytics and operator
containment are not billing, a free-tier hard limit, or a user-facing support
policy.

## Product blockers

### 1. Accounts, teams, and fleet environments

The current single-user-shaped flows need a real collaboration model:

- accounts with durable membership;
- owner/admin, deployer/operator, and viewer roles;
- invites, removal, ownership transfer, and last-owner protection;
- fleet and environment scoped authorization;
- installation and deployment audit history; and
- isolated production, staging, and preview state universes.

Every existing route and state mutation needs an authorization audit against
that model. Do this before billing so subscriptions attach to an account rather
than being retrofitted from a user ID.

**Exit gate:** two users with different roles can inspect one fleet, only the
authorized role can deploy/rotate/revoke, removal takes effect deterministically,
and no environment can address another environment's cells or bucket state.

### 2. Billing and bounded managed storage

Billing is the largest obvious missing product system. Required work:

- versioned rate card and included allowance;
- account subscription/customer lifecycle and durable paid state;
- idempotent, backfillable usage windows;
- reconciliation against provider billing rather than treating analytics as
  invoice authority;
- customer-visible storage/operation/residency usage;
- invoice/credit/refund and webhook replay behavior;
- delinquency, retention, export, deletion, and reactivation policy; and
- a hard maximum liability for any no-card managed-storage offer.

The existing R2 analytics ledger is delayed. It can alert and support a small
verified beta, but it cannot prevent a credential from writing directly to R2
inside the observation window. A public free tier therefore needs recoverable
billing, customer-owned storage, or a provider-enforced per-bucket/token quota.

**Exit gate:** replay, delay, or duplication cannot double bill or lose usage;
the customer can reconcile the charge and leave with their data; the maximum
unbilled liability is quantified and accepted.

### 3. Multi-node fleet operations

Turn the existing presence/deployment slices into an operational product:

- clear live/expired/unknown node-session states;
- direct signed reachability and protocol-skew diagnostics;
- residency, connection, pressure, shedding, alarm, and reconciliation views;
- rolling deploy progress, health stop, and rollback;
- deployment class migration/quarantine warnings;
- environment-specific history and promotion; and
- account-scoped audit events for every mutation.

CMCP observations remain advisory. The dashboard reads ownership and lease
truth from the bucket and must continue to explain that losing the control
socket is not a serving outage.

**Exit gate:** a multi-node fleet keeps serving through a complete CMCP outage,
then the dashboard reconverges without inventing ownership transitions when
the service returns.

### 4. Automatic updates

Build automatic updates only after fleet health and roles exist:

- select an attested public release digest;
- stage without restart;
- canary one node;
- roll with a bounded unavailable count;
- stop on bucket/peer/workload health failure;
- survive CMCP disconnect midway; and
- roll back to the previously installed exact image/binary pair.

Updates need explicit policy, pinning, maintenance windows, and opt-out. They
cannot silently move an alpha fleet because a mutable tag changed.

**Exit gate:** injected node failure, health timeout, protocol mismatch, and
CMCP disconnect each produce a bounded partial rollout with a tested resume or
rollback path.

### 5. GitHub App and preview environments

After ordinary deployment and environments are trustworthy, add the GitHub App
as a convenience layer:

- least-privilege installation and repository selection;
- exact-commit deployment status;
- isolated preview state/credentials/process;
- explicit ingress boundary;
- comment/status updates without secret disclosure; and
- close/retention/garbage-collection policy.

This is a valuable feature, not a prerequisite for either standalone v0.0.1 or
the first invited managed alpha.

### 6. Support and lifecycle policy

A managed launch needs human-operable answers for:

- credential loss and rotation;
- compromised installation or account;
- provider outage and delayed analytics;
- restore/export verification;
- account deletion and legal retention;
- supported versions and forced security upgrades; and
- escalation without giving CMCP serving authority.

The existing containment and export mechanisms are useful only when attached
to a clear policy and customer-visible state.

## Recommended sequence

1. Keep CMCP advancing privately while standalone v0.0.1 is finalized; neither
   track waits on the other's release ceremony.
2. Normalize the account/team/fleet/environment model and audit authorization.
3. Turn the existing provisioning/offline-start path into an invited,
   managed-R2 and BYO alpha.
4. Finish fleet operations and deployment rollback around real multi-node
   lab evidence.
5. Implement account billing and a bounded storage liability model.
6. Add automatic updates behind explicit fleet policy.
7. Open a bounded paid beta.
8. Add the GitHub App and previews once environments and lifecycle cleanup are
   proven.

The order deliberately avoids polishing a dashboard for a single user before
the account and billing subjects are stable.

## Gates that apply to every milestone

- The bucket stays the only runtime authority.
- Managed and standalone settings converge before runtime startup; there is no
  forked ownership or storage implementation.
- Current fleets cold-start and serve with every celld.dev route blocked.
- Presence, telemetry, and billing add no per-request work.
- Commands and usage ingestion are idempotent under delay, duplication,
  reordering, and process death.
- Secrets are redacted and scoped; no browser or database view can recover a
  storage secret after delivery.
- Runtime changes run the public engine tests, private conformance corpus,
  process matrix, and applicable DST schedules.
- Rollouts identify the exact public celld commit and retain a rollback path.
- A managed feature must name the complete standalone/manual boundary rather
  than creating artificial lock-in.

## Release checkpoints

| checkpoint | capability | audience |
| --- | --- | --- |
| A | standalone v0.0.1 and measured multi-node report | open-source users |
| B | account/team model plus managed provisioning and offline start | internal/invited |
| C | multi-node fleet console, deploy history, rollback, BYO parity | invited alpha |
| D | billing, bounded managed storage, lifecycle/support policy | paid beta |
| E | safe automatic updates | opt-in beta fleets |
| F | GitHub App and isolated previews | broader managed launch |

## Non-goals

- hosted customer compute;
- CMCP as cell liveness, ownership, fencing, or alarm authority;
- a request relay or transparent NAT traversal;
- mandatory managed storage;
- hidden standalone limitations designed to force conversion; or
- exact Cloudflare invoice pass-through presented as a stable product price.

Detailed historical milestone checklists and gate records remain recoverable in
Git history. The current contracts live in the focused pages linked from
[`index.md`](index.md), and completed implementation evidence remains in the
append-only [`log.md`](log.md).
