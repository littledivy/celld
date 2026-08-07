import assert from "node:assert/strict";
import {
  chainBenchmark,
  mapLimitSettled,
  recordFailure,
  runBoundedRoundRobin,
  summarizeGroupObservations,
} from "./actor-bench.ts";

Deno.test("actor rings run closed-loop without self-queueing", async () => {
  const active = new Map<string, number>();
  const maxActive = new Map<string, number>();
  const originalFetch = globalThis.fetch;
  globalThis.fetch = (async (input: string | URL | Request) => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    const prefix = url.searchParams.get("prefix")!;
    const inFlight = (active.get(prefix) ?? 0) + 1;
    active.set(prefix, inFlight);
    maxActive.set(prefix, Math.max(maxActive.get(prefix) ?? 0, inFlight));
    await new Promise((resolve) => setTimeout(resolve, prefix.endsWith("-0") ? 5 : 0));
    active.set(prefix, inFlight - 1);
    const size = Number(url.searchParams.get("size"));
    const hops = Number(url.searchParams.get("hops"));
    const finalIndex = hops % size;
    return Response.json({
      ok: true,
      prefix,
      size,
      hops,
      final_index: finalIndex,
      actor_id: "0".repeat(64),
      actor_name: `${prefix}-${finalIndex}`,
    });
  }) as typeof fetch;

  try {
    const summary = await chainBenchmark({
      ingresses: ["http://driver.invalid"],
      mode: "ring",
      durationMs: 100,
      concurrency: 4,
      actors: 8,
      hops: 10,
      ringSize: 10,
      sockets: 0,
      requestTimeoutMs: 1_000,
      prefix: "closed-loop",
    });
    assert.equal(summary.schema, 4);
    assert.equal(summary.scheduler, "closed_loop_per_group");
    assert.equal(summary.failures, 0);
    assert.equal(summary.group_fairness.max_in_flight_per_group.max, 1);
    assert.deepEqual(new Set(maxActive.values()), new Set([1]));
  } finally {
    globalThis.fetch = originalFetch;
  }
});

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

Deno.test("actor scheduler visits every group before repeating a fast group", async () => {
  const groups = Array.from({ length: 10 }, (_, index) => index);
  const visited: number[] = [];

  await runBoundedRoundRobin(
    groups,
    2,
    () => visited.length < groups.length,
    async (group) => {
      visited.push(group);
      await new Promise((resolve) => setTimeout(resolve, group === 0 ? 10 : 0));
    },
  );

  assert.deepEqual(new Set(visited), new Set(groups));
  assert.equal(visited.length, groups.length);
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

Deno.test("actor benchmark bounds high-cardinality error samples", () => {
  const counts: Record<string, number> = {};
  const samples: Record<string, string[]> = {};
  for (let index = 0; index < 20; index++) {
    recordFailure(
      counts,
      samples,
      new Error(
        `500 http://node/ring?prefix=ring-${index}: ` +
          "DurableObjectRoutingError: The Durable Object owner is currently unreachable",
      ),
    );
  }
  recordFailure(
    counts,
    samples,
    new DOMException("The operation was aborted due to timeout", "TimeoutError"),
  );
  recordFailure(
    counts,
    samples,
    new Error("500 http://node/ring: timed out waiting for resident capacity"),
  );

  assert.deepEqual(counts, {
    owner_unreachable: 20,
    client_timeout: 1,
    resident_capacity_wait_timeout: 1,
  });
  assert.equal(samples.owner_unreachable.length, 3);
  assert.equal(samples.client_timeout.length, 1);
  assert.equal(samples.resident_capacity_wait_timeout.length, 1);
});

Deno.test("actor chain summary exposes starved and overlapping groups", () => {
  const summary = summarizeGroupObservations([
    {
      requests: 4,
      successes: 3,
      failures: 1,
      inFlight: 0,
      maxInFlight: 2,
      latencies: [10, 20, 30],
    },
    {
      requests: 2,
      successes: 0,
      failures: 2,
      inFlight: 0,
      maxInFlight: 1,
      latencies: [],
    },
    {
      requests: 0,
      successes: 0,
      failures: 0,
      inFlight: 0,
      maxInFlight: 0,
      latencies: [],
    },
  ]);

  assert.equal(summary.groups, 3);
  assert.equal(summary.groups_attempted, 2);
  assert.equal(summary.groups_succeeded, 1);
  assert.equal(summary.groups_starved, 2);
  assert.deepEqual(summary.starved_group_sample, [1, 2]);
  assert.equal(summary.groups_overlapped, 1);
  assert.deepEqual(summary.overlapped_group_sample, [0]);
  assert.equal(summary.requests_per_group.max, 4);
  assert.equal(summary.successes_per_group.max, 3);
  assert.equal(summary.successful_latency_p99_ms.p99, 30);
  assert.deepEqual(summary.least_progress_groups.map((group) => group.group), [2, 1, 0]);
});

// "reentrant Worker collisions retain a stateless fallback" was here, and it
// is gone with the thing it guarded.
//
// It asserted that a Worker fetch reaching a cell isolate mid-event was
// handed back to the shell rather than run nested. That question only
// exists while delivery nests: a cell event is an entry driven by its own
// task now, so a Worker fetch always runs where it arrives and there is no
// collision to fall back from. `celld_logic::schedule::route_worker_fetch`,
// its DST module and its design doc were retired for the same reason — see
// designs/deleting-the-pump.md.
//
// It also stands as an argument against its own shape: it proved a
// behaviour by grepping js.rs for an implementation detail, so it went
// stale the moment that implementation was right to change, and reported
// the property as gone when only the spelling had moved.
