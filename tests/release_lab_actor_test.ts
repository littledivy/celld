import assert from "node:assert/strict";
import { mapLimitSettled, runBoundedRoundRobin } from "./release-lab/actor-bench.ts";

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

Deno.test("actor WebSocket probes never overlap echoes on one socket", async () => {
  const sockets = ["slow", "fast"];
  const active = new Set<string>();
  let remaining = 20;

  await runBoundedRoundRobin(
    sockets,
    2,
    () => remaining > 0,
    async (socket) => {
      remaining--;
      assert.equal(active.has(socket), false, `${socket} received overlapping echoes`);
      active.add(socket);
      await new Promise((resolve) => setTimeout(resolve, socket === "slow" ? 5 : 0));
      active.delete(socket);
    },
  );

  assert.equal(remaining, 0);
});

Deno.test("actor WebSocket connection ramp records failures without aborting", async () => {
  let active = 0;
  let maxActive = 0;
  const visited: number[] = [];
  const results = await mapLimitSettled(
    Array.from({ length: 20 }, (_, index) => index),
    4,
    async (index) => {
      active++;
      maxActive = Math.max(maxActive, active);
      await Promise.resolve();
      visited.push(index);
      active--;
      if (index === 3 || index === 11) throw new Error(`rejected ${index}`);
      return index * 2;
    },
  );

  assert.equal(maxActive, 4);
  assert.deepEqual(
    visited.sort((left, right) => left - right),
    Array.from({ length: 20 }, (_, i) => i),
  );
  assert.equal(results.filter((result) => result.status === "fulfilled").length, 18);
  assert.deepEqual(
    results.flatMap((result) => result.status === "rejected" ? [result.reason.message] : []),
    ["rejected 3", "rejected 11"],
  );
});
