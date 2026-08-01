import assert from "node:assert/strict";
import {
  assertGapFree,
  mapLimit,
  measurePhase,
  runtimeRequestUrl,
} from "./release-lab/example-probe.ts";

Deno.test("public example probe accepts a gap-free concurrent sequence", () => {
  assert.doesNotThrow(() => assertGapFree([14, 12, 13, 11], 11, 4, "counter"));
});

Deno.test("public example probe preserves the ingress path behind celld's internal origin", () => {
  assert.equal(
    runtimeRequestUrl(new URL("https://n1.example.test/a%20b?x=1")).toString(),
    "http://cell/a%20b?x=1",
  );
});

Deno.test("public example probe rejects missing and duplicate values", () => {
  assert.throws(() => assertGapFree([11, 12, 12, 14], 11, 4, "counter"), /expected 13/);
  assert.throws(() => assertGapFree([11, 12, 13], 11, 4, "counter"), /expected 4 values/);
});

Deno.test("public WebSocket example actually accepts the upgrade", async () => {
  const source = await Deno.readTextFile(
    new URL("../celld/examples/wsecho/index.js", import.meta.url),
  );
  assert.match(source, /request\.headers\.get\("Upgrade"\)/);
  assert.match(source, /new WebSocketPair\(\)/);
  assert.match(source, /this\.state\.acceptWebSocket\(server\)/);
  assert.match(source, /status:\s*101/);
});

Deno.test("public example population is attempted with bounded fanout", async () => {
  let active = 0;
  let maxActive = 0;
  const attempted: number[] = [];
  const values = await mapLimit(
    Array.from({ length: 100 }, (_, index) => index),
    7,
    async (index) => {
      active++;
      maxActive = Math.max(maxActive, active);
      attempted.push(index);
      await Promise.resolve();
      active--;
      return index * 2;
    },
  );
  assert.equal(maxActive, 7);
  assert.equal(attempted.length, 100);
  assert.deepEqual(values, Array.from({ length: 100 }, (_, index) => index * 2));
});

Deno.test("public example population stops scheduling after the first red request", async () => {
  const attempted: number[] = [];
  await assert.rejects(
    () =>
      mapLimit(Array.from({ length: 100 }, (_, index) => index), 7, async (index) => {
        attempted.push(index);
        if (index === 3) throw new Error("systemic red");
        await new Promise((resolve) => setTimeout(resolve, 1));
        return index;
      }),
    /systemic red/,
  );
  assert.deepEqual(attempted.sort((left, right) => left - right), [0, 1, 2, 3, 4, 5, 6]);
});

Deno.test("public example phases isolate request and latency deltas", async () => {
  const context = { requests: 10, completed: 9, latencies: [999] };
  const phase = await measurePhase(context, "verification", () => {
    context.requests += 3;
    context.completed += 3;
    context.latencies.push(10, 20, 30);
    return Promise.resolve("value");
  });
  assert.equal(phase.value, "value");
  assert.equal(phase.metrics.attempted_requests, 3);
  assert.equal(phase.metrics.completed_requests, 3);
  assert.deepEqual(phase.metrics.latency_ms, {
    count: 3,
    p50: 20,
    p95: 30,
    p99: 30,
    max: 30,
  });
  assert.ok(phase.metrics.elapsed_ms >= 0);
});
