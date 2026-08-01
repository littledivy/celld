import assert from "node:assert/strict";
import worker, { checksum as workerChecksum } from "./release-lab/worker-bench/index.js";
import { checksum as driverChecksum, parseOptions } from "./release-lab/worker-probe.ts";

Deno.test("Worker benchmark and driver share the checksum oracle", () => {
  for (const seed of [0, 1, 0x7fff_ffff, 0xffff_ffff]) {
    for (const iterations of [1, 10, 1_000]) {
      assert.equal(workerChecksum(seed, iterations), driverChecksum(seed, iterations));
    }
  }
});

Deno.test("Worker benchmark exposes pure fetch and controlled CPU profiles", async () => {
  const noop = await worker.fetch(
    new Request("http://worker.test/worker/noop?seed=17"),
  );
  assert.equal(noop.status, 200);
  assert.deepEqual(await noop.json(), { source: "worker", profile: "noop", seed: 17 });

  const cpu = await worker.fetch(
    new Request("http://worker.test/worker/cpu?seed=23&iterations=100"),
  );
  assert.equal(cpu.status, 200);
  assert.deepEqual(await cpu.json(), {
    source: "worker",
    profile: "cpu",
    seed: 23,
    iterations: 100,
    checksum: driverChecksum(23, 100),
  });
});

Deno.test("Worker probe validates its bounded load shape", () => {
  assert.deepEqual(
    parseOptions([
      "--ingress",
      "http://127.0.0.1:8080",
      "--profile",
      "cpu",
      "--duration-seconds",
      "15",
      "--concurrency",
      "256",
      "--iterations",
      "50000",
    ]),
    {
      ingresses: ["http://127.0.0.1:8080/"],
      profile: "cpu",
      durationMs: 15_000,
      concurrency: 256,
      iterations: 50_000,
      timeoutMs: 10_000,
      output: "worker-probe.json",
    },
  );
  assert.throws(
    () => parseOptions(["--ingress", "http://127.0.0.1", "--concurrency", "4097"]),
    Error,
    "--concurrency must be <= 4096",
  );
});
