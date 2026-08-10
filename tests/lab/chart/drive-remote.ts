// The driver half of a two-host sweep. Runs on the load machine, points at a
// celld on another host, and writes one JSON line per step to stdout.
//
// It emits per step rather than per sweep because the scaling sweep restarts
// celld between steps: the orchestrator owns the loop, and this process must
// be able to report and exit.
import { clean, drive, type Sample } from "./load.ts";

const [sweep, base, arg] = Deno.args;
if (!sweep || !base) {
  console.error("usage: drive-remote.ts <knee|scaling> <base-url> [isolates]");
  Deno.exit(2);
}

const SEEDS = 997;
const ok = async (r: Response) => (await r.json().catch(() => null))?.ok === true;

/** Create every cell before timing, so a step measures dispatch not creation. */
async function warm(path: string) {
  await drive((i) => `${base}${path}?seed=${i % SEEDS}`, 32, 4_000, ok);
}

const emit = (row: Record<string, unknown>) => console.log(JSON.stringify(row));

if (sweep === "knee") {
  // Per-step duration in ms; the orchestrator passes it so a run can dwell
  // long enough that each point is thousands of requests, not a snapshot.
  const stepMs = Number(arg) || 30_000;
  const steps = [1, 2, 4, 8, 16, 32, 64, 128, 192, 256, 384, 512, 768, 1024];
  for (const path of ["/w/noop", "/c/noop"]) {
    await warm(path);
    for (const concurrency of steps) {
      const sample: Sample = await drive(
        (i) => `${base}${path}?seed=${i % SEEDS}`,
        concurrency,
        stepMs,
        ok,
      );
      emit({ series: path === "/w/noop" ? "stateless" : "cell", ...sample });
      console.error(
        `${path} c=${String(concurrency).padStart(4)} ` +
          `rps=${sample.rps.toFixed(0).padStart(6)} ` +
          `p99=${sample.p99.toFixed(2).padStart(8)}ms` +
          (clean(sample) ? "" : "  NOT CLEAN"),
      );
    }
  }
} else if (sweep === "scaling") {
  const isolates = Number(arg);
  const iterations = 60_000;
  const sample: Sample = await drive(
    (i) => `${base}/w/cpu?iterations=${iterations}&seed=${i % SEEDS}`,
    64,
    8_000,
    ok,
  );
  emit({ isolates, iterations, ...sample });
  console.error(
    `isolates=${String(isolates).padStart(2)} ` +
      `rps=${sample.rps.toFixed(0).padStart(6)} ` +
      `p99=${sample.p99.toFixed(2).padStart(7)}ms` +
      (clean(sample) ? "" : "  NOT CLEAN"),
  );
} else {
  console.error(`unknown sweep: ${sweep}`);
  Deno.exit(2);
}
