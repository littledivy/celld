import { Cell } from "./index.js";

const assertEquals = (actual: unknown, expected: unknown, message: string) => {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`);
  }
};

Deno.test("density emits a structured console record only when requested", async () => {
  const operations = new Map<string, number>();
  let writes = 0;
  const state = {
    storage: {
      transactionSync(callback: () => void) {
        callback();
      },
      sql: {
        exec(statement: string, ...bindings: unknown[]) {
          const sql = statement.replaceAll(/\s+/g, " ").trim();
          let rowsWritten = 0;
          if (sql.startsWith("INSERT OR IGNORE INTO mix_ops")) {
            const operation = String(bindings[0]);
            if (!operations.has(operation)) {
              operations.set(operation, Number(bindings[1]));
              rowsWritten = 1;
            }
          } else if (sql.startsWith("UPDATE mix_state")) {
            writes++;
            rowsWritten = 1;
          } else if (sql.startsWith("DELETE FROM mix_ops")) {
            for (const [operation, seen] of operations) {
              if (seen < Number(bindings[0])) operations.delete(operation);
            }
          }
          return { rowsWritten, one: () => ({ writes }) };
        },
      },
    },
  };
  const cell = new Cell(state, {});
  const records: string[] = [];
  const originalLog = console.log;
  console.log = (...parts: unknown[]) => records.push(parts.join(" "));
  try {
    await cell.fetch(new Request("https://density.test/w/hot-0/write?write_id=1"));
    const duplicate = await cell.fetch(
      new Request("https://density.test/w/hot-0/write?write_id=1"),
    );
    const duplicateBody = await duplicate.json() as { writes: number };
    assertEquals(duplicateBody.writes, 1, "a retry must not repeat the write");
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
