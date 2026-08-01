import assert from "node:assert/strict";
import { assertGapFree } from "./release-lab/example-probe.ts";

Deno.test("public example probe accepts a gap-free concurrent sequence", () => {
  assert.doesNotThrow(() => assertGapFree([14, 12, 13, 11], 11, 4, "counter"));
});

Deno.test("public example probe rejects missing and duplicate values", () => {
  assert.throws(() => assertGapFree([11, 12, 12, 14], 11, 4, "counter"), /expected 13/);
  assert.throws(() => assertGapFree([11, 12, 13], 11, 4, "counter"), /expected 4 values/);
});
