// Isolate scaling: throughput against the number of isolates the pool may
// build, at fixed offered load.
//
// This is validation item 1 of `wiki/designs/isolate-threading.md`. Under D1
// isolates belong to no thread — any tokio worker enters one under a Locker —
// so adding isolates should add throughput until the cores run out. The ghost
// bars are that claim drawn as linear-ideal from the single-isolate figure;
// the gap between measured and ghost is the honest part of the chart.
import { clean, drive, type Sample } from "./load.ts";

const binary = Deno.args[0];
const output = Deno.args[1] ?? "tests/lab/chart/data/scaling.json";
if (!binary) {
  console.error("usage: collect-scaling.ts <celld-binary> [output.json]");
  Deno.exit(2);
}

const worker = new URL("./fixtures/knee-worker.js", import.meta.url).pathname;
const isolates = [1, 2, 4, 8, 12];
const concurrency = 64;
const iterations = 60_000;
const durationMs = 6_000;

async function measure(count: number): Promise<Sample> {
  const port = 61_000 + Math.floor(Math.random() * 900);
  const data = await Deno.makeTempDir({ prefix: "celld-scale-" });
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
      // The knob under test. CELLD_WORKERS is raised past it so the pool, and
      // not the ingress lane count, is what bounds concurrency.
      CELLD_MAX_STATELESS_ISOLATES: String(count),
      CELLD_WORKERS: "16",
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
    return await drive(
      (i) => `http://127.0.0.1:${port}/w/cpu?iterations=${iterations}&seed=${i % 997}`,
      concurrency,
      durationMs,
      async (r) => (await r.json().catch(() => null))?.ok === true,
    );
  } finally {
    try {
      child.kill("SIGKILL");
    } catch { /* already gone */ }
    await child.status;
    await Deno.remove(data, { recursive: true }).catch(() => {});
  }
}

const samples: Record<string, Sample> = {};
for (const count of isolates) {
  const sample = await measure(count);
  samples[String(count)] = sample;
  console.error(
    `isolates=${String(count).padStart(2)} rps=${sample.rps.toFixed(0).padStart(6)} ` +
      `p99=${sample.p99.toFixed(1).padStart(6)}ms${clean(sample) ? "" : "  <-- NOT CLEAN"}`,
  );
}

await Deno.mkdir(new URL("./data/", import.meta.url).pathname, { recursive: true });
await Deno.writeTextFile(
  output,
  `${
    JSON.stringify(
      {
        collected: new Date().toISOString(),
        concurrency,
        iterations,
        durationMs,
        host: { platform: Deno.build.target, cores: navigator.hardwareConcurrency },
        samples,
      },
      null,
      2,
    )
  }\n`,
);
console.error(`wrote ${output}`);
