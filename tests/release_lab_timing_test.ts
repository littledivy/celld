import assert from "node:assert/strict";
import {
  parseTimingLine,
  summarizeTimingFiles,
  summarizeTimingLines,
} from "./release-lab/summarize-timings.ts";

const cell = (total: number, outcome = "activated") =>
  `Jul 30 12:00:00 n1 celld[10]: INFO celld: cell route resolved ` +
  `event="cell_route_timing" outcome="${outcome}" failure_phase="" ` +
  `scope="room-${total}" node=n1 region=ewr runtime_version="0.0.1" ` +
  `owner_node=n1 epoch=1 fresh=true owner_cache_hit=false ` +
  `node_cache_hit=false node_lease_consulted=false total_us=${total} ` +
  `latch_wait_us=2 ownership_read_us=100 node_lease_lookup_us=0 ` +
  `capacity_lookup_us=0 capacity_wait_us=7 activation_slot_wait_us=10 ` +
  `lease_permit_us=20 ` +
  `ownership_acquire_us=200 ` +
  `replica_discovery_us=1 restore_us=30 registry_insert_us=4`;

const isolate = (total: number, outcome = "ready") =>
  `Jul 30 12:00:00 n1 celld[10]: INFO celld: cell isolate startup completed ` +
  `event="cell_isolate_startup_timing" outcome="${outcome}" failure_phase="" ` +
  `scope="room-${total}" node=n1 region=ewr runtime_version="0.0.1" ` +
  `epoch=1 fresh=true total_us=${total}`;

const workerFetch = (queue: number, execution: number) =>
  `Jul 30 12:00:00 n1 celld[10]: INFO celld: stateless Worker fetch completed ` +
  `event="worker_fetch_timing" outcome="completed" request_id=0001 ` +
  `node=n1 region=ewr runtime_version="0.0.1" total_us=${queue + execution} ` +
  `queue_wait_us=${queue} execution_us=${execution}`;

const websocket = (total: number, route: string) =>
  `Jul 30 12:00:01 n1 celld[10]: INFO celld: WebSocket connection resolved ` +
  `event="websocket_connection_timing" outcome="accepted" route="${route}" ` +
  `scope="room-${total}" request_id=0001 node=n1 region=ewr ` +
  `runtime_version="0.0.1" status=101 total_us=${total} body_read_us=3 ` +
  `worker_dispatch_us=${total - 3}`;

const websocketRoute = (total: number, route: string) =>
  `Jul 30 12:00:01 n1 celld[10]: INFO celld: WebSocket cell request resolved ` +
  `event="websocket_route_timing" outcome="ok" route="${route}" ` +
  `peer_node=n2 scope="room-${total}" request_id=0001 node=n1 region=ewr ` +
  `runtime_version="0.0.1" attempts=1 total_us=${total} ` +
  `route_resolution_us=100 dispatch_us=${total - 100}`;

Deno.test("phase timing parser ignores unrelated logs and preserves stable fields", () => {
  assert.equal(parseTimingLine("INFO celld: activated"), undefined);
  assert.deepEqual(parseTimingLine(cell(600)), {
    event: "cell_route_timing",
    outcome: "activated",
    failure_phase: "",
    scope: "room-600",
    node: "n1",
    region: "ewr",
    runtime_version: "0.0.1",
    owner_node: "n1",
    epoch: "1",
    fresh: "true",
    owner_cache_hit: "false",
    node_cache_hit: "false",
    node_lease_consulted: "false",
    total_us: "600",
    latch_wait_us: "2",
    ownership_read_us: "100",
    node_lease_lookup_us: "0",
    capacity_lookup_us: "0",
    capacity_wait_us: "7",
    activation_slot_wait_us: "10",
    lease_permit_us: "20",
    ownership_acquire_us: "200",
    replica_discovery_us: "1",
    restore_us: "30",
    registry_insert_us: "4",
  });
  assert.equal(parseTimingLine(isolate(300))?.event, "cell_isolate_startup_timing");
  assert.equal(parseTimingLine(workerFetch(100, 200))?.event, "worker_fetch_timing");
  assert.equal(
    parseTimingLine(`${cell(600)} isolate_startup_us=300`)?.isolate_startup_us,
    "300",
  );
});

Deno.test("phase timing summary reports distributions and route outcomes", () => {
  const summary = summarizeTimingLines([
    cell(100),
    cell(200),
    cell(300, "activation_error").replace(
      'failure_phase=""',
      'failure_phase="replication"',
    ),
    isolate(300),
    isolate(500),
    workerFetch(100, 200),
    workerFetch(300, 400),
    websocket(400, "local"),
    websocket(800, "remote"),
    websocketRoute(250, "remote"),
  ]);

  assert.equal(summary.cell_route.count, 3);
  assert.deepEqual(summary.cell_route.groups.outcome, {
    activated: 2,
    activation_error: 1,
  });
  assert.deepEqual(summary.cell_route.groups.failure_phase, {
    "": 2,
    replication: 1,
  });
  assert.deepEqual(summary.cell_route.phases.total_us, {
    count: 3,
    p50_us: 200,
    p95_us: 300,
    p99_us: 300,
    max_us: 300,
    mean_us: 200,
    zero_count: 0,
    nonzero: {
      count: 3,
      p50_us: 200,
      p95_us: 300,
      p99_us: 300,
      max_us: 300,
      mean_us: 200,
    },
  });
  assert.equal(summary.cell_route.phases.activation_slot_wait_us.p50_us, 10);
  assert.equal(summary.cell_route.phases.capacity_wait_us.p50_us, 7);
  assert.equal(summary.cell_isolate_startup.count, 2);
  assert.deepEqual(summary.cell_isolate_startup.groups.outcome, { ready: 2 });
  assert.equal(summary.cell_isolate_startup.phases.total_us.p50_us, 300);
  assert.equal(summary.cell_isolate_startup.phases.total_us.p99_us, 500);
  assert.equal(summary.cell_isolate_startup.nodes.n1.count, 2);
  assert.equal(
    summary.cell_isolate_startup.nodes.n1.phases.total_us.p99_us,
    500,
  );
  assert.equal(summary.worker_fetch.count, 2);
  assert.equal(summary.worker_fetch.phases.queue_wait_us.p50_us, 100);
  assert.equal(summary.worker_fetch.phases.queue_wait_us.p99_us, 300);
  assert.equal(summary.worker_fetch.phases.execution_us.p50_us, 200);
  assert.equal(summary.worker_fetch.phases.execution_us.p99_us, 400);
  assert.deepEqual(summary.websocket_connection.groups.route, {
    local: 1,
    remote: 1,
  });
  assert.equal(summary.websocket_connection.phases.worker_dispatch_us.p50_us, 397);
  assert.equal(summary.websocket_connection.phases.worker_dispatch_us.p99_us, 797);
  assert.equal(summary.websocket_route.count, 1);
  assert.deepEqual(summary.websocket_route.groups.route, { remote: 1 });
  assert.equal(summary.websocket_route.phases.route_resolution_us.p50_us, 100);
  assert.equal(summary.websocket_route.phases.dispatch_us.p50_us, 150);
});

Deno.test("phase timing summary preserves per-node latency skew", () => {
  const summary = summarizeTimingLines([
    isolate(20),
    isolate(40),
    isolate(2_000).replace("node=n1", "node=n2"),
    isolate(4_000).replace("node=n1", "node=n2"),
  ]);

  assert.deepEqual(Object.keys(summary.cell_isolate_startup.nodes), ["n1", "n2"]);
  assert.deepEqual(summary.cell_isolate_startup.nodes.n1.phases.total_us, {
    count: 2,
    p50_us: 20,
    p95_us: 40,
    p99_us: 40,
    max_us: 40,
    mean_us: 30,
    zero_count: 0,
    nonzero: {
      count: 2,
      p50_us: 20,
      p95_us: 40,
      p99_us: 40,
      max_us: 40,
      mean_us: 30,
    },
  });
  assert.deepEqual(summary.cell_isolate_startup.nodes.n2.phases.total_us, {
    count: 2,
    p50_us: 2_000,
    p95_us: 4_000,
    p99_us: 4_000,
    max_us: 4_000,
    mean_us: 3_000,
    zero_count: 0,
    nonzero: {
      count: 2,
      p50_us: 2_000,
      p95_us: 4_000,
      p99_us: 4_000,
      max_us: 4_000,
      mean_us: 3_000,
    },
  });
});

Deno.test("phase timing summary exposes sparse nonzero latency", () => {
  const lines = Array.from(
    { length: 20 },
    (_, index) =>
      cell(index + 1).replace(
        "restore_us=30",
        `restore_us=${index === 19 ? 9_000_000 : 0}`,
      ),
  );
  const restore = summarizeTimingLines(lines).cell_route.phases.restore_us;

  assert.equal(restore.count, 20);
  assert.equal(restore.p95_us, 0);
  assert.equal(restore.zero_count, 19);
  assert.deepEqual(restore.nonzero, {
    count: 1,
    p50_us: 9_000_000,
    p95_us: 9_000_000,
    p99_us: 9_000_000,
    max_us: 9_000_000,
    mean_us: 9_000_000,
  });
});

Deno.test("phase timing file summary streams journals beyond the spread argument limit", async () => {
  const directory = await Deno.makeTempDir({ prefix: "celld-phase-journal-" });
  const path = `${directory}/journal.log`;
  try {
    const unrelated = "INFO unrelated\n".repeat(150_000);
    await Deno.writeTextFile(
      path,
      `${unrelated}${cell(123)}\r\n${isolate(234)}\n${workerFetch(345, 456)}\n${
        websocket(456, "remote")
      }\n`,
    );
    const summary = await summarizeTimingFiles([path]);
    assert.equal(summary.cell_route.count, 1);
    assert.equal(summary.cell_route.phases.total_us.p50_us, 123);
    assert.equal(summary.cell_isolate_startup.phases.total_us.p50_us, 234);
    assert.equal(summary.worker_fetch.phases.queue_wait_us.p50_us, 345);
    assert.equal(summary.websocket_connection.count, 1);
    assert.equal(summary.websocket_connection.phases.total_us.p50_us, 456);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});
