import assert from "node:assert/strict";
import { verifyStatefulCutover } from "./stateful-cutover.ts";
import { CutoverCounter } from "./stateful-cutover/index.js";

function summary(version: "A" | "B", baseline: number, final: number, cell = "run-1") {
  return {
    schema: 1,
    type: "stateful_cutover_phase",
    ok: true,
    cell,
    expected_version: version,
    expected_created_by: "A",
    interval: { baseline, final, writes: final - baseline },
  };
}

Deno.test("stateful cutover proof requires adjacent deployment and restart intervals", () => {
  assert.deepEqual(
    verifyStatefulCutover(
      summary("A", 1, 201),
      summary("B", 202, 402),
      summary("B", 403, 603),
    ),
    {
      schema: 1,
      phases: {
        version_a: {
          version: "A",
          created_by: "A",
          cell: "run-1",
          baseline: 1,
          final: 201,
          writes: 200,
        },
        version_b: {
          version: "B",
          created_by: "A",
          cell: "run-1",
          baseline: 202,
          final: 402,
          writes: 200,
        },
        version_b_restart: {
          version: "B",
          created_by: "A",
          cell: "run-1",
          baseline: 403,
          final: 603,
          writes: 200,
        },
      },
      boundaries: [
        { transition: "deployment", expected_baseline: 202, observed_baseline: 202 },
        { transition: "restart", expected_baseline: 403, observed_baseline: 403 },
      ],
    },
  );
});

Deno.test("stateful cutover proof rejects reset, skipped, and vacuous state", () => {
  assert.throws(
    () => verifyStatefulCutover(summary("A", 1, 201), summary("B", 1, 201), summary("B", 202, 402)),
    /deployment did not preserve adjacent state/,
  );
  assert.throws(
    () =>
      verifyStatefulCutover(summary("A", 1, 201), summary("B", 203, 403), summary("B", 404, 604)),
    /expected baseline 202, got 203/,
  );
  const vacuous = summary("A", 1, 1);
  assert.throws(
    () => verifyStatefulCutover(vacuous, summary("B", 2, 202), summary("B", 203, 403)),
    /interval is not gap-free/,
  );
});

Deno.test("stateful cutover proof rejects wrong code, marker, or identity", () => {
  const wrongVersion = { ...summary("B", 202, 402), expected_version: "A" };
  assert.throws(
    () => verifyStatefulCutover(summary("A", 1, 201), wrongVersion, summary("B", 403, 603)),
    /served A, expected B/,
  );
  const wrongMarker = { ...summary("B", 202, 402), expected_created_by: "B" };
  assert.throws(
    () => verifyStatefulCutover(summary("A", 1, 201), wrongMarker, summary("B", 403, 603)),
    /lost its version-A creation marker/,
  );
  assert.throws(
    () =>
      verifyStatefulCutover(
        summary("A", 1, 201),
        summary("B", 202, 402, "other-cell"),
        summary("B", 403, 603),
      ),
    /same Durable Object/,
  );
});

Deno.test("stateful cutover fixture persists its creation marker", async () => {
  const values = new Map<string, unknown>();
  const storage = {
    get: (key: string) => Promise.resolve(values.get(key)),
    put: (entries: Record<string, unknown>) => {
      for (const [key, value] of Object.entries(entries)) values.set(key, value);
      return Promise.resolve();
    },
  };
  const counter = new CutoverCounter({ storage });
  assert.deepEqual(await (await counter.fetch()).json(), {
    source: "stateful-cutover",
    version: "baseline",
    created_by: "baseline",
    count: 1,
  });
  assert.deepEqual(await (await counter.fetch()).json(), {
    source: "stateful-cutover",
    version: "baseline",
    created_by: "baseline",
    count: 2,
  });
});
