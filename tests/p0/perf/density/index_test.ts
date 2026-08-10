import { Cell } from "./index.js";

const assertEquals = (actual: unknown, expected: unknown, message: string) => {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
  }
};

Deno.test("density emits a structured console record only when requested", async () => {
  const values = new Map<string, unknown>();
  const state = {
    storage: {
      get: (key: string) => Promise.resolve(values.get(key)),
      put: (key: string, value: unknown) => {
        values.set(key, value);
        return Promise.resolve();
      },
    },
  };
  const cell = new Cell(state, {});
  const records: string[] = [];
  const originalLog = console.log;
  console.log = (...parts: unknown[]) => records.push(parts.join(" "));
  try {
    await cell.fetch(new Request("https://density.test/w/hot-0/write?write_id=1"));
    assertEquals(records, [], "ordinary workload requests must stay silent");

    const response = await cell.fetch(
      new Request("https://density.test/w/hot-0/write?heap_kb=1&write_id=2&console_log=1"),
    );
    assertEquals(response.status, 200, "diagnostic request must succeed");
    assertEquals(records.length, 1, "diagnostic request must emit one record");
    assertEquals(JSON.parse(records[0]), {
      event: "density.request",
      path: "/w/hot-0/write",
      heap_kb: 1,
      write_id: "2",
      write_applied: true,
      writes: 2,
    }, "diagnostic record");
  } finally {
    console.log = originalLog;
  }
});
