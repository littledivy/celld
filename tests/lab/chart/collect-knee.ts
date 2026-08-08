// Collect the knee: offered concurrency against served latency and achieved
// throughput, for the stateless Worker path and the cell path side by side.
//
// The claim a knee chart makes is falsifiable at a glance — past some offered
// load the served p99 leaves the floor and throughput stops rising. Publishing
// the number without the curve hides which side of the knee it came from.
import { clean, drive, type Sample } from "./load.ts";

const binary = Deno.args[0];
const output = Deno.args[1] ?? "tests/lab/chart/data/knee.json";
if (!binary) {
  console.error("usage: collect-knee.ts <celld-binary> [output.json]");
  Deno.exit(2);
}

const worker = new URL("./fixtures/knee-worker.js", import.meta.url).pathname;
const steps = [1, 2, 4, 8, 16, 32, 64, 128, 192, 256, 384, 512];
const stepMs = 4_000;

async function withServer<T>(
  env: Record<string, string>,
  run: (port: number) => Promise<T>,
): Promise<T> {
  const port = 61_000 + Math.floor(Math.random() * 900);
  const data = await Deno.makeTempDir({ prefix: "celld-knee-" });
  const child = new Deno.Command(binary, {
    env: {
      ...Deno.env.toObject(),
      CELLD_ADDR: `127.0.0.1:${port}`,
      CELLD_TEST_SCRIPT_PATH: worker,
      CELLD_TEST_DO_CLASSES: "Cell",
      CELLD_TEST_DO_BINDINGS: "CELL=Cell",
      CELLD_TEST_DATA_DIR: data,
      CELLD_TTL_MS: "600000",
      RUST_LOG: "error",
      ...env,
    },
    stdout: "null",
    stderr: "null",
  }).spawn();
  try {
    for (let i = 0; i < 200; i++) {
      try {
        const probe = await fetch(`http://127.0.0.1:${port}/health`, {
          signal: AbortSignal.timeout(500),
        });
        await probe.body?.cancel();
        if (probe.ok) break;
      } catch { /* not up yet */ }
      await new Promise((r) => setTimeout(r, 100));
    }
    return await run(port);
  } finally {
    try {
      child.kill("SIGKILL");
    } catch { /* already gone */ }
    await child.status;
    await Deno.remove(data, { recursive: true }).catch(() => {});
  }
}

/** The seed space the fixture spreads over, and therefore the cell count. */
const SEEDS = 997;

async function sweep(path: string, label: string): Promise<Sample[]> {
  return await withServer({ CELLD_WORKERS: "8" }, async (port) => {
    // Create every cell before timing anything. Without this the early part of
    // each step pays cell creation, and the curve reports that as dispatch —
    // which is a different claim, measured by a different chart.
    await drive(
      (i) => `http://127.0.0.1:${port}${path}?seed=${i % SEEDS}`,
      32,
      3_000,
      async (r) => (await r.json().catch(() => null))?.ok === true,
    );
    const out: Sample[] = [];
    for (const concurrency of steps) {
      const sample = await drive(
        (i) => `http://127.0.0.1:${port}${path}?seed=${i % SEEDS}`,
        concurrency,
        stepMs,
        async (r) => {
          const body = await r.json().catch(() => null);
          return body?.ok === true;
        },
      );
      const flag = clean(sample) ? "" : "  <-- NOT CLEAN";
      console.error(
        `${label} c=${String(concurrency).padStart(4)} ` +
          `rps=${sample.rps.toFixed(0).padStart(6)} ` +
          `p50=${sample.p50.toFixed(1).padStart(7)}ms ` +
          `p99=${sample.p99.toFixed(1).padStart(8)}ms${flag}`,
      );
      out.push(sample);
    }
    return out;
  });
}

const result = {
  collected: new Date().toISOString(),
  stepMs,
  host: {
    platform: Deno.build.target,
    cores: navigator.hardwareConcurrency,
  },
  series: {
    stateless: await sweep("/w/noop", "stateless"),
    cell: await sweep("/c/noop", "cell     "),
  },
};

await Deno.mkdir(new URL("./data/", import.meta.url).pathname, { recursive: true });
await Deno.writeTextFile(output, `${JSON.stringify(result, null, 2)}\n`);
console.error(`wrote ${output}`);
