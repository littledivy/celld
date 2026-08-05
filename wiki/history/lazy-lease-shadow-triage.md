*Historical, 2026-07-25. Superseded by [dst](../designs/dst.md) — the shadow
oracle now lives in `tests/dst`.*

# Lazy-lease shadow triage

Lazy node leases cannot become the default merely because the deterministic
model and local process tests pass. The rollout must first observe real
managed lifecycles while the existing continuous bucket lease remains
authoritative, retain every candidate decision, and turn anything new into a
permanent simulator case.

This mechanism is advisory from end to end. It cannot acquire, renew, release,
or fence a lease; route a request; change ownership; or keep a node alive.
Losing CMCP loses only the observation channel. The bucket-backed continuous
lease remains unchanged.

## Runtime record

`CELLS_LAZY_NODE_LEASE=shadow` keeps continuous renewal enabled. When the lazy
lifecycle would first release an idle lease, `celld` records the exact model
input and expected decision:

- a monotonically increasing process-local sequence;
- observation time;
- mode, active/serving cell counts, idle and linger durations;
- whether a lease exists and the monotonic time since success/renewal;
- TTL and the pre-decision shadow-report flag;
- proposed shadow release plus the continuous authority action (`hold`,
  `renew`, `fence`, or `no_lease`).

The record shape intentionally matches the golden corpus in
`tests/dst/src/lazy_shadow.rs` (migrated out of the retired p0f driver; the
corpus now validates the real `celld_logic::lease::decide`). The runtime retains
the latest eight decisions and repeats them over its authenticated presence socket.
CMCP deduplicates by fleet, node session, and sequence. This makes reconnects
and Durable Object restarts replay-safe without adding an acknowledgement or
another runtime task.

The buffer is deliberately bounded. If it evicts a record, `celld` reports a
cumulative dropped count. CMCP preserves that as a separate gap. A gap is not
silently treated as success even if the evicted record may have reached CMCP
earlier; that node session cannot count toward the bounded soak.

The ordinary presence message limit is 16 KiB and the decision list is capped
at eight before decoding. No decision is collected unless shadow mode is
explicitly enabled. Recording happens on the lease-renewal task, never on the
request path.

The fixed-host regression gate still measures this cold state. Its first
layout inserted the replay mutex between existing authoritative lease fields
and was rejected after a 6.8% direct-DO median drop. The accepted layout keeps
the advisory buffer after every authority field, preserving their established
offsets. Interleaved parent/candidate measurements were +4.9% hello, -1.6%
direct DO, +0.1% small JSON, and -0.5% large JSON, with matched latency/RSS and
zero bucket operations during load. See [[http-performance]].

## CMCP intake

Migration `0014_lazy_lease_shadow_triage.sql` adds two advisory tables:

- `lazy_lease_shadow_events` stores idempotent pending decisions and their
  eventual corpus-case link;
- `lazy_lease_shadow_gaps` stores any replay-buffer overflow.

The fleet presence Durable Object inserts new sequences with `INSERT OR
IGNORE`, remembers the high-water mark in memory, and retries safely after a
restart. A D1 failure is logged and swallowed; the runtime keeps repeating its
bounded history and serving is unaffected.

The exact-allowlisted operator page shows pending decisions and gaps. An
operator may mark a decision complete only after entering the name of an
already committed simulator corpus case. The transition is same-origin,
replay-safe, and audited as `lazy_lease_shadow_corpus_added`. It changes no
fleet, bucket, installation credential, presence, lease, or ownership state.

A gap can leave the open queue only when the operator types the invalidated
node session and records a distinct fresh replacement session. That
same-origin transition is audited; it does not claim the missing decisions
were recovered. A later increase in the original session's dropped counter
reopens the blocker automatically.

The operator acknowledgement is a human assertion, not an automatic proof
that a git commit exists. Review must compare the displayed snapshot and
expected result with the named JSON case before submitting it.

## Required canary procedure

1. Apply migration `0014` and deploy the CMCP reader before deploying a
   reporting runtime.
2. Select an internal or explicitly allowlisted managed fleet with at least
   two nodes. Set `CELLS_LAZY_NODE_LEASE=shadow`; do not set it to `on`.
3. Exercise activation, durable hibernation, alarms, host-held WebSockets,
   process restart, CMCP disconnect, and ordinary idle/reactivation cycles.
4. For every pending observation, add its snapshot and expected result to the
   versioned private corpus, run the simulator and hidden release gate, commit
   the case, and only then link that case on the operator page.
5. If a gap appears, invalidate that node session's soak contribution,
   investigate the event rate or control outage, and restart the affected
   portion with a fresh node session. Record the replacement on the operator
   page. Missing decisions must never be reconstructed by assumption.
6. Run at least seven consecutive days after the last corpus addition or gap,
   with two concurrently available nodes and at least one planned restart and
   CMCP outage. The window passes only with zero pending events, zero gaps in
   contributing sessions, no unexpected self-fence or overlapping owner, the
   hidden deterministic gate green, and request-path performance inside the
   accepted baseline.

Any new observation pauses the clean window until its corpus case lands. Any
gap resets the affected session's window. Removing the shadow environment
setting is the immediate rollback; because continuous leases stayed
authoritative, rollback does not transfer ownership or interrupt serving.

## What this does not prove

The intake and operator queue make evidence loss and untriaged decisions
visible. They do not complete the seven-day soak, prove provider behavior by
themselves, or authorize lazy release. `CELLS_LAZY_NODE_LEASE=on` remains
experimental and off by default until the roadmap's full canary and
performance gates are recorded.
