# Ownership and fencing

celld makes two claims. One node owns a cell at a time, and a write is
durable before celld acknowledges it. This page gives the mechanism
behind each claim, so you can check the argument against the code.

A short version first. The ownership records use conditional writes.
The bucket replication path uses plain writes, because the epoch in the key
is the fence. The default node log can prove a write on peer disks before the
bucket upload completes. A cold activation recovers that log before it reads
the bucket. The acknowledgement path re-reads the ownership record, so a
stale node cannot make a promise that the fleet does not keep.

## The ownership record

Each cell has one ownership record in the bucket. The record names the
owner node's session and carries a fencing epoch. A node acquires a
cell with a conditional write: a create when no record exists, and a
compare-and-swap on the previous record when one does. The bucket
accepts one such write, so two nodes cannot acquire the same cell.

Every activation advances the epoch. A takeover advances it, and a
local wake advances it too. Each owner therefore replicates under a
fresh epoch, and an epoch never has two writers.

## Replication and the epoch prefix

The replicator copies the SQLite data of each cell to the bucket under an
epoch prefix: `cells/<cell>/ltx/e<epoch>/`. These segment writes are plain,
unconditional PUTs. The tiering path can first combine segments from many
cells into a node bundle, and it later drains each segment into its per-cell
prefix.

The epoch in the key is the fence, so the data path needs no conditional
write. A node that lost ownership can continue to write, but its writes land
in a superseded prefix. A restore selects the current lineage, so the stale
node cannot corrupt the data of the new owner.

The prefix protects the current owner from stale writes. The acknowledgement
rule and the takeover recovery gate protect the durability promise.

## The acknowledgement rule (RPO=0)

A gate holds the response of each write until the replicator proves
that the write is in the bucket. After the proof, celld reads the
ownership record one time, and celld acknowledges only if the record
still names this node at this epoch. A partitioned node can commit
locally and replicate into its own superseded prefix, but its
ownership read shows the new owner, so the client never receives an
acknowledgement for a write that the surviving lineage does not
contain. The check is a read of the record, not a clock comparison, so
a paused process or a skewed clock cannot pass it.

## The takeover recovery gate

The default fleet mode can acknowledge a write after all members of a node
log ensemble store the write. The bucket upload can complete later. Each
process session therefore creates a conditional node log record before its
first fleet-durable acknowledgement.

A cold activation checks the log records of the prior owner before it reads
the bucket. An absent record proves that the session never acknowledged past
the bucket, and a sealed record proves that recovery completed. An open or
recovering record makes the activation run recovery.

Recovery uses compare-and-swap writes to fence the record. It seals the
reachable followers, gathers their retained segments and bundles, and uploads
the missing segments into the per-cell prefixes. Recovery then marks the log
record as sealed with another compare-and-swap write. The activation cannot
restore until this sequence completes.

celld no longer writes an epoch seal object. A fixed restore cut can exclude
an acknowledged segment that recovery or the bundle drain uploads later.
After the recovery gate, a restore reads the newest complete LTX chain from
the per-cell prefixes.

## Self-fencing

A node that cannot reach the bucket cannot renew its lease, and it
cannot replicate. Such a node must not own cells, so it fences itself:
it stops the writes and releases its residency. A different node can
then acquire the cells through the ownership records. The failure of a
node is a normal input, not a recovery procedure; the [testing
page](testing.md) shows the kill tests that exercise this path.

## What the bucket must provide

celld needs three properties from the object store:

- A conditional create. The create must fail when the object already
  exists.
- A conditional overwrite. The write must fail when the object changed
  after the read.
- Read-after-write consistency. A read after a successful write must
  return that write.

The bucket adapter treats `AlreadyExists` and `Precondition` as clean
conditional-write rejections. Azure uses `Precondition` for an HTTP 412
response. The adapter keeps every other error ambiguous. A caller must
reconcile an ambiguous error because the write can have changed the object.

On an S3-compatible bucket, celld sends the `If-None-Match: *` and
`If-Match` headers, and the condition compares the etag. Amazon S3,
Cloudflare R2, and Tigris document these operations. celld's release
tests run against Cloudflare R2, and the AWS S3 path uses the same
client and the same headers.

A `gs://` bucket selects Google Cloud Storage. celld then uses the
Cloud Storage XML API with the `x-goog-if-generation-match`
precondition and OAuth credentials, and the condition compares the
object generation. celld does not send the S3 request dialect to
Cloud Storage, because Cloud Storage does not apply `If-Match` to a
PUT.

An `az://` bucket selects Azure Blob Storage, where the NAME is the
container. celld then sends the same `If-None-Match: *` and `If-Match`
headers, and the condition compares the etag, because Put Blob applies
both headers. Microsoft documents these operations.

celld does not yet qualify Azure Blob Storage. The qualified stores are
Amazon S3, Cloudflare R2, Tigris, and Google Cloud Storage.

The gap is narrower than it was. On 2026-08-17 the conditional-write
contract was tested against a live Azure account under all three
credential families — an account key, a VM managed identity, and an AKS
workload identity — and it holds: the four-step matrix passes, and a
node restores a cell from an Azure replica alone. Two things still have
no live evidence. No run covered the revision that shipped, and no write
crossed the 5 MiB threshold at which celld switches to block-blob
multipart, so the path that carries a large database is untested on
Azure. `wiki/designs/azure-support.md` records both.

Until those close, do not run a production fleet on an `az://` bucket.
The fencing contract is no longer the open question; the large-object
path is.

Some S3-compatible stores do not qualify. MinIO (the community
edition), Backblaze B2, Hetzner Object Storage, and DigitalOcean
Spaces do not implement the required conditional writes. celld is not
correct on such a store: two nodes can then own one cell. A store can
also accept the conditional headers and not apply the condition, and
that store fails late and silently.

## The storage test

No object store publishes the answer, therefore celld asks the store
directly. The command `celld diagnose` sends four conditional writes to
your bucket, and it reports the result:

```
ok bucket conditional write (create, reject-create, update, reject-stale)
```

Two of the four writes must fail. A create over an existing object must
fail, and an update that carries a stale token must fail. A store that
applies either write cannot fence a cell, so celld names the store as
the fault and the command exits with an error.

Each node runs the same test one time at startup. A node that finds a
broken store stops, because a node that serves on such a store can
share a cell with a second owner. The value `0` in the
`CELLD_STORAGE_PROBE` variable disables the startup test.

The test writes one small object, and then it deletes the object. The
object uses the `probe/` prefix. celld reserves that prefix together
with `cells/`, `nodes/`, `node-cells/`, `fleet/`, `deploy/`,
`deploy-blobs/`, `wake/` and `telemetry/`, so an application must not
write under any of them. celld deletes objects under some of them. A
process that stops during the test does not delete the object. The
object is small, and celld never reads it.

The test writes, so a credential that cannot write fails it. An
operator who diagnoses with a read-only credential runs
`celld diagnose --read-only`, and celld then skips the test.

celld does not require a ranged read today, so a store that ignores the
`Range` header can still run a fleet. A later compaction level can hold
large snapshots, and such a level can need a ranged read again.
