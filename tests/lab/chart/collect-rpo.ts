// Acknowledged writes against surviving writes, across a kill.
//
// The claim is RPO=0: if celld returned 200 for a write, that write is still
// there after the owner is killed without warning. Only acknowledged writes
// count — a write whose request failed or timed out was never promised, and
// counting it either way would make the result meaningless.
const nodes: { name: string; ip: string; ssh: string }[] = JSON.parse(Deno.args[0]);
const cellCount = Number(Deno.args[1] ?? 200);
const killAtMs = Number(Deno.args[2] ?? 20_000);
const durationMs = Number(Deno.args[3] ?? 45_000);

/** Writes this driver was told succeeded: cell -> highest acked counter. */
const acked = new Map<string, number>();
let attempted = 0;
let refused = 0;

const started = performance.now();
const victim = nodes[0];

const writer = async (slot: number) => {
  let n = 0;
  while (performance.now() - started < durationMs) {
    const cell = `rpo-${(slot * 7 + n * nodes.length) % cellCount}`;
    // Write through a node that is not the victim for half the writers, so
    // the run also covers writes that were in flight elsewhere at kill time.
    const node = nodes[(slot + n) % nodes.length];
    attempted++;
    try {
      // A 200 here is the promise: the output gate proved the row
      // replicated before answering. Only these count as acknowledged.
      const seq = n + 1;
      const r = await fetch(
        `http://${node.ip}:8080/w/${cell}/write?seq=${seq}`,
        { signal: AbortSignal.timeout(3_000) },
      );
      const body = await r.text();
      if (r.status === 200 && Number(body.trim()) === seq) {
        const prev = acked.get(cell) ?? 0;
        if (seq > prev) acked.set(cell, seq);
      } else refused++;
    } catch {
      refused++;
    }
    n++;
  }
};

const killer = (async () => {
  await new Promise((r) => setTimeout(r, killAtMs));
  await new Deno.Command("ssh", {
    args: [
      "-o",
      "StrictHostKeyChecking=accept-new",
      "-o",
      "ConnectTimeout=10",
      `root@${victim.ssh}`,
      "pkill -9 -x celld",
    ],
  }).output();
  console.error(
    `SIGKILL ${victim.name} at t=${((performance.now() - started) / 1000).toFixed(0)}s`,
  );
})();

await Promise.all([...Array.from({ length: 16 }, (_, i) => writer(i)), killer]);
console.error(`writes attempted=${attempted} acked-cells=${acked.size} refused=${refused}`);

// Let ownership settle, then read every cell back through a live node.
await new Promise((r) => setTimeout(r, 15_000));
const survivors: Record<string, { acked: number; found: number }> = {};
let lost = 0;
for (const [cell, value] of acked) {
  let found = -1;
  for (let attempt = 0; attempt < 5 && found < 0; attempt++) {
    const node = nodes[1 + (attempt % (nodes.length - 1))];
    try {
      const r = await fetch(`http://${node.ip}:8080/w/${cell}/max`, {
        signal: AbortSignal.timeout(5_000),
      });
      const body = await r.text();
      if (r.status === 200 && Number.isFinite(Number(body.trim()))) {
        found = Number(body.trim());
      } else await r.body?.cancel();
    } catch { /* try the next node */ }
  }
  survivors[cell] = { acked: value, found };
  if (found < value) lost++;
}

console.log(JSON.stringify({
  collected: new Date().toISOString(),
  victim: victim.name,
  nodes: nodes.map((n) => n.name),
  attempted,
  refused,
  ackedCells: acked.size,
  lostCells: lost,
  survivors,
}));
console.error(`\nacked cells=${acked.size}  cells that lost an acked write=${lost}`);
