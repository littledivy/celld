# Launch tweet

The announcement post, recorded here so the wording is reviewed before it
is sent and so the claims in it stay tied to what the product does. See
[[amplification]] for the accounts and posts to engage after it
goes out, and [[cold-review-1]] for the outside read of the landing page
the tweet points at.

## Draft, 2026-08-04

Attachments: the "key characteristics" table and the cost chart from the
landing page, as images.

> Introducing celld: a self-hosted, distributed Durable Objects and
> Workers implementation
>
> - celld = V8 + SQLite + LTX + S3 + Tokio
> - uses exactly the Cloudflare Workers/DO JavaScript APIs
> - order of magnitude cheaper at scale
> - writes are durable before they're acknowledged (RPO=0)
> - only depends on an S3 compatible bucket - no other infrastructure
> - ~4 MB memory per cell instance overhead
> - hibernated cells cost ~nothing, just their S3 storage
> - open source, Apache 2 licensed

## Why the ingredients line changed

The draft first read "V8 + SQLite + Litestream tightly coupled". That is
not what the binary does: celld runs no Litestream, ships no Go binary,
and needs no external replicator — `designs/retire-fake-litestream.md` is
the change, `celld/docs/README.md` states the result. The line is now
`celld = V8 + SQLite + LTX + S3`, which matches the landing page's
chalkboard and adds the bucket, the one dependency the rest of the tweet
is about.

What moved was the subprocess, not the dependency. celld replicates in
**Litestream's own v0.5 replica format**, wire-compatible on purpose:
`crates/ltx` ports the upstream replication behavior and conformance
vectors, and `differential_xtool` checks LTX reads and writes
byte-for-byte against the real `litestream` binary in three directions.
The release gate builds that binary and runs it as the oracle. celld is
not Litestream-inspired; it is verified against Litestream. That is worth
knowing when someone asks what LTX is.

## Attribution lives in the repo and on the site, not in the tweet

ry, 2026-08-04: the launch post does not carry credits.

That is fine, and the obligation is already met where it binds.
Apache-2.0 asks for attribution in the distribution, and
`celld/crates/ltx/README.md` names all three parties — Litestream (Ben
Johnson and the Litestream authors), the LTX file format (Superfly,
Inc.), and rustyriver, the from-scratch Rust reimplementation
`crates/ltx` was seeded from on 2026-08-03 — each with its licence. The
landing page carries "LTX is Litestream's replica format, from Ben
Johnson" under the chalkboard, and the `LTX` term in the equation links
to superfly/ltx.

So a reader who wants the provenance can reach it in one click from the
page the tweet points at. Keep it that way: if the chalkboard credit is
ever removed, the tweet becomes the only public surface with no path to
it, and that is the version worth avoiding.

One inconsistency to settle before anyone reads the code looking for the
oracle: the ltx README pins Litestream at **v0.5.15**, and the
differential tests say **v0.5.11** in five places.

## Two lines to check before sending

- **"uses exactly the Cloudflare Workers/DO JavaScript APIs"** (ry,
  replacing "conforms … no code changes needed") is the better claim, and
  narrower on purpose: it says the APIs celld implements are Cloudflare's
  rather than a dialect, not that it implements all of them. That is
  defensible. The reply to prepare for is still someone naming KV, R2,
  the Cache API or `wrangler.toml` —
  `celld/docs/cloudflare-compat.md` lists them as out of scope, so have
  that link ready rather than argue the wording. Cron triggers left that
  list on 2026-08-17 (#88) and are now implemented over celld's own
  alarms, so do not name them as a gap: the same page documents them,
  including the two expressions celld refuses that Cloudflare accepts.
- **"~4 MB memory per cell instance overhead"** is measured (3.7 MB
  settled, 4.2 MB at a replication peak, linear to 1,000 cells) but the
  condition is not in the tweet. The chart image carries its footnotes;
  the table image now carries its measurement conditions too, so the
  attachments cover this if both are actually attached.

## Before it goes out

The cold review found that most of the wrong strings a visitor hits are
in the shipped v0.0.2 release, not in this tree: the README still
describes Litestream as a required external binary, `--help` still
advertises `LITESTREAM_BIN` and `GOMEMLIMIT`, and the help banner reads
"deterministic celld successor". All are fixed here.

**A release must ship before the tweet does**, or the announcement points
at a repository that contradicts it — and contradicts this tweet's own
Litestream line in the opposite direction.
