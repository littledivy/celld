import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import worker, { ChatRoom, DEPLOYMENT_MARKER, rollingChecksum } from "./chatroom/index.js";
import {
  deterministicJitter as alarmJitter,
  distribution as alarmDistribution,
  parseOptions as parseAlarmOptions,
} from "./alarm-probe.ts";
import {
  distribution as faultDistribution,
  parseOptions as parseFaultOptions,
  sameLedger,
} from "./fault-probe.ts";
import { createLocalCredentials } from "./r2-local-credentials.ts";
import { executeWithRetry, operationId, retryableFailure, writePath } from "./mix-policy.ts";
import { assessDriverPortCapacity, peakConnectionsPerIngress } from "./run-chat.ts";
import {
  durableMessageIds,
  generateManifest,
  mapLimit,
  missingDurableMessageIds,
  parseOptions,
  readManifest,
  remainingWorkloadMs,
} from "./swarm.ts";
import {
  achievedRequestsPerSecond,
  chooseRequest,
  finalSampleIndices,
  parseOptions as parseWorkingSetOptions,
  phasePlan,
  roomName as workingSetRoomName,
  roomScope,
  seedMessage,
} from "./working-set.ts";
import { summarizeWorkingSet } from "./summarize-working-set.ts";

Deno.test("standing HAProxy checks each celld process without routing a cell", async () => {
  const setup = await Deno.readTextFile(
    fileURLToPath(new URL("./chart/lb-setup.sh", import.meta.url)),
  );
  assert.match(setup, /option httpchk GET \/__celld\/health/);
  assert.doesNotMatch(setup, /^\s*option httpchk GET \/health\s*$/m);
  assert.match(setup, /^\s*timeout client 35s\s*$/m);
  assert.match(setup, /^\s*timeout server 30s\s*$/m);
});

Deno.test("standing telemetry export cannot let SSH consume the driver inventory", async () => {
  const exporter = await Deno.readTextFile(
    fileURLToPath(new URL("./export-mix-telemetry.sh", import.meta.url)),
  );
  assert.match(exporter, /--no-pager -o cat >"\$raw" <\/dev\/null/);
});

Deno.test("standing mix terminal failures identify the affected cell", async () => {
  const worker = await Deno.readTextFile(
    fileURLToPath(new URL("./mix-worker.ts", import.meta.url)),
  );
  assert.match(worker, /event: "mix_logical_failure"/);
  for (
    const field of [
      "cell",
      "operation",
      "attempts",
      "attempt_kinds",
      "final_kind",
      "elapsed_ms",
    ]
  ) {
    assert.match(worker, new RegExp(`\\b${field}[:,]`));
  }
});

Deno.test("standing mix operation IDs are unique across drivers and runs", () => {
  const id = operationId("driver-1", "run-a", 2, 3);
  assert.equal(id, "driver-1:run-a:2:3");
  assert.notEqual(id, operationId("driver-2", "run-a", 2, 3));
  assert.notEqual(id, operationId("driver-1", "run-b", 2, 3));
  assert.notEqual(id, operationId("driver-1", "run-a", 3, 3));
});

Deno.test("standing mix isolates each versioned durable write set", () => {
  assert.equal(
    writePath("hot retry/v1", 7, "driver:run:0:1"),
    "/w/hot%20retry%2Fv1-7/write?write_id=driver%3Arun%3A0%3A1",
  );
});

Deno.test("standing mix retries transport and server failures only", () => {
  assert.equal(retryableFailure("connect"), true);
  assert.equal(retryableFailure("timeout"), true);
  assert.equal(retryableFailure("http_500"), true);
  assert.equal(retryableFailure("http_503"), true);
  assert.equal(retryableFailure("http_409"), false);
});

Deno.test("standing mix preserves attempt failures when a retry succeeds", async () => {
  let now = 0;
  const attempts: string[] = [];
  const result = await executeWithRetry({
    deadlineMs: 1_000,
    maxAttempts: 4,
    now: () => now,
    random: () => 0.5,
    sleep: (delayMs) => {
      now += delayMs;
      return Promise.resolve();
    },
    attempt: (number) => {
      const value = number < 3 ? { ok: false, kind: "connect", retryable: true } : { ok: true };
      return Promise.resolve(value);
    },
    onAttempt: (attempt) => attempts.push(attempt.ok ? "ok" : attempt.kind!),
  });
  assert.deepEqual(result, {
    ok: true,
    attempts: 3,
    finalKind: null,
    elapsedMs: 150,
  });
  assert.deepEqual(attempts, ["connect", "connect", "ok"]);
});

Deno.test("standing mix does not retry a client failure", async () => {
  const result = await executeWithRetry({
    deadlineMs: 1_000,
    maxAttempts: 12,
    attempt: () =>
      Promise.resolve({
        ok: false,
        kind: "http_404",
        retryable: false,
      }),
  });
  assert.equal(result.ok, false);
  assert.equal(result.attempts, 1);
  assert.equal(result.finalKind, "http_404");
});

Deno.test("release chat controller rejects a driver with too few ephemeral ports", () => {
  assert.deepEqual(
    assessDriverPortCapacity(
      20_000,
      49_152,
      65_535,
      "darwin-test",
    ),
    {
      source: "darwin-test",
      first: 49_152,
      last: 65_535,
      available: 16_384,
      clients: 20_000,
      reserve_fraction: 0.1,
      required: 22_223,
      ok: false,
    },
  );
  assert.equal(
    assessDriverPortCapacity(
      20_000,
      32_768,
      60_999,
      "linux-test",
    ).ok,
    true,
  );
});

Deno.test("release chat controller budgets ephemeral ports per ingress", () => {
  assert.deepEqual(
    peakConnectionsPerIngress(
      [
        { kind: "connect", client: 0, ingress: 0 },
        { kind: "connect", client: 1, ingress: 0 },
        { kind: "connect", client: 2, ingress: 1 },
        { kind: "reconnect", client: 1, ingress: 1 },
        { kind: "close", client: 2 },
        { kind: "connect", client: 3, ingress: 1 },
      ],
      4,
      2,
    ),
    [2, 2],
  );
  assert.throws(
    () =>
      peakConnectionsPerIngress(
        [{ kind: "connect", client: 0, ingress: 2 }],
        1,
        2,
      ),
    /invalid ingress/,
  );
});

Deno.test("release swarm holds idle sockets for the declared duration", () => {
  assert.equal(remainingWorkloadMs(1_000, 10_000, 4_500), 6_500);
  assert.equal(remainingWorkloadMs(1_000, 10_000, 12_000), 0);
  assert.throws(
    () => remainingWorkloadMs(1_000, -1, 1_000),
    /invalid workload timing/,
  );
});

Deno.test("release swarm durability oracle rejects a missing traced message", () => {
  const expected = new Set(["message-1", "message-2", "message-3"]);
  assert.deepEqual(
    missingDurableMessageIds(expected, new Set(["message-1", "message-3"])),
    ["message-2"],
  );
  assert.deepEqual(
    missingDurableMessageIds(expected, expected),
    [],
  );
});

Deno.test("release swarm verification settles every room after one fails", async () => {
  let releaseSlow = () => {};
  const slow = new Promise<void>((resolve) => {
    releaseSlow = resolve;
  });
  const completed: string[] = [];
  const failed: string[] = [];
  let settled = false;

  const verification = mapLimit(
    ["failed", "slow", "after-failure"],
    2,
    async (room) => {
      if (room === "failed") throw new Error("injected room failure");
      if (room === "slow") await slow;
      completed.push(room);
    },
  ).then((failures) => {
    failed.push(...failures.map(({ value }) => value));
    settled = true;
  });

  await Promise.resolve();
  await Promise.resolve();
  assert.equal(settled, false, "verification must wait for an in-flight room");
  releaseSlow();
  await verification;

  assert.deepEqual(failed, ["failed"]);
  assert.deepEqual(completed.sort(), ["after-failure", "slow"]);
});

Deno.test("release working-set hill fixes disjoint cohorts and an exact corpus", () => {
  const options = parseWorkingSetOptions([
    "--manifest",
    "manifest.json",
    "--namespace",
    "lru-run",
    "--cells",
    "100000",
    "--resident-target",
    "10000",
    "--hot-cells",
    "8000",
    "--phase-duration-seconds",
    "300",
    "--request-rate",
    "200",
    "--final-sample",
    "10000",
  ]);
  assert.deepEqual(
    phasePlan(options).map(({ name, hotStart, hotCells, hotTrafficFraction }) => ({
      name,
      hotStart,
      hotCells,
      hotTrafficFraction,
    })),
    [
      {
        name: "stable_hotset",
        hotStart: 0,
        hotCells: 8_000,
        hotTrafficFraction: 0.9,
      },
      {
        name: "shifted_hotset",
        hotStart: 10_000,
        hotCells: 8_000,
        hotTrafficFraction: 0.9,
      },
      {
        name: "uniform_thrash",
        hotStart: null,
        hotCells: 0,
        hotTrafficFraction: 0,
      },
    ],
  );
  assert.equal(workingSetRoomName("lru-run", 42), "lru-lru-run-cell-000042");
  assert.equal(
    roomScope("lru-run", 42),
    "ChatRoom:331f47b76ab90a785b666104c4a03004e6effb5326aeb2668bb6b8c9fa376264",
  );
  assert.notEqual(seedMessage("lru-run", 42).checksum, seedMessage("lru-run", 43).checksum);
  const sample = finalSampleIndices(100_000, 10_000, 20260731);
  assert.equal(sample.length, 10_000);
  assert.equal(new Set(sample).size, sample.length);
  assert.ok(sample.every((index) => index >= 0 && index < 100_000));
});

Deno.test("release working-set traffic distinguishes hot, cold, and uniform cells", () => {
  const options = parseWorkingSetOptions([
    "--manifest",
    "manifest.json",
    "--namespace",
    "selection",
    "--cells",
    "100",
    "--resident-target",
    "10",
    "--hot-cells",
    "8",
    "--final-sample",
    "10",
  ]);
  const [stable, shifted, uniform] = phasePlan(options);
  let values = [0.5, 0.25];
  assert.deepEqual(chooseRequest(stable, 100, () => values.shift()!), {
    index: 0,
    cohort: "hot",
  });
  values = [0.95, 0.5];
  assert.deepEqual(chooseRequest(stable, 100, () => values.shift()!), {
    index: 54,
    cohort: "cold",
  });
  values = [0.5, 0.5];
  assert.deepEqual(chooseRequest(shifted, 100, () => values.shift()!), {
    index: 12,
    cohort: "hot",
  });
  assert.deepEqual(chooseRequest(uniform, 100, () => 0.5), {
    index: 50,
    cohort: "uniform",
  });
});

Deno.test("release working-set throughput excludes the quiet settle period", () => {
  assert.equal(achievedRequestsPerSecond(6_001, 30_000), 200.03);
  assert.equal(achievedRequestsPerSecond(6_001, 42_471), 141.3);
});

Deno.test("release working-set summary gates recent residency and pressure eviction", async () => {
  const directory = await Deno.makeTempDir();
  const journals = `${directory}/journals`;
  await Deno.mkdir(journals);
  try {
    const namespace = "summary";
    const driver = [
      {
        at: "2026-07-31T00:00:00.000Z",
        type: "run_start",
        namespace,
        cells: 20,
        resident_target: 10,
        hot_cells: 4,
      },
      {
        at: "2026-07-31T00:00:10.000Z",
        type: "phase_start",
        phase: "stable_hotset",
        hotStart: 0,
      },
      ...Array.from({ length: 10 }, (_, cell) => ({
        at: "2026-07-31T00:00:20.000Z",
        type: "request",
        phase: "stable_hotset",
        request: cell,
        cell,
        outcome: "success",
      })),
      {
        at: "2026-07-31T00:01:00.000Z",
        type: "phase_summary",
        phase: "stable_hotset",
        failures: 0,
      },
      {
        at: "2026-07-31T00:01:01.000Z",
        type: "working_set_summary",
        ok: true,
      },
    ];
    await Deno.writeTextFile(
      `${directory}/working-set.jsonl`,
      driver.map((event) => JSON.stringify(event)).join("\n") + "\n",
    );
    const lines = Array.from(
      { length: 11 },
      (_, cell) =>
        `2026-07-31T00:00:15.${String(cell).padStart(3, "0")}000Z INFO celld: ` +
        `cell isolate startup completed event="cell_isolate_startup_timing" ` +
        `outcome="ready" scope=${roomScope(namespace, cell)}`,
    );
    lines.push(
      `2026-07-31T00:00:30.000000Z INFO celld: hibernated and released under pressure ` +
        `scope=${roomScope(namespace, 10)} epoch=1 idle_s=1`,
    );
    await Deno.writeTextFile(`${journals}/n1.txt`, lines.join("\n") + "\n");
    const report = await summarizeWorkingSet({
      results: `${directory}/working-set.jsonl`,
      journals,
      output: `${directory}/summary.json`,
      minResidents: 0,
      maxResidents: 10,
      minRecentRetention: 0.8,
      maxIdleEvictions: 0,
    });
    assert.equal(report.ok, true);
    assert.equal(report.pressure_evictions, 1);
    assert.deepEqual(report.phases, [{
      phase: "stable_hotset",
      ok: true,
      requests: 10,
      resident_cells: 10,
      minimum_residents: 0,
      maximum_residents: 10,
      recent_window_cells: 10,
      recent_window_residents: 10,
      recent_retention: 1,
      hot_residents: 4,
      hot_retention: 1,
      pressure_evictions: 1,
      idle_evictions: 0,
      resident_turnover: null,
      duplicate_resident_scopes: null,
      residency_snapshot_failures: null,
      unknown_resident_scopes: null,
    }]);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("release working-set live-state oracle proves 10k residents and has duplicate teeth", async () => {
  const directory = await Deno.makeTempDir();
  const journals = `${directory}/journals`;
  await Deno.mkdir(journals);
  try {
    const namespace = "ten-k-proof";
    const before = Array.from({ length: 10_000 }, (_, cell) => roomScope(namespace, cell));
    const after = Array.from({ length: 10_000 }, (_, cell) => roomScope(namespace, cell + 1));
    const driver: Record<string, unknown>[] = [
      {
        at: "2026-08-03T00:00:00.000Z",
        type: "run_start",
        namespace,
        cells: 10_001,
        resident_target: 10_000,
        hot_cells: 8_000,
      },
      {
        at: "2026-08-03T00:00:01.000Z",
        type: "residency_snapshot",
        phase: "seed_complete",
        total_residents: 10_000,
        unique_residents: 10_000,
        duplicate_scopes: [],
        resident_scopes: before,
        failures: [],
      },
      {
        at: "2026-08-03T00:00:02.000Z",
        type: "phase_start",
        phase: "stable_hotset",
        hotStart: 0,
      },
      ...Array.from({ length: 10_000 }, (_, request) => ({
        at: "2026-08-03T00:00:03.000Z",
        type: "request",
        phase: "stable_hotset",
        request,
        cell: request + 1,
        outcome: "success",
      })),
      {
        at: "2026-08-03T00:00:04.000Z",
        type: "residency_snapshot",
        phase: "stable_hotset",
        total_residents: 10_000,
        unique_residents: 10_000,
        duplicate_scopes: [],
        resident_scopes: after,
        failures: [],
      },
      {
        at: "2026-08-03T00:00:05.000Z",
        type: "phase_summary",
        phase: "stable_hotset",
        failures: 0,
      },
      {
        at: "2026-08-03T00:00:06.000Z",
        type: "working_set_summary",
        ok: true,
      },
    ];
    const results = `${directory}/working-set.jsonl`;
    const writeDriver = () =>
      Deno.writeTextFile(
        results,
        driver.map((event) => JSON.stringify(event)).join("\n") + "\n",
      );
    await writeDriver();
    const options = {
      results,
      journals,
      output: `${directory}/summary.json`,
      minResidents: 10_000,
      maxResidents: 10_000,
      minRecentRetention: 1,
      maxIdleEvictions: 0,
    };
    const green = await summarizeWorkingSet(options);
    assert.equal(green.ok, true);
    assert.equal(green.residency_source, "runtime_state");
    assert.equal(green.resident_turnover, 1);
    assert.equal(green.phases[0].resident_cells, 10_000);

    const phaseSnapshot = driver.find((event) =>
      event.type === "residency_snapshot" && event.phase === "stable_hotset"
    )!;
    phaseSnapshot.total_residents = 10_001;
    phaseSnapshot.duplicate_scopes = [after[0]];
    await writeDriver();
    const red = await summarizeWorkingSet(options);
    assert.equal(red.ok, false);
    assert.equal(red.duplicate_resident_scopes, 1);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("release working-set wrapper analyzes a red driver's ledger", async () => {
  const wrapper = await Deno.readTextFile(
    fileURLToPath(new URL("./run-working-set-remote.sh", import.meta.url)),
  );
  assert.match(
    wrapper,
    /if \[\[ -s "\$local_output\/working-set\.jsonl" \]\]; then\s+set \+e\s+deno run/,
  );
  assert.doesNotMatch(
    wrapper,
    /if \(\(run_status == 0\)\).*working-set\.jsonl/,
  );
});

Deno.test("release chatroom exposes its deployment marker without creating a cell", async () => {
  const response = await worker.fetch(
    new Request("http://release-lab.test/__version"),
    {},
  );
  assert.equal(response.status, 200);
  assert.deepEqual(await response.json(), {
    deployment: DEPLOYMENT_MARKER,
  });
});

Deno.test("release fault probe preserves exact ledgers and reports recovery tails", () => {
  const ledger = {
    count: 2,
    final_sequence: 2,
    rolling_checksum: "0123456789abcdef",
    retained_heap_bytes: 102_400,
  };
  assert.equal(sameLedger(ledger, { ...ledger }), true);
  assert.equal(sameLedger(ledger, { ...ledger, final_sequence: 3 }), false);
  assert.deepEqual(faultDistribution([100, 400, 200, 300]), {
    p50: 200,
    p95: 400,
    p99: 400,
    max: 400,
  });
  assert.deepEqual(
    parseFaultOptions([
      "--manifest",
      "manifest.json",
      "--duration-seconds",
      "60",
      "--request-rate",
      "25",
      "--concurrency",
      "8",
      "--request-timeout-ms",
      "2000",
      "--recovery-timeout-seconds",
      "30",
      "--max-recovery-p99-ms",
      "5000",
      "--exclude-ingress",
      "2",
    ]),
    {
      manifest: "manifest.json",
      results: ".state/fault-probe.jsonl",
      durationMs: 60_000,
      requestRate: 25,
      concurrency: 8,
      requestTimeoutMs: 2_000,
      recoveryTimeoutMs: 30_000,
      maxRecoveryP99Ms: 5_000,
      excludedIngresses: [2],
    },
  );
});

Deno.test("release alarm probe fixes a deterministic cadence and lateness budget", () => {
  assert.equal(alarmJitter("room-a", 60_000), alarmJitter("room-a", 60_000));
  assert.ok(alarmJitter("room-a", 60_000) < 60_000);
  assert.equal(alarmJitter("room-a", 0), 0);
  assert.deepEqual(alarmDistribution([10, 40, 20, 30]), {
    p50: 20,
    p95: 40,
    p99: 40,
    max: 40,
  });
  assert.deepEqual(
    parseAlarmOptions([
      "--manifest",
      "manifest.json",
      "--results",
      "alarm.jsonl",
      "--run-id",
      "alarm-run",
      "--rooms",
      "100",
      "--generations",
      "4",
      "--first-delay-seconds",
      "10",
      "--jitter-window-seconds",
      "20",
      "--interval-seconds",
      "30",
      "--completion-grace-seconds",
      "40",
      "--concurrency",
      "8",
      "--request-timeout-ms",
      "2000",
      "--max-lateness-p99-ms",
      "5000",
    ]),
    {
      manifest: "manifest.json",
      results: "alarm.jsonl",
      runId: "alarm-run",
      rooms: 100,
      generations: 4,
      firstDelayMs: 10_000,
      jitterWindowMs: 20_000,
      intervalMs: 30_000,
      completionGraceMs: 40_000,
      concurrency: 8,
      requestTimeoutMs: 2_000,
      maxLatenessP99Ms: 5_000,
    },
  );
});

Deno.test("release fault probe fails a slow recovery budget without losing its ledger", async () => {
  const requests = new Map<string, number>();
  const ledger = {
    count: 3,
    final_sequence: 3,
    rolling_checksum: "fedcba9876543210",
    retained_heap_bytes: 102_400,
  };
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    (request) => {
      const room = new URL(request.url).pathname.split("/")[2];
      const count = (requests.get(room) ?? 0) + 1;
      requests.set(room, count);
      return count === 1 || count === 3
        ? new Response("activating", { status: 503 })
        : Response.json(ledger);
    },
  );
  const directory = await Deno.makeTempDir({ prefix: "celld-fault-probe-" });
  const manifest = `${directory}/manifest.json`;
  const results = `${directory}/probe.jsonl`;
  const address = server.addr as Deno.NetAddr;
  try {
    await Deno.writeTextFile(
      manifest,
      JSON.stringify({
        clients: [{ room: "room-a" }, { room: "room-b" }],
        ingresses: [`http://127.0.0.1:${address.port}`],
      }),
    );
    const output = await new Deno.Command(Deno.execPath(), {
      args: [
        "run",
        "-A",
        fileURLToPath(new URL("./fault-probe.ts", import.meta.url)),
        "--manifest",
        manifest,
        "--results",
        results,
        "--duration-seconds",
        "0.1",
        "--request-rate",
        "10",
        "--concurrency",
        "2",
        "--request-timeout-ms",
        "1000",
        "--recovery-timeout-seconds",
        "2",
        "--max-recovery-p99-ms",
        "50",
      ],
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(output.code, 3, new TextDecoder().decode(output.stderr));
    const records = (await Deno.readTextFile(results)).trim().split("\n").map(
      (line) => JSON.parse(line),
    );
    const summary = records.at(-1);
    assert.ok(records.every((record) => typeof record.at === "string"));
    assert.ok(summary.recovery_ms.p50 >= 90);
    assert.ok(summary.recovery_ms.max < 1_000);
    delete summary.at;
    delete summary.recovery_ms;
    assert.deepEqual(summary, {
      type: "fault_probe_summary",
      ok: false,
      rooms: 2,
      requests: 2,
      successes: 0,
      target_request_rate: 10,
      achieved_request_rate: 20,
      recovery_requests: 2,
      recovery_failures: 0,
      transient_failures: { http_503: 2 },
      integrity_errors: 0,
      unrecovered_rooms: 0,
      request_latency_ms: null,
      max_recovery_p99_ms: 50,
      recovery_within_budget: false,
    });
    assert.ok([...requests.values()].every((count) => count >= 5));
  } finally {
    await server.shutdown();
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("release chatroom commits, replays, deduplicates, and verifies its ledger", async () => {
  const state = new FakeState();
  const room = new ChatRoom(state);
  const alice = new FakeSocket("alice");
  const bob = new FakeSocket("bob");
  state.sockets.push(alice, bob);

  room.webSocketMessage(
    alice,
    JSON.stringify({
      type: "message",
      message_id: "m-1",
      body: "hello",
    }),
  );
  assert.deepEqual(messages(alice), [{
    type: "message",
    sequence: 1,
    message_id: "m-1",
    client_id: "alice",
    body: "hello",
    checksum: "7f0d8564aa7b663b",
    replay: false,
  }]);
  assert.deepEqual(messages(bob), messages(alice));

  room.webSocketMessage(
    alice,
    JSON.stringify({
      type: "message",
      message_id: "m-1",
      body: "hello",
    }),
  );
  assert.equal(messages(alice).at(-1)?.type, "ack");
  assert.equal(messages(alice).at(-1)?.duplicate, true);
  assert.equal(messages(bob).length, 1, "an idempotent retry must not be broadcast again");

  room.webSocketMessage(
    alice,
    JSON.stringify({
      type: "message",
      message_id: "m-1",
      body: "different",
    }),
  );
  assert.deepEqual(messages(alice).at(-1), {
    type: "error",
    error: "message_id was already used with different content",
    status: 409,
  });

  room.webSocketMessage(
    bob,
    JSON.stringify({
      type: "message",
      message_id: "m-2",
      body: "world",
    }),
  );

  const history = await room.fetch(
    new Request("http://room/messages?after=0&limit=1"),
  );
  assert.equal(history.status, 200);
  assert.deepEqual(await history.json(), {
    messages: [{
      sequence: 1,
      message_id: "m-1",
      client_id: "alice",
      body: "hello",
      checksum: "7f0d8564aa7b663b",
    }],
    after: 0,
    next_after: 1,
    final_sequence: 2,
    has_more: true,
  });

  const verify = await room.fetch(new Request("http://room/verify"));
  assert.deepEqual(await verify.json(), {
    count: 2,
    final_sequence: 2,
    retained_heap_bytes: 102_400,
    rolling_checksum: rollingChecksum(
      "7f0d8564aa7b663b",
      2,
      "m-2",
      "bob",
      "world",
    ),
  });
});

Deno.test("release chatroom alarm appends one idempotent system message", async () => {
  const state = new FakeState();
  const room = new ChatRoom(state);
  const peer = new FakeSocket("observer");
  state.sockets.push(peer);
  const scheduledAt = Date.now() + 60_000;

  const response = await room.fetch(
    new Request("http://room/alarm", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        message_id: "alarm-1",
        body: "scheduled",
        scheduled_at_ms: scheduledAt,
      }),
    }),
  );
  assert.equal(response.status, 202);
  assert.equal(state.storage.alarm, scheduledAt);

  await room.alarm();
  await room.alarm();
  assert.equal(messages(peer).length, 1);
  assert.deepEqual(messages(peer)[0], {
    type: "message",
    sequence: 1,
    message_id: "alarm-1",
    client_id: "system",
    body: "scheduled",
    checksum: rollingChecksum(
      "cbf29ce484222325",
      1,
      "alarm-1",
      "system",
      "scheduled",
    ),
    replay: false,
    alarm: true,
  });
});

Deno.test("release chatroom recurring alarms persist exact generations and cadence", async () => {
  const state = new FakeState();
  const room = new ChatRoom(state);
  // Keep validation independent of how long the test runner spends between
  // constructing the request and parsing it inside the room.
  const scheduledAt = Date.now() + 1_000;

  const response = await room.fetch(
    new Request("http://room/alarm", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        run_id: "alarm-run-1",
        generations: 2,
        interval_ms: 1_000,
        scheduled_at_ms: scheduledAt,
      }),
    }),
  );
  assert.equal(response.status, 202);
  assert.equal(state.storage.alarm, scheduledAt);

  await room.alarm();
  assert.equal(state.storage.alarm, scheduledAt + 1_000);
  await room.alarm();
  await room.alarm();

  const status = await room.fetch(
    new Request("http://room/alarms?run_id=alarm-run-1"),
  );
  assert.equal(status.status, 200);
  const value = await status.json() as {
    pending: unknown;
    firings: Array<Record<string, unknown>>;
  };
  assert.equal(value.pending, null);
  assert.deepEqual(
    value.firings.map((firing: Record<string, unknown>) => ({
      generation: firing.generation,
      scheduled_at_ms: firing.scheduled_at_ms,
      message_id: firing.message_id,
    })),
    [
      {
        generation: 1,
        scheduled_at_ms: scheduledAt,
        message_id: "alarm-run-1:alarm:1",
      },
      {
        generation: 2,
        scheduled_at_ms: scheduledAt + 1_000,
        message_id: "alarm-run-1:alarm:2",
      },
    ],
  );
  assert.equal(state.storage.sql.rows.length, 2);
});

Deno.test("release swarm trace is seeded, open-loop, and records failure stimulus", () => {
  const options = parseOptions([
    "--ingress",
    "http://node-1.test:8080",
    "--ingress",
    "http://node-2.test:8080",
    "--rooms",
    "4",
    "--clients-per-room",
    "2",
    "--duration-seconds",
    "10",
    "--connect-ramp-seconds",
    "1",
    "--message-rate",
    "5",
    "--payload-bytes",
    "64",
    "--churn-fraction",
    "1",
    "--abrupt-fraction",
    "1",
    "--duplicate-fraction",
    "1",
    "--idle-room-fraction",
    "0.5",
    "--idle-seconds",
    "2",
    "--slow-client-fraction",
    "0.5",
    "--slow-pause-ms",
    "500",
    "--alarm-room-fraction",
    "0.25",
    "--seed",
    "42",
  ]);
  const generatedAt = "2026-07-29T00:00:00.000Z";
  const first = generateManifest(options, generatedAt);
  const second = generateManifest(options, generatedAt);
  assert.deepEqual(first, second);
  assert.equal(first.clients.length, 8);
  assert.equal(first.shape.run_prefix, "run-42");
  assert.equal(first.events.filter((event) => event.kind === "connect").length, 8);
  assert.ok(first.events.some((event) => event.kind === "close"));
  assert.ok(first.events.some((event) => event.kind === "drop"));
  assert.ok(first.events.some((event) => event.kind === "reconnect"));
  assert.equal(first.events.filter((event) => event.kind === "alarm").length, 1);
  assert.equal(first.clients.filter((client) => client.slow).length, 3);

  const sends = first.events.filter((event) => event.kind === "send");
  const duplicates = first.events.filter((event) => event.kind === "duplicate");
  assert.ok(sends.length > 0);
  assert.ok(duplicates.length >= sends.length * 0.9);
  const sendIds = new Set(sends.map((event) => event.message_id));
  assert.ok(
    duplicates.every((event) => sendIds.has(event.message_id)),
  );
  assert.ok(sends.every((event) => event.body.length === 64));
  assert.equal(
    durableMessageIds(first).size,
    new Set([
      ...sends.map((event) => event.message_id),
      ...first.events
        .filter((event) => event.kind === "alarm")
        .map((event) => event.message_id),
    ]).size,
  );
  assert.ok(
    first.events.every((event, index) =>
      event.index === index &&
      event.offset_ms >= 0 &&
      event.offset_ms < first.shape.duration_ms &&
      (index === 0 || first.events[index - 1].offset_ms <= event.offset_ms)
    ),
  );
  assert.equal(first.trace_checksum, "0fa925aff02cf31d");
});

Deno.test("release swarm executes only an intact, ingress-bound trace", async () => {
  const options = parseOptions([
    "--ingress",
    "http://node-1.test:8080",
    "--rooms",
    "2",
    "--clients-per-room",
    "1",
    "--duration-seconds",
    "2",
    "--connect-ramp-seconds",
    "0.5",
    "--message-rate",
    "0",
    "--idle-seconds",
    "0",
    "--slow-pause-ms",
    "100",
    "--run-prefix",
    "isolated-run",
  ]);
  const manifest = generateManifest(options, "2026-07-30T00:00:00.000Z");
  const path = await Deno.makeTempFile({ suffix: ".json" });
  try {
    await Deno.writeTextFile(path, JSON.stringify(manifest));
    assert.deepEqual(
      await readManifest(path, ["http://node-1.test:8080"]),
      manifest,
    );
    await assert.rejects(
      () => readManifest(path, ["http://different.test:8080"]),
      /ingress values do not match/,
    );
    manifest.clients[0].room = "tampered";
    await Deno.writeTextFile(path, JSON.stringify(manifest));
    await assert.rejects(
      () => readManifest(path, ["http://node-1.test:8080"]),
      /checksum mismatch/,
    );
  } finally {
    await Deno.remove(path);
  }
});

Deno.test("release lab derives a scoped expiring R2 session without storing the parent secret", async () => {
  const credentials = await createLocalCredentials({
    accountId: "a".repeat(32),
    bucket: "release-bucket",
    accessKeyId: "b".repeat(32),
    apiToken: "test-api-token",
    ttlSeconds: 900,
    nowSeconds: 1_800_000_000,
  });
  assert.equal(credentials.accessKeyId, "b".repeat(32));
  assert.equal(credentials.secretAccessKey.length, 64);
  const decoded = atob(credentials.sessionToken);
  assert.match(decoded, /^jwt\//);
  const jwt = decoded.slice(4);
  const [header, payload, signature] = jwt.split(".");
  assert.deepEqual(JSON.parse(decodeBase64Url(header)), {
    alg: "HS256",
    typ: "JWT",
  });
  assert.deepEqual(JSON.parse(decodeBase64Url(payload)), {
    bucket: "release-bucket",
    scope: "object-read-write",
    sub: "a".repeat(32),
    iss: "b".repeat(32),
    aud: `${"a".repeat(32)}.r2.cloudflarestorage.com`,
    iat: 1_800_000_000,
    exp: 1_800_000_900,
  });
  assert.ok(signature.length > 32);
  assert.equal(
    credentials.secretAccessKey,
    "875c6c99dad521e35b1d9dca8c6ad5126570922cc60369c513e4bfccc676bbcb",
  );

  assert.deepEqual(
    await createLocalCredentials({
      accountId: "a".repeat(32),
      bucket: "release-bucket",
      accessKeyId: "b".repeat(32),
      parentSecretAccessKey: "3f98e3ad578064e710ba3876cb369f9c9c29331875673bebb80efe369c17adbd",
      ttlSeconds: 900,
      nowSeconds: 1_800_000_000,
    }),
    credentials,
  );

  await assert.rejects(
    () =>
      createLocalCredentials({
        accountId: "a".repeat(32),
        bucket: "release-bucket",
        accessKeyId: "b".repeat(32),
        ttlSeconds: 900,
      }),
    /R2_PARENT_SECRET_ACCESS_KEY or R2_PARENT_API_TOKEN is required/,
  );
});

function decodeBase64Url(value: string) {
  const padded = value.replaceAll("-", "+").replaceAll("_", "/").padEnd(
    Math.ceil(value.length / 4) * 4,
    "=",
  );
  return atob(padded);
}

function messages(socket: FakeSocket): Record<string, unknown>[] {
  return socket.sent.map((value) => JSON.parse(value));
}

class FakeSocket {
  sent: string[] = [];
  #attachment: { clientId: string };

  constructor(clientId: string) {
    this.#attachment = { clientId };
  }

  deserializeAttachment() {
    return this.#attachment;
  }

  send(value: string) {
    this.sent.push(value);
  }
}

class FakeState {
  storage = new FakeStorage();
  sockets: FakeSocket[] = [];

  getWebSockets() {
    return this.sockets;
  }
}

class FakeStorage {
  sql = new FakeSql();
  alarm: number | null = null;
  values = new Map<string, unknown>();

  get(key: string) {
    return Promise.resolve(this.values.get(key));
  }

  put(key: string, value: unknown) {
    this.values.set(key, value);
    return Promise.resolve();
  }

  delete(key: string) {
    this.values.delete(key);
    return Promise.resolve();
  }

  setAlarm(value: number) {
    this.alarm = value;
    return Promise.resolve();
  }
}

interface Row extends Record<string, unknown> {
  sequence: number;
  message_id: string;
  client_id: string;
  body: string;
  checksum: string;
}

interface AlarmFiringRow extends Record<string, unknown> {
  run_id: string;
  generation: number;
  scheduled_at_ms: number;
  fired_at_ms: number;
  message_id: string;
}

class FakeSql {
  rows: Row[] = [];
  alarmFirings: AlarmFiringRow[] = [];

  exec(statement: string, ...bindings: unknown[]) {
    const sql = statement.replaceAll(/\s+/g, " ").trim();
    if (sql.startsWith("CREATE TABLE")) return new FakeCursor([]);
    if (sql.startsWith("INSERT INTO messages")) {
      const [sequence, message_id, client_id, body, checksum] = bindings;
      this.rows.push({
        sequence: Number(sequence),
        message_id: String(message_id),
        client_id: String(client_id),
        body: String(body),
        checksum: String(checksum),
      });
      return new FakeCursor([]);
    }
    if (sql.startsWith("INSERT OR IGNORE INTO alarm_firings")) {
      const [run_id, generation, scheduled_at_ms, fired_at_ms, message_id] = bindings;
      if (
        !this.alarmFirings.some((row) =>
          row.run_id === run_id && row.generation === Number(generation)
        )
      ) {
        this.alarmFirings.push({
          run_id: String(run_id),
          generation: Number(generation),
          scheduled_at_ms: Number(scheduled_at_ms),
          fired_at_ms: Number(fired_at_ms),
          message_id: String(message_id),
        });
      }
      return new FakeCursor([]);
    }
    if (sql.includes("FROM alarm_firings")) {
      return new FakeCursor(
        this.alarmFirings.filter((row) => row.run_id === bindings[0]),
      );
    }
    if (sql.includes("WHERE message_id = ?")) {
      return new FakeCursor(this.rows.filter((row) => row.message_id === bindings[0]));
    }
    if (sql.includes("WHERE sequence > ?")) {
      const after = Number(bindings[0]);
      const limit = Number(bindings[1]);
      return new FakeCursor(this.rows.filter((row) => row.sequence > after).slice(0, limit));
    }
    if (sql.includes("COUNT(*) AS count")) {
      return new FakeCursor([{
        count: this.rows.length,
        final_sequence: this.rows.at(-1)?.sequence ?? 0,
      }]);
    }
    if (sql === "SELECT COALESCE(MAX(sequence), 0) AS value FROM messages") {
      return new FakeCursor([{ value: this.rows.at(-1)?.sequence ?? 0 }]);
    }
    if (sql.startsWith("SELECT checksum")) {
      const row = this.rows.at(-1);
      return new FakeCursor(row === undefined ? [] : [{ checksum: row.checksum }]);
    }
    if (sql.startsWith("SELECT sequence, checksum")) {
      const row = this.rows.at(-1);
      return new FakeCursor(row === undefined ? [] : [row]);
    }
    throw new Error(`unexpected SQL: ${sql}`);
  }
}

class FakeCursor {
  #rows: Record<string, unknown>[];

  constructor(rows: Record<string, unknown>[]) {
    this.#rows = rows.map((row) => ({ ...row }));
  }

  one() {
    if (this.#rows.length !== 1) throw new Error(`expected one row, got ${this.#rows.length}`);
    return this.#rows[0];
  }

  toArray() {
    return this.#rows.map((row) => ({ ...row }));
  }
}
