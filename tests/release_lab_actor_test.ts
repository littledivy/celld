import assert from "node:assert/strict";
import { runBoundedRoundRobin } from "./release-lab/actor-bench.ts";

Deno.test("actor WebSocket probes bound fanout and visit every open socket", async () => {
  const sockets = Array.from({ length: 10 }, (_, index) => index);
  const visited = new Set<number>();
  let remaining = 100;
  let active = 0;
  let maxActive = 0;

  await runBoundedRoundRobin(
    sockets,
    4,
    () => remaining > 0,
    async (socket) => {
      remaining--;
      active++;
      maxActive = Math.max(maxActive, active);
      visited.add(socket);
      await Promise.resolve();
      active--;
    },
  );

  assert.equal(remaining, 0);
  assert.equal(maxActive, 4);
  assert.deepEqual([...visited].sort((left, right) => left - right), sockets);
});

Deno.test("actor WebSocket probe scheduler accepts an empty socket set", async () => {
  let visited = false;
  await runBoundedRoundRobin([], 4, () => true, () => {
    visited = true;
    return Promise.resolve();
  });
  assert.equal(visited, false);
});
