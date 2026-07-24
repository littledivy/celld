# Object-store conditional-write semantics — snapshot 2026-07-23

The store trait and the DST fake ([[object-storage-cas]],
[[deterministic-sim-testing]]) are only as correct as our model of each store's
conditional-write edges. The simulator's largest honest limit is that its bucket
is _modelled_, not real — these are the authoritative semantics it must model:
ABA hazards, 412-vs-409, conditional-delete availability, read-after-write.

Fetched 2026-07-23. AWS and Tigris rendered via lynx; R2 and GCS are JS SPAs
captured via WebFetch. 72 KB.

## Contents

- `aws-s3-conditional-writes.txt` — the reference impl: If-None-Match:* create,
  If-Match overwrite, **412 on mismatch, 409 on concurrent-delete race**. ETag
  is MD5 for simple objects ⇒ **ABA hazard** (same content = same ETag).
- `aws-s3-consistency.txt` — S3 strong read-after-write consistency model.
- `gcs-preconditions.txt` — **generations, ABA-immune**, 412, generation:0 =
  create-if-absent. The cleanest CAS backend.
- `tigris-conditionals.txt` — strong global consistency + conditional writes.
- `r2-conditional.txt` — CAS PUT yes; **conditional DELETE unavailable** ⇒
  release via CAS-to-tombstone; ~1 write/s per key (from limits page).

## The matrix that matters for the store trait

| store  | create-if-absent      | CAS overwrite         | cond. delete | ABA-safe             | mismatch code  |
| ------ | --------------------- | --------------------- | ------------ | -------------------- | -------------- |
| AWS S3 | If-None-Match:*       | If-Match              | yes          | **no** (MD5 ETag)    | 412 / 409 race |
| GCS    | if-generation-match:0 | if-generation-match:N | yes          | **yes** (generation) | 412            |
| Tigris | yes                   | yes                   | undocumented | yes (strong global)  | —              |
| R2     | If-None-Match:*       | If-Match              | **no**       | via ETag             | undocumented   |

⇒ The store trait must: never trust computed ETags (use server-returned only),
treat 409 as a retryable race on S3, release leases by CAS-to-tombstone on R2,
and prefer generation-based CAS on GCS. The DST fake must inject the ABA case
(same-content overwrite yielding same ETag) and the 409 concurrent-delete race.


