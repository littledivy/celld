const origin = (Deno.args[0] ?? "http://127.0.0.1:8080").replace(/\/$/, "");
const requests = Number(Deno.args[1] ?? "1000");
const concurrency = Number(Deno.args[2] ?? "16");
if (
  !Number.isInteger(requests) || requests < 1 || !Number.isInteger(concurrency) || concurrency < 1
) {
  throw new Error("usage: probe.ts [ORIGIN] [REQUESTS] [CONCURRENCY]");
}

function assertEquals(actual: unknown, expected: unknown, context = "value"): void {
  const actualJson = JSON.stringify(actual);
  const expectedJson = JSON.stringify(expected);
  if (actualJson !== expectedJson) {
    throw new Error(`${context}: expected ${expectedJson}, got ${actualJson}`);
  }
}

async function run<T>(path: string, count: number, check: (body: unknown) => T): Promise<T[]> {
  const results: T[] = [];
  let next = 0;
  await Promise.all(Array.from({ length: concurrency }, async () => {
    while (true) {
      const current = next++;
      if (current >= count) return;
      const response = await fetch(`${origin}${path}`, {
        signal: AbortSignal.timeout(10_000),
      });
      assertEquals(response.status, 200, `${path} request ${current}`);
      results.push(check(await response.json()));
    }
  }));
  return results;
}

const started = performance.now();
await run("/fetch", requests, (body) => {
  assertEquals(body, { source: "service-fetch", label: "cohosted-target" });
});
await run("/rpc", requests, (body) => {
  assertEquals(body, { source: "service-rpc", sum: 42 });
});
const cellRequests = Math.max(1, Math.floor(requests / 5));
const calls = await run("/cell", cellRequests, (body) => {
  const value = body as { source?: string; calls?: number };
  assertEquals(value.source, "service-cell");
  if (!Number.isInteger(value.calls)) {
    throw new Error(`invalid cell count: ${JSON.stringify(body)}`);
  }
  return value.calls!;
});
calls.sort((left, right) => left - right);
assertEquals(new Set(calls).size, cellRequests);
assertEquals(calls.at(-1)! - calls[0] + 1, cellRequests);

console.log(JSON.stringify({
  ok: true,
  fetch_requests: requests,
  rpc_requests: requests,
  cell_requests: cellRequests,
  cell_first: calls[0],
  cell_last: calls.at(-1),
  concurrency,
  elapsed_ms: Math.round(performance.now() - started),
}));
