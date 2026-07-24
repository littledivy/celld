# Differential conformance: celld vs workerd

**Summary.** ry, 2026-07-23, asked the sharp question: are the test
fixtures in `crates/celld/tests/fixtures/` code that would _actually_
deploy to Cloudflare, or a fiction we invented to pass our own runtime?
The answer is now evidence, not assertion: every fixture is run on
**workerd — Cloudflare's real runtime** — via `wrangler dev --local`,
and its output is compared to celld's output on the identical bytes.
Same code, two engines, byte-identical result. This is the cheapest
strong proof of DO compatibility we have, and it belongs in CI.

## Why `wrangler dev --local` is the right oracle

`wrangler dev --local` (miniflare) runs the **same workerd binary
Cloudflare runs in production**, with real Durable Objects and real
SQLite storage. It is not a mock. So if a fixture behaves identically on
workerd and on celld, the fixture is genuine DO code _and_ celld
reproduces the contract — both claims at once, no Cloudflare account
required.

Two layers, cheapest first:

1. **`wrangler deploy --dry-run`** — wrangler's own schema validation +
   esbuild bundle. Catches a bad `wrangler.jsonc`, a malformed
   `migrations` block, an unknown binding, a build error. Proves the
   _deploy contract_ (wrangler accepts the config). No auth, no upload.
2. **`wrangler dev --local` + hit** — executes the code on workerd.
   Proves _runtime API fidelity_. No auth.
3. (Not done) real cloud deploy + hit — proves only CF's control-plane
   acceptance of the upload and edge routing, neither of which touches
   DO semantics. Low marginal value; needs an account.

## Measured — all four fixtures, 2026-07-23, road-crib

| fixture   | on workerd (`wrangler dev`)                     | on celld            | match |
| --------- | ----------------------------------------------- | ------------------- | ----- |
| `hello`   | dry-run passes; serves                          | serves              | ✓     |
| `counter` | `n` increments; `idFromName().get().fetch()`    | `n` increments      | ✓     |
| `webapi`  | `header:"1, 2"`, `b64:"aGVsbG8="`, URL/atob     | identical JSON      | ✓     |
| `alarm`   | `/arm` → `setAlarm` → `alarm(info)` → `fires:1` | `armed → fires:1`   | ✓     |

`webapi` is the conformance one: `Headers.append` folding to `"1, 2"`,
`TextEncoder`, `btoa/atob`, `URL`/`searchParams` — all match workerd
exactly, which is the return on lifting WPT-conformant Web APIs from
deno3. `alarm` is the one that killed v1; it now behaves identically to
Cloudflare's own runtime.

## This is a CI check ([[ci]])

The `agents`-suite run is the heavy Tier-2 gate. This is the light
Tier-1 version and should run on every PR: **for each fixture, assert
`workerd_output == celld_output`.** It is a binary assertion (§"guards
against invisible failure" shape), cheap (`wrangler dev` boots in
seconds), and it catches the highest-value regression there is — celld
silently diverging from the runtime it claims to clone. Divergence is
exactly the heisenbug class [[do-migration]] warns about: code that
passes our tests but breaks on real Cloudflare, or vice versa.

The fixtures double as the seed of a conformance corpus: every DO API we
add gets a fixture that must produce identical output on both engines
before the capability counts as done.

## Sources

`wrangler` 4.114.0 `dev --local` (workerd/miniflare) on road-crib,
2026-07-23, against `crates/celld/tests/fixtures/{hello,counter,webapi,
alarm}`. Cross-ref [[ci]], [[do-migration]], [[deployments]] (the deploy
contract these fixtures exercise).


