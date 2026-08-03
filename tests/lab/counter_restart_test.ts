import assert from "node:assert/strict";
import { verifyCounterRestart } from "./counter-restart.ts";

function summary(baseline: number, final: number, writes = 200) {
  return {
    schema: 1,
    example: "counter",
    requested_load_requests: writes,
    failures: 0,
    checks: [{
      name: "gap-free serialized counter",
      passed: true,
      detail: { baseline, final },
    }],
  };
}

Deno.test("counter restart proof requires adjacent gap-free intervals", () => {
  assert.deepEqual(
    verifyCounterRestart(summary(2025, 2225), summary(2226, 2426)),
    {
      schema: 1,
      before: { baseline: 2025, final: 2225, writes: 200 },
      after: { baseline: 2226, final: 2426, writes: 200 },
      generation_boundary: {
        expected_baseline: 2226,
        observed_baseline: 2226,
      },
    },
  );
});

Deno.test("counter restart proof rejects a reset or skipped generation edge", () => {
  assert.throws(
    () => verifyCounterRestart(summary(2025, 2225), summary(0, 200)),
    /expected baseline 2226, got 0/,
  );
  assert.throws(
    () => verifyCounterRestart(summary(2025, 2225), summary(2227, 2427)),
    /expected baseline 2226, got 2227/,
  );
});

Deno.test("counter restart proof rejects a vacuous or internally gapped probe", () => {
  assert.throws(
    () => verifyCounterRestart(summary(2025, 2224), summary(2225, 2425)),
    /interval is not gap-free/,
  );
  assert.throws(
    () => verifyCounterRestart(summary(2025, 2025, 0), summary(2026, 2226)),
    /interval is not gap-free/,
  );
});
