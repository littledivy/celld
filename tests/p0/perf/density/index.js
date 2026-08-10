// Density fixture: one controllable DO per path segment.
//
// `/cN?heap_kb=100` activates cell N and commits that much retained heap.
// `/cN?heap_kb=100&write_id=42` also performs one idempotent SQLite-backed
// storage write. Add `console_log=1` to emit one structured, trace-correlated
// diagnostic record. The standing workload omits this flag, so a high-rate run
// cannot turn application logging into a second workload by accident.
//
// The release-lab driver rotates through the population and advances write_id
// on a fixed cadence, so resident memory and replication are exercised without
// introducing another application.
export class Cell {
  constructor(state, env) {
    this.state = state;
    this.storage = state.storage;
    this.sql = state.storage.sql;
    this.heap = new Uint8Array();
    this.heapKb = 0;
    this.operationsSinceSweep = 0;
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS mix_ops(op TEXT PRIMARY KEY, seen_ms INTEGER NOT NULL)",
    );
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS mix_state(singleton INTEGER PRIMARY KEY CHECK(singleton = 1), writes INTEGER NOT NULL)",
    );
    this.sql.exec("INSERT OR IGNORE INTO mix_state(singleton, writes) VALUES (1, 0)");
  }

  async fetch(request) {
    const url = new URL(request.url);
    const heapKb = boundedInteger(url.searchParams.get("heap_kb"), 0, 1024);
    if (heapKb !== this.heapKb) {
      this.heap = new Uint8Array(heapKb * 1024);
      // Touch each page so RSS, rather than only virtual address space,
      // reflects the requested retained heap.
      for (let offset = 0; offset < this.heap.length; offset += 4096) {
        this.heap[offset] = (offset / 4096) & 0xff;
      }
      this.heapKb = heapKb;
    }

    const writeId = url.searchParams.get("write_id");
    let writes = null;
    let writeApplied = false;
    if (writeId !== null) {
      const now = Date.now();
      this.storage.transactionSync(() => {
        writeApplied = this.sql.exec(
          "INSERT OR IGNORE INTO mix_ops(op, seen_ms) VALUES (?, ?)",
          writeId,
          now,
        ).rowsWritten === 1;
        if (writeApplied) {
          this.sql.exec("UPDATE mix_state SET writes = writes + 1 WHERE singleton = 1");
          this.operationsSinceSweep++;
        }
        writes = this.sql.exec("SELECT writes FROM mix_state WHERE singleton = 1").one().writes;
        // The client retries for at most 30 seconds. Keep five times that
        // horizon, then bound the idempotency table without adding a delete to
        // every write transaction.
        if (this.operationsSinceSweep >= 128) {
          this.sql.exec("DELETE FROM mix_ops WHERE seen_ms < ?", now - 150_000);
          this.operationsSinceSweep = 0;
        }
      });
    }

    if (url.searchParams.get("console_log") === "1") {
      console.log(JSON.stringify({
        event: "density.request",
        path: url.pathname,
        heap_kb: this.heapKb,
        write_id: writeId,
        write_applied: writeApplied,
        writes,
      }));
    }

    return Response.json({ heap_kb: this.heapKb, writes, write_id: writeId });
  }
}

export default {
  async fetch(request, env) {
    const name = new URL(request.url).pathname.slice(1) || "c0";
    return env.CELL.get(env.CELL.idFromName(name)).fetch(request);
  },
};

function boundedInteger(value, fallback, maximum) {
  if (value === null) return fallback;
  const number = Number(value);
  if (!Number.isSafeInteger(number) || number < 0 || number > maximum) {
    throw new RangeError(`integer must be between 0 and ${maximum}`);
  }
  return number;
}
