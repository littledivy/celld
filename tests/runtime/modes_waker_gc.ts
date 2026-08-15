// Wake entries and the garbage collection behind them: the death sweep,
// marker GC across overlapping generations, and dead-node reconciliation.
// Extracted verbatim from runtime_modes.ts.
import assert from "node:assert/strict";
import {
  availableLoopbackPort,
  binary,
  managedBucket,
  origin,
  PEER_PROTOCOL_VERSION,
  requiresDebugBuild,
  skipFlakyUnderLoad,
  stop,
  waitForBody,
  waitForJson,
} from "./modes_shared.ts";

export async function wakeEntriesMirrorCommittedAlarms(): Promise<void> {
  const source = `
    export class Agent {
      constructor(state) { this.state = state; }
      async fetch(request) {
        if (new URL(request.url).pathname === "/arm") {
          // past the 5 s sweep tick, so at least one sweep sees it armed
          const due = Date.now() + 8000;
          await this.state.storage.setAlarm(due);
          return new Response(String(due));
        }
        const fires = (await this.state.storage.get("fires")) ?? 0;
        return new Response(JSON.stringify({
          fires,
          pending: await this.state.storage.getAlarm(),
        }));
      }
      async alarm() {
        const fires = (await this.state.storage.get("fires")) ?? 0;
        await this.state.storage.put("fires", fires + 1);
      }
    }
    export default {
      fetch(request, env) {
        return env.AGENT.getByName("wake-entries").fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Agent"],
    sqliteClasses: ["Agent"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "AGENT",
        class_name: "Agent",
      }],
    },
  });
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-wake-entries-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtimeDirectory,
      CELLD_TTL_MS: "60000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      // the alarm is ~8 s out; a 2 s residency window puts it on the
      // hibernate-behind-an-entry path instead of keeping the cell pinned,
      // and a 3 s idle threshold makes the cell REALLY hibernate so the
      // firing is a wake activation (which latches the restored alarm).
      CELLD_ALARM_RESIDENT_MS: "2000",
      CELLD_IDLE_EVICT_S: "3",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  // wake/waker.json is the per-fleet waker lease, not an alarm entry: it is
  // renewed on a tick, so counting it would make every assertion below a
  // function of elapsed time rather than of committed alarms.
  const isEntry = (pathname: string) =>
    pathname.includes("/wake/") && !pathname.includes("waker.json");
  const wakePuts = () =>
    bucket.requests.filter((request) => request.method === "PUT" && isEntry(request.pathname));
  const wakeDeletes = () =>
    bucket.requests.filter((request) => request.method === "DELETE" && isEntry(request.pathname));
  try {
    const armed = await waitForJson(port, "/arm").catch(() => null);
    // /arm returns a bare number; refetch as text via waitForBody-style poll
    if (armed === null) {
      const deadline = Date.now() + 20_000;
      let ok = false;
      while (Date.now() < deadline && !ok) {
        try {
          const response = await fetch(`http://127.0.0.1:${port}/arm`, {
            signal: AbortSignal.timeout(500),
          });
          ok = /^\d+$/.test(await response.text());
        } catch {
          await new Promise((resolve) => setTimeout(resolve, 100));
        }
      }
      assert.ok(ok, "the fixture must arm its alarm");
    }
    // one sweep tick (5 s) must mirror the committed alarm into the bucket
    const putDeadline = Date.now() + 12_000;
    while (wakePuts().length === 0 && Date.now() < putDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    const puts = wakePuts();
    assert.ok(puts.length > 0, "an armed alarm must produce a wake entry");
    const key = decodeURIComponent(
      puts[0].pathname.replace("/managed-test/", ""),
    );
    assert.match(
      key,
      /^wake\/\d{4}-\d{2}-\d{2}T\d{2}:\d{2}\/Agent:/,
      "wake entries are time-bucketed by due minute",
    );
    const entry = bucket.readText(key);
    assert.ok(entry !== undefined, "the wake entry must exist in the bucket");
    assert.match(entry, /"due_ms":\d+/);

    // the alarm fires ~8 s after arming; the consume must delete the entry
    const deleteDeadline = Date.now() + 20_000;
    while (wakeDeletes().length === 0 && Date.now() < deleteDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    assert.ok(
      wakeDeletes().length > 0,
      "a consumed alarm must delete its wake entry",
    );
    assert.equal(
      bucket.readText(key),
      undefined,
      "the fired alarm's entry must be gone from the bucket",
    );
    const fired = await waitForJson(port, "/");
    assert.equal(fired.fires, 1, "the alarm handler must have run exactly once");
    assert.equal(fired.pending, null);

    // quiet-fleet gate: with no alarm armed, the flusher produces ZERO
    // wake-prefix operations — cost is O(changed alarms), never O(time).
    // The fired cell was a WAKE activation, so its activation-alarm latch
    // held the restored due time; the sweep must consume that hint exactly
    // once. A stale latch re-adopts a phantom entry and re-deletes it every
    // cycle — this window measures the woken-then-consumed RESIDENT cell,
    // which the fleet observed costing 2.5 s of every maintenance cycle.
    // Keep the cell resident with traffic from the moment the fire is
    // observed (requests are not wake-prefix ops); the 3 s idle threshold
    // would otherwise hibernate it and reset the latch by accident. One
    // settle cycle absorbs the legitimate consume delete, then the strict
    // window runs while the woken cell stays resident.
    const wakeOps = () => bucket.requests.filter((request) => isEntry(request.pathname)).length;
    const settleDeadline = Date.now() + 6_000;
    while (Date.now() < settleDeadline) {
      await waitForJson(port, "/");
      await new Promise((resolve) => setTimeout(resolve, 1_000));
    }
    const quietBaseline = wakeOps();
    const quietDeadline = Date.now() + 12_000;
    while (Date.now() < quietDeadline) {
      await waitForJson(port, "/");
      await new Promise((resolve) => setTimeout(resolve, 1_000));
    }
    assert.equal(
      wakeOps(),
      quietBaseline,
      "a woken cell's consumed alarm must not produce recurring wake-prefix operations",
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

export async function completedDeathSweepRetiresOnlyExpiredNodeLeases(): Promise<void> {
  if (skipFlakyUnderLoad("completedDeathSweepRetiresOnlyExpiredNodeLeases")) return;
  const bucket = managedBucket(
    `export class Agent {
       fetch() { return new Response("waker-gc-filled"); }
     }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname === "/fill"
           ? env.AGENT.getByName("capacity-sentinel").fetch(request)
           : new Response("waker-gc-ready");
       }
     };`,
    {
      doClasses: ["Agent"],
      sqliteClasses: ["Agent"],
      rawMetadata: {
        bindings: [{
          type: "durable_object_namespace",
          name: "AGENT",
          class_name: "Agent",
        }],
      },
      // Longer than the three-tick role TTL. A second runtime will start a
      // duplicate index scan unless the first holder renews while blocked.
      listDelay: { prefixIncludes: "node-cells/", milliseconds: 600 },
    },
  );
  const runtimeDirectories = await Promise.all([
    Deno.makeTempDir({ prefix: "celld-waker-gc-a-" }),
    Deno.makeTempDir({ prefix: "celld-waker-gc-b-" }),
  ]);
  const ports = [availableLoopbackPort(), availableLoopbackPort()];
  bucket.writeText(
    "nodes/expired-waker-gc.json",
    JSON.stringify({
      node: "expired-waker-gc",
      expires_ms: 0,
      ownership_index_generation: "generation-a",
    }),
  );
  bucket.writeText(
    "nodes/expired-waker-gc-2.json",
    JSON.stringify({
      node: "expired-waker-gc-2",
      expires_ms: 0,
      ownership_index_generation: "generation-b",
    }),
  );
  bucket.writeText(
    "nodes/live-waker-gc.json",
    JSON.stringify({
      node: "live-waker-gc",
      expires_ms: Date.now() + 60_000,
      addr: "127.0.0.1:1",
      peer_protocol: PEER_PROTOCOL_VERSION,
    }),
  );
  bucket.writeText(
    "cells/live-waker-gc-cell/own.json",
    JSON.stringify({ node: "live-waker-gc", epoch: 1 }),
  );
  const staleMarker = "node-cells/expired-waker-gc/generation-a/live-waker-gc-cell";
  bucket.writeText(staleMarker, "");
  for (let generation = 0; generation < 100; generation++) {
    bucket.writeText(
      `cells/live-waker-gc-cell/ltx/e1/${generation}.ltx`,
      "replica-fixture",
    );
  }
  const children = runtimeDirectories.map((runtimeDirectory, index) =>
    new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${ports[index]}`,
      ],
      env: {
        TMPDIR: runtimeDirectory,
        CELLD_NODE: `waker-gc-current-${index}`,
        CELLD_TTL_MS: "1000",
        // Bucket posture pinned: this suite asserts pre-fleet-default
        // semantics (idle I/O counts, ack-time C1 reads).
        CELLD_DURABILITY: "bucket",
        CELLD_WAKER_TICK_MS: "100",
        CELLD_MAX_RESIDENT_CELLS: "1",
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        RUST_LOG: "error",
      },
      stdout: "null",
      stderr: "inherit",
    }).spawn()
  );
  try {
    await Promise.all(ports.map((port) => waitForBody(port, "waker-gc-ready")));
    const deadline = Date.now() + 5_000;
    while (
      bucket.readText("nodes/expired-waker-gc.json") !== undefined &&
      Date.now() < deadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.equal(
      bucket.readText("nodes/expired-waker-gc.json"),
      undefined,
      "completed dead-node reconciliation must retire its expired node-session record",
    );
    assert.equal(
      bucket.readText("nodes/expired-waker-gc-2.json"),
      undefined,
      "one death-sweep batch must retire every expired node-session record",
    );
    assert.ok(
      bucket.readText("nodes/live-waker-gc.json") !== undefined,
      "the waker must not retire a live node lease",
    );
    assert.ok(
      bucket.readText("nodes/waker-gc-current-0.json") !== undefined &&
        bucket.readText("nodes/waker-gc-current-1.json") !== undefined,
      "the wakers must preserve their own authoritative node leases",
    );
    assert.ok(
      bucket.requests.some((request) =>
        request.method === "DELETE" &&
        request.pathname.includes("/nodes/expired-waker-gc.json")
      ),
      "node-session retirement must issue a conditional bucket delete",
    );
    assert.equal(
      bucket.requests.filter((request) =>
        request.method === "GET" &&
        (request.pathname === "/managed-test/" || request.pathname === "/managed-test") &&
        new URLSearchParams(request.search).get("prefix") === "cells/"
      ).length,
      0,
      "indexed dead nodes must not scan the fleet-wide cell corpus",
    );
    assert.equal(
      bucket.requests.filter((request) =>
        request.method === "GET" &&
        (request.pathname === "/managed-test/" || request.pathname === "/managed-test") &&
        new URLSearchParams(request.search).get("prefix") === "node-cells/"
      ).length,
      1,
      "one node-index LIST must cover the complete dead-node batch",
    );
    assert.equal(
      bucket.requests.filter((request) =>
        request.method === "GET" &&
        request.pathname === "/managed-test/cells/live-waker-gc-cell/own.json"
      ).length,
      0,
      "marker GC must not read cell ownership",
    );
    assert.equal(
      bucket.readText(staleMarker),
      undefined,
      "retiring an indexed node must delete its generation's markers",
    );
    assert.ok(
      bucket.requests.some((request) =>
        request.method === "DELETE" &&
        request.pathname.endsWith(`/${staleMarker}`)
      ),
      "node-index cleanup must issue a marker delete before retirement",
    );

    // A dead generation whose cell is never requested again: GC retires the
    // markers and the node record without touching ownership. Takeover is
    // lazy — the stale ownership record remains until real demand CASes it —
    // and the waker must not spend an activation on it.
    const orphanStart = bucket.requests.length;
    const orphanDeadNode = "expired-waker-gc-orphan";
    const orphanCell = "waker-gc-orphan-cell";
    const orphanMarker = `node-cells/${orphanDeadNode}/generation-c/${orphanCell}`;
    bucket.writeText(
      `nodes/${orphanDeadNode}.json`,
      JSON.stringify({
        node: orphanDeadNode,
        expires_ms: 0,
        ownership_index_generation: "generation-c",
      }),
    );
    bucket.writeText(
      `cells/${orphanCell}/own.json`,
      JSON.stringify({ node: orphanDeadNode, epoch: 1 }),
    );
    bucket.writeText(orphanMarker, "");
    const orphanDeadline = Date.now() + 10_000;
    while (
      bucket.readText(`nodes/${orphanDeadNode}.json`) !== undefined &&
      Date.now() < orphanDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.equal(
      bucket.readText(`nodes/${orphanDeadNode}.json`),
      undefined,
      "marker GC must eventually retire its dead node",
    );
    assert.equal(
      bucket.readText(orphanMarker),
      undefined,
      "the dead generation's marker must be gone",
    );
    assert.deepEqual(
      JSON.parse(bucket.readText(`cells/${orphanCell}/own.json`) ?? "{}"),
      { node: orphanDeadNode, epoch: 1 },
      "GC must leave the stale ownership record for lazy takeover",
    );
    assert.equal(
      bucket.requests.slice(orphanStart).filter((request) =>
        request.method === "GET" &&
        request.pathname === `/managed-test/cells/${orphanCell}/own.json`
      ).length,
      0,
      "GC must not read or activate the orphaned cell",
    );

    // A pre-index (generation-less) node has no marker debris: it retires
    // directly, with no fleet-wide corpus scan and no ownership reads.
    const legacyStart = bucket.requests.length;
    bucket.writeText(
      "nodes/legacy-waker-gc.json",
      JSON.stringify({ node: "legacy-waker-gc", expires_ms: 0 }),
    );
    const legacyDeadline = Date.now() + 5_000;
    while (
      bucket.readText("nodes/legacy-waker-gc.json") !== undefined &&
      Date.now() < legacyDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.equal(
      bucket.readText("nodes/legacy-waker-gc.json"),
      undefined,
      "a pre-index node must retire without a legacy corpus scan",
    );
    const legacyRequests = bucket.requests.slice(legacyStart);
    assert.equal(
      legacyRequests.filter((request) =>
        request.method === "GET" &&
        (request.pathname === "/managed-test/" || request.pathname === "/managed-test") &&
        new URLSearchParams(request.search).get("prefix") === "cells/"
      ).length,
      0,
      "generation-less retirement must not scan the fleet-wide cell corpus",
    );
  } finally {
    await stop(children, [bucket.server], runtimeDirectories);
  }
}

export async function markerGcRetiresOverlappingGenerationsWithoutOwnershipReads(): Promise<void> {
  const blockedCell = "waker-dedupe-blocked-cell";
  const liveCell = "waker-dedupe-live-cell";
  const partialNode = "expired-waker-dedupe-a-partial";
  const partialGeneration = "generation-partial";
  const overlapNode = "expired-waker-dedupe-z-overlap";
  const overlapGeneration = "generation-overlap";
  const reconciledMarker = `node-cells/${partialNode}/${partialGeneration}/${liveCell}`;
  const overlapMarker = `node-cells/${overlapNode}/${overlapGeneration}/${liveCell}`;
  const blockedMarker = `node-cells/${partialNode}/${partialGeneration}/${blockedCell}`;
  const bucket = managedBucket(
    `export class Agent {
       fetch() { return new Response("waker-dedupe-agent"); }
     }
     export default {
       fetch() { return new Response("waker-dedupe-ready"); }
     };`,
    {
      doClasses: ["Agent"],
      sqliteClasses: ["Agent"],
      // Longer than the three-tick role TTL, proving the elected waker renews
      // while discovery is in flight.
      listDelay: { prefixIncludes: "node-cells/", milliseconds: 600 },
      // Marker GC never reads cell ownership. If an implementation regresses
      // into per-cell ownership revalidation, this delay makes the pass miss
      // the observation deadline instead of passing slowly.
      cellOwnershipDelay: {
        keyIncludes: blockedCell,
        milliseconds: 15_000,
      },
    },
  );
  bucket.writeText(
    "nodes/waker-dedupe-live-owner.json",
    JSON.stringify({
      node: "waker-dedupe-live-owner",
      expires_ms: Date.now() + 60_000,
      addr: "127.0.0.1:1",
      peer_protocol: PEER_PROTOCOL_VERSION,
    }),
  );
  bucket.writeText(
    `cells/${liveCell}/own.json`,
    JSON.stringify({ node: "waker-dedupe-live-owner", epoch: 1 }),
  );
  bucket.writeText(
    `cells/${blockedCell}/own.json`,
    JSON.stringify({ node: partialNode, epoch: 1 }),
  );
  bucket.writeText(reconciledMarker, "");
  bucket.writeText(overlapMarker, "");
  bucket.writeText(blockedMarker, "");
  bucket.writeText(
    `nodes/${partialNode}.json`,
    JSON.stringify({
      node: partialNode,
      expires_ms: 0,
      ownership_index_generation: partialGeneration,
    }),
  );
  bucket.writeText(
    `nodes/${overlapNode}.json`,
    JSON.stringify({
      node: overlapNode,
      expires_ms: 0,
      ownership_index_generation: overlapGeneration,
    }),
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-waker-dedupe-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtimeDirectory,
      CELLD_NODE: "waker-dedupe-current",
      CELLD_TTL_MS: "1000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_WAKER_TICK_MS: "100",
      CELLD_MAX_RESIDENT_CELLS: "10",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  try {
    await waitForBody(port, "waker-dedupe-ready");
    const deadline = Date.now() + 8_000;
    while (
      (
        bucket.readText(reconciledMarker) !== undefined ||
        bucket.readText(overlapMarker) !== undefined ||
        bucket.readText(blockedMarker) !== undefined ||
        bucket.readText(`nodes/${partialNode}.json`) !== undefined ||
        bucket.readText(`nodes/${overlapNode}.json`) !== undefined
      ) &&
      Date.now() < deadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    // All three markers — including the same cell indexed by two dead
    // generations, and a cell whose ownership read is delayed 15 s — must be
    // GC'd well inside the window: deletion never waits on ownership state.
    for (
      const [marker, message] of [
        [reconciledMarker, "the first generation's marker must be gone"],
        [overlapMarker, "the overlapping generation's marker must be gone"],
        [blockedMarker, "the delayed cell's marker must be gone"],
      ] as const
    ) {
      assert.equal(bucket.readText(marker), undefined, message);
    }
    assert.ok(
      bucket.readText(`nodes/${partialNode}.json`) === undefined &&
        bucket.readText(`nodes/${overlapNode}.json`) === undefined,
      "both dead-node records must be retired after their markers",
    );
    for (const cell of [liveCell, blockedCell]) {
      assert.equal(
        bucket.requests.filter((request) =>
          request.method === "GET" &&
          request.pathname === `/managed-test/cells/${cell}/own.json`
        ).length,
        0,
        `marker GC must not read ${cell} ownership`,
      );
    }
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

export async function incompleteDeadNodeReconciliationBacksOffWithoutLosingSignals(): Promise<
  void
> {
  if (
    !requiresDebugBuild(
      "incompleteDeadNodeReconciliationBacksOffWithoutLosingSignals",
    )
  ) {
    return;
  }
  const expiredNode = "expired-waker-retry";
  const generation = "generation-retry";
  const cell = "Agent:waker-retry-cell";
  const marker = `node-cells/${expiredNode}/${generation}/${cell}`;
  const bucket = managedBucket(
    `export class Agent {
       fetch() { return new Response("waker-retry-agent"); }
     }
     export default {
       fetch() { return new Response("waker-retry-ready"); }
     };`,
    {
      doClasses: ["Agent"],
      sqliteClasses: ["Agent"],
    },
  );
  bucket.writeText(
    `nodes/${expiredNode}.json`,
    JSON.stringify({
      node: expiredNode,
      expires_ms: 0,
      ownership_index_generation: generation,
    }),
  );
  bucket.writeText(
    `cells/${cell}/own.json`,
    JSON.stringify({ node: expiredNode, epoch: 1 }),
  );
  bucket.writeText(marker, "");
  // The store rejects this generation's marker deletes: every GC pass is
  // incomplete until the fault clears.
  bucket.setDeleteFault(`node-cells/${expiredNode}/`);

  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-waker-retry-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtimeDirectory,
      CELLD_NODE: "waker-retry-current",
      CELLD_TTL_MS: "1000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_WAKER_TICK_MS: "100",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const indexScans = () =>
    bucket.requests.filter((request) =>
      request.method === "GET" &&
      (request.pathname === "/managed-test/" || request.pathname === "/managed-test") &&
      new URLSearchParams(request.search).get("prefix") === "node-cells/"
    ).length;
  try {
    await waitForBody(port, "waker-retry-ready");
    const firstAttemptDeadline = Date.now() + 5_000;
    while (indexScans() === 0 && Date.now() < firstAttemptDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assert.equal(indexScans(), 1, "the fixture must start one failed reconciliation pass");

    await new Promise((resolve) => setTimeout(resolve, 1_300));
    const scans = indexScans();
    assert.ok(scans >= 3, `reconciliation must remain retryable; observed ${scans} scans`);
    assert.ok(
      scans <= 5,
      `exponential backoff must prevent one scan per 100 ms tick; observed ${scans}`,
    );
    assert.ok(
      bucket.readText(marker) !== undefined,
      "failed marker GC must retain its indexed marker",
    );
    assert.ok(
      bucket.readText(`nodes/${expiredNode}.json`) !== undefined,
      "failed marker GC must retain its dead-node record",
    );

    // A configured node ID may be reused by another process generation. Its
    // new failure signal must not inherit the prior generation's backoff.
    const fifthAttemptDeadline = Date.now() + 2_000;
    while (indexScans() < 5 && Date.now() < fifthAttemptDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assert.equal(
      indexScans(),
      5,
      "the fixture must reach the fifth backoff before replacing its generation",
    );
    const beforeGenerationChange = indexScans();
    const replacementGeneration = "generation-retry-replacement";
    const replacementMarker = `node-cells/${expiredNode}/${replacementGeneration}/${cell}`;
    bucket.writeText(
      `nodes/${expiredNode}.json`,
      JSON.stringify({
        node: expiredNode,
        expires_ms: 0,
        ownership_index_generation: replacementGeneration,
      }),
    );
    bucket.writeText(replacementMarker, "");
    const replacementDeadline = Date.now() + 500;
    while (
      indexScans() === beforeGenerationChange &&
      Date.now() < replacementDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assert.ok(
      indexScans() > beforeGenerationChange,
      "a replacement process generation must bypass the old generation's backoff",
    );
    assert.ok(
      bucket.readText(replacementMarker) !== undefined,
      "the replacement generation's failed marker must remain retryable",
    );

    // Clearing the fault must let a later retry finish the GC and retire the
    // node record: backoff delays completion, it never abandons the debris.
    bucket.setDeleteFault(null);
    const recoveryDeadline = Date.now() + 15_000;
    while (
      (
        bucket.readText(marker) !== undefined ||
        bucket.readText(replacementMarker) !== undefined ||
        bucket.readText(`nodes/${expiredNode}.json`) !== undefined
      ) &&
      Date.now() < recoveryDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assert.equal(bucket.readText(marker), undefined, "the marker must be GC'd");
    assert.equal(
      bucket.readText(replacementMarker),
      undefined,
      "the replacement generation's marker must be GC'd",
    );
    assert.equal(
      bucket.readText(`nodes/${expiredNode}.json`),
      undefined,
      "the recovered pass must retire the dead-node record",
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}
