# ActorState I/O-context case ledger

Upstream:
`src/workerd/api/actor-state-iocontext-test.c++` at
`191a27f941300dd8956f2afeb66c10a651108c0b`.

The upstream suite corrupts a V8 structured-clone value and verifies that the
deserialization error includes the actor identity supplied by Workerd's
`IoContext`. Cells performs storage reads only through a cell-scoped
`DurableObjectState`; its canonical identity is the routing scope
`<class>:<id>`.

- `[x]` portable behavior is asserted against Cells
- `[~]` Workerd-only construction cannot occur in Cells

- [~] `no actor specified` — Cells does not expose actor storage without an
  activated cell scope, so there is no storage read with an absent actor ID.
- [x] `actor specified with string id` — a corrupt V8 value throws an actor
  storage deserialization error containing the canonical string scope and
  storage key.
- [x] `actor specified with ActorId object` — namespace IDs are reduced to the
  authenticated canonical scope before dispatch. The same corruption test
  verifies that this object-derived identity is retained in the error.

All 3 upstream cases are classified.


