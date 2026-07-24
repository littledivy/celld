# Rivet

**Summary.** Rivet (rivet.dev, formerly rivet.gg) is the most direct competitor:
open-source "Actors" positioned as "Infrastructure for the agentic era," with
RivetKit (library), agentOS (agent runtime), and Rivet Cloud (managed). By
mid-2026 they have converged on the exact positioning Cells v2 would take:
agents need "state, identity, durability" plus "file system, shell, tools."
Their architecture differs in a load-bearing way: actors run INSIDE your
existing Node/Bun backend, and state backends are Postgres / filesystem /
FoundationDB — i.e., a database dependency, not bucket-as-spine.

## Facts

- Product: Rivet Actors — durable stateful compute co-located with your
  Node.js/Bun backend; workflows, queues, scheduling, WebSockets. Self-host as a
  single Rust binary or Docker container; backends: Postgres, filesystem, or
  FoundationDB. Rivet Cloud is the managed tier. Explicitly markets against
  Durable Objects. [1]
- Positioning (mid-2026): "Infrastructure for the agentic era"; agents need a
  full OS-like environment — state, identity, durability, file system, shell,
  tools. Emphasizes on-prem/VPC and compliance as advantages vs Cloudflare. [1]

## Inferences

- Rivet validates demand (someone is funding/building exactly this) and crowds
  the "open-source DO" tagline. Differentiation for Cells must therefore be
  architectural, not positional:
  - **Bucket-as-spine vs database-as-spine.** Rivet self-host at scale means
    operating Postgres or FoundationDB — precisely the ops burden Cells avoids.
    "N stateless nodes + your S3 bucket" is a fundamentally lighter story, and
    BYO-bucket portability (hosted ↔ self-host against the same bucket) is not
    something a Postgres/FDB-backed design can offer cleanly.
  - **Library-in-your-backend vs runtime.** RivetKit rides inside an existing
    Node process — easy adoption, but tenancy/isolation is whatever your backend
    is. Cells' isolate runtime is a security boundary, enabling true
    multi-tenancy ([[isolate-multitenancy]]).
- Their "full OS without sandboxing" framing conflicts with multi-tenant
  security; watch how agentOS resolves it.

## Open questions

- License (source-available vs OSI?), funding, traction, cloud pricing.
  (Research pending.)

## Sources

- [1] https://www.rivet.dev/ (fetched 2026-07-16; rivet.gg 301s here)


