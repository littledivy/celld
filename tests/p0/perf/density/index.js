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
    this.heap = new Uint8Array();
    this.heapKb = 0;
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
      const previous = await this.state.storage.get("last_write_id");
      if (previous !== writeId) {
        await this.state.storage.put("last_write_id", writeId);
        writes = (await this.state.storage.get("writes")) ?? 0;
        await this.state.storage.put("writes", writes + 1);
        writes++;
        writeApplied = true;
      } else {
        writes = (await this.state.storage.get("writes")) ?? 0;
      }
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
