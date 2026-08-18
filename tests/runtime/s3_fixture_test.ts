import assert from "node:assert/strict";
import { nodeLeaseTraceCoversWindow, type NodeLeaseWriteObservation } from "./s3_fixture.ts";

Deno.test("node-lease trace coverage accepts delay but rejects an authority gap", () => {
  const startedAtMs = 1_000;
  const contiguous = [
    committedWrite(900, 1_500),
    committedWrite(1_400, 2_100),
    committedWrite(2_000, 3_000),
  ];
  assert.equal(nodeLeaseTraceCoversWindow(contiguous, startedAtMs, 2_500), true);

  const delayedButSafe = [
    committedWrite(900, 1_900),
    committedWrite(1_899, 2_600),
  ];
  assert.equal(nodeLeaseTraceCoversWindow(delayedButSafe, startedAtMs, 2_500), true);

  const nestedRenewal = [
    committedWrite(900, 2_600),
    committedWrite(1_400, 2_000),
  ];
  assert.equal(nodeLeaseTraceCoversWindow(nestedRenewal, startedAtMs, 2_500), true);

  const suppressedRenewal = [
    committedWrite(900, 1_500),
    committedWrite(1_501, 2_600),
  ];
  assert.equal(nodeLeaseTraceCoversWindow(suppressedRenewal, startedAtMs, 2_500), false);
  assert.equal(
    nodeLeaseTraceCoversWindow([committedWrite(900, 2_500)], startedAtMs, 2_500),
    false,
    "authority must extend beyond the observation boundary",
  );
});

function committedWrite(
  committedAtMs: number,
  expiresMs: number,
): NodeLeaseWriteObservation {
  return {
    key: "nodes/router.json",
    attemptedAtMs: committedAtMs - 1,
    expiresMs,
    committedAtMs,
    completedAtMs: committedAtMs,
    responseStatus: 200,
    error: null,
  };
}
