import assert from "node:assert/strict";
import { assertGapFree, mapLimit } from "./release-lab/example-probe.ts";

Deno.test("public example probe accepts a gap-free concurrent sequence", () => {
  assert.doesNotThrow(() => assertGapFree([14, 12, 13, 11], 11, 4, "counter"));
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
