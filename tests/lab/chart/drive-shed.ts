// Open-loop ramp driver for the shedding chart. Runs on the load machine.
//
// Closed-loop tools cannot draw a brownout: their offered load is a
// function of latency, so the moment the server sheds, the "offered" line
// moves too. This driver fires at a wall-clock rate that ramps linearly
// from `rateFrom` to `rateTo` regardless of what comes back, which is what
// an overload actually is. Rates here are hundreds of rps, far below the
// ~20k where one driver process becomes the instrument being measured.
//
// stdout: one JSON document, one bucket per elapsed second.
const [base, durArg, fromArg, toArg, pathArg, winArg] = Deno.args;
if (!base) {
  console.error(
    "usage: drive-shed.ts <base-url> [durS] [from] [to] [path] [windowS]",
  );
  Deno.exit(2);
}
const durS = Number(durArg ?? 600);
const rateFrom = Number(fromArg ?? 100);
const rateTo = Number(toArg ?? 1300);
const path = pathArg ?? "/w/slow?ms=50";
// Counts are bucketed per window, not per second: a one-second bucket at a
// few hundred rps is a noisy estimate, a ten-second one at the plateau
// holds thousands of requests.
const windowS = Number(winArg ?? 10);
const url = `${base}${path}`;

interface Bucket {
  s: number;
  offered: number;
  ok: number;
  shed: number;
  other: number;
  latencies: number[];
}
const buckets: Bucket[] = Array.from({ length: durS / windowS }, (_, s) => ({
  s: s * windowS,
  offered: 0,
  ok: 0,
  shed: 0,
  other: 0,
  latencies: [],
}));

const started = performance.now();
const inflight: Promise<void>[] = [];

function fire(bucket: Bucket) {
  bucket.offered++;
  const t0 = performance.now();
  inflight.push(
    fetch(url, { signal: AbortSignal.timeout(10_000) }).then(async (r) => {
      const body = await r.text();
      // Land the result in the bucket of the second the request STARTED in,
      // so offered/ok/shed in one bucket describe the same requests.
      if (r.status === 200 && body.includes('"ok":true')) {
        bucket.ok++;
        bucket.latencies.push(performance.now() - t0);
      } else if (r.status === 503) bucket.shed++;
      else bucket.other++;
    }).catch(() => {
      bucket.other++;
    }),
  );
}

let carry = 0;
let last = started;
while (true) {
  // A coarse tick starves the server: a slot freed mid-gap sits idle until
  // the next burst of arrivals, and at 50 ms service a 10 ms tick showed a
  // ~90% plateau that was the driver's clock, not the admission decision.
  await new Promise((resolve) => setTimeout(resolve, 2));
  const now = performance.now();
  const elapsedS = (now - started) / 1000;
  if (elapsedS >= durS) break;
  const rate = rateFrom + (rateTo - rateFrom) * (elapsedS / durS);
  carry += rate * ((now - last) / 1000);
  last = now;
  const bucket = buckets[Math.floor(elapsedS / windowS)];
  for (; carry >= 1; carry--) fire(bucket);
  if (Math.floor(elapsedS) % 10 === 0 && bucket.offered <= rate / 90) {
    console.error(`t=${Math.floor(elapsedS)}s rate=${rate.toFixed(0)}`);
  }
}
await Promise.all(inflight);

const pct = (sorted: number[], p: number) =>
  sorted.length ? sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))] : null;
console.log(JSON.stringify({
  durS,
  rateFrom,
  rateTo,
  path,
  windowS,
  buckets: buckets.map((b) => {
    const sorted = [...b.latencies].sort((x, y) => x - y);
    return {
      s: b.s,
      offered: b.offered,
      ok: b.ok,
      shed: b.shed,
      other: b.other,
      p50: pct(sorted, 0.5),
      p99: pct(sorted, 0.99),
    };
  }),
}));
