// Fan-out delivery: one message into a room, measured at every subscriber.
//
// Subscribers connect through all ten ingress nodes while the room itself
// lives on exactly one, so most deliveries cross the overlay. That is the
// number worth publishing — a single-node fan-out would flatter the result
// by measuring loopback.
const nodes: { name: string; ip: string }[] = JSON.parse(Deno.args[0]);
const sizes = (Deno.args[1] ?? "10,100,500").split(",").map(Number);
const rounds = Number(Deno.args[2] ?? 5);

interface Result {
  size: number;
  deliveredMs: number[];
  missing: number;
}

async function run(size: number, round: number): Promise<Result> {
  const room = `bcast-${size}-${round}`;
  const sockets: WebSocket[] = [];
  const seen = new Map<WebSocket, number>();
  let sendAt = 0;
  const ready: Promise<void>[] = [];

  for (let i = 0; i < size; i++) {
    const node = nodes[i % nodes.length];
    const ws = new WebSocket(
      `ws://${node.ip}:8080/rooms/${room}?client_id=c${i}&after=0`,
    );
    sockets.push(ws);
    ready.push(
      new Promise<void>((resolve, reject) => {
        ws.onopen = () => resolve();
        ws.onerror = () => reject(new Error("open failed"));
      }),
    );
    ws.onmessage = (ev) => {
      // Only the broadcast counts; replayed history arrives on connect.
      const data = JSON.parse(ev.data as string);
      if (data.type === "message" && data.replay === false && !seen.has(ws)) {
        seen.set(ws, performance.now() - sendAt);
      }
    };
  }
  await Promise.all(ready);
  // Let the room settle so connection work is not charged to delivery.
  await new Promise((r) => setTimeout(r, 1000));

  const delivered = new Promise<void>((resolve) => {
    const timer = setInterval(() => {
      if (seen.size >= size) {
        clearInterval(timer);
        resolve();
      }
    }, 5);
    setTimeout(() => {
      clearInterval(timer);
      resolve();
    }, 15_000);
  });

  sendAt = performance.now();
  sockets[0].send(JSON.stringify({
    type: "message",
    message_id: `m-${room}`,
    body: `broadcast ${size}`,
  }));
  await delivered;

  const out = { size, deliveredMs: [...seen.values()], missing: size - seen.size };
  for (const ws of sockets) ws.close();
  await new Promise((r) => setTimeout(r, 500));
  return out;
}

const results: Result[] = [];
// An open socket keeps Deno alive, so the process must end itself.
addEventListener("unload", () => {});
for (const size of sizes) {
  for (let round = 0; round < rounds; round++) {
    const r = await run(size, round);
    results.push(r);
    const s = [...r.deliveredMs].sort((a, b) => a - b);
    console.error(
      `size=${String(size).padStart(4)} round=${round} ` +
        `p50=${(s[Math.floor(s.length * 0.5)] ?? NaN).toFixed(1)}ms ` +
        `p99=${(s[Math.floor(s.length * 0.99)] ?? NaN).toFixed(1)}ms ` +
        `missing=${r.missing}`,
    );
  }
}

// Merge rounds per size: the distribution is over subscribers, not runs.
const bySize: Record<string, { deliveredMs: number[]; missing: number }> = {};
for (const r of results) {
  const b = bySize[r.size] ??= { deliveredMs: [], missing: 0 };
  b.deliveredMs.push(...r.deliveredMs);
  b.missing += r.missing;
}
console.log(JSON.stringify({
  collected: new Date().toISOString(),
  nodes: nodes.map((n) => n.name),
  rounds,
  bySize,
}));
Deno.exit(0);
