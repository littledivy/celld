# Read-only SQLite explorer

**Status:** first vertical slice authorized 2026-07-28.

## Goal

The control panel's Cells view should include the fleet's durable cells, not
only the cells currently resident in a connected process. Selecting a cell
should expose its SQLite schema and a small table preview without activating
the Worker, acquiring the cell, or placing CMCP in the serving path.

This is an operator inspection surface, not a second database API. The public
runtime contract remains the Durable Objects API; the bucket/LTX layout remains
the durable operations interface.

## Authority and data flow

The fleet bucket is authoritative:

```text
cells/<cell-id>/own.json
cells/<cell-id>/ltx/e<epoch>/db.sqlite/...
```

CMCP already has an authenticated, outbound WebSocket from each enrolled
celld. An authenticated browser request asks the fleet's presence Durable
Object to send a bounded explorer request to a compatible connected node.
Restore and transport failures fail over across at most three compatible
nodes; authoritative results such as a missing snapshot or table do not.
The selected celld uses its existing bucket credential to:

1. list `cells/` with `/` as the delimiter for a page of durable identities; or
2. restore the highest non-empty replicated epoch for one identity to a
   temporary file, open it with SQLite's read-only flags, and return schema or
   preview data.

The response travels back over the same socket and is held only for the
duration of the browser request. CMCP does not receive a persistent bucket
credential, write explorer results to D1, or retain customer rows in the
presence socket attachment.

This preserves three important boundaries:

- celld and the bucket continue serving if CMCP is absent;
- CMCP does not become a read dependency for application traffic; and
- customer data is not copied into a second durable control-plane store.

## First slice

The first slice supports:

- paginated durable cell discovery using S3 common prefixes;
- an exact resident overlay when every connected node reports a complete
  inventory, otherwise an explicit `unknown` state rather than falsely calling
  an unreported cell hibernated;
- schema discovery from `sqlite_schema`; and
- a bounded preview of a selected table.

It deliberately does not support arbitrary SQL yet. A table preview is enough
to prove the restore, authorization, transport, escaping, and read-only
boundaries without accepting an unbounded query language.

Limits:

- 100 cell identities per bucket page;
- 100 schema objects per cell;
- 32 columns and 25 rows per preview;
- 2 KiB per text/blob value and a bounded control response;
- one outstanding request per browser fetch, with a short timeout.

Blob values are represented as their byte length and a short hexadecimal
prefix. Large text is visibly truncated. Identifiers are selected only after
being found in `sqlite_schema`, then quoted as SQLite identifiers.

## Consistency

Inspection always reads the latest completed bucket replica, including for a
resident cell. It therefore never races a live SQLite file and never needs to
pause the owner, but it may trail current writes by the documented replication
window. The UI must call this a **replicated snapshot**, not the live database.

`own.json` identifies durable cells even after hibernation. The list need not
GET every ownership record; details can restore the highest non-empty LTX epoch
only for the selected cell. This keeps the list operation O(cell pages), not
O(LTX objects) or one GET per cell.

## Failure and security behavior

- No connected compatible node: show that exploration is temporarily
  unavailable; serving is unaffected.
- One connected node cannot restore the replica: try another compatible node
  before reporting a scoped error. This avoids tying inspection reliability to
  whichever heterogeneous machine sent the most recent heartbeat.
- Bucket LIST/restore failure: return a scoped error and log the request ID,
  never a credential or row value.
- Missing replica: report that the cell has no inspectable snapshot.
- Timeout or disconnect: fail the browser request; do not retry a data-bearing
  response through D1.
- Authentication is the existing fleet-owner browser session. The Durable
  Object selected by fleet ID can only reach sockets whose authenticated agent
  principal belongs to that fleet.
- celld validates request IDs, cursors, cell IDs, and table names and constructs
  no shell command from a table name.
- SQLite is opened `READ_ONLY | NO_MUTEX`; table previews use generated SELECTs
  only after an exact parameterized `sqlite_schema` lookup.

## Follow-ups

1. Chunk an explicit active inventory request across every connected node so
   fleets above the 50-cell heartbeat cap retain exact resident/hibernated
   labels.
2. Add schema/search pagination and stable table pagination.
3. Add an explicitly bounded read-only SQL console with SQLite authorizer and
   progress-handler limits.
4. Add a download path for the restored SQLite snapshot using a short-lived,
   single-use stream rather than staging it in CMCP.
5. Decide whether BYO fleets expose this through any connected node or require
   an operator opt-in. The data path supports both; product policy should be
   explicit.
