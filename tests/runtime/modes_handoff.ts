import assert from "node:assert/strict";
import {
  availableLoopbackPort,
  binary,
  managedBucket,
  origin,
  stop,
  waitForExit,
  waitForJson,
} from "./modes_shared.ts";

/// A terminating owner releases a bounded batch and asks the surviving peer
/// to acquire each cell. The peer acknowledges ownership without restoring a
/// runtime, so a fleet restart does not materialize the complete resident set.
/// Real traffic restores only the cells it needs. Traffic enters through a
/// third, pressure-excluded router throughout the handoff and after the donor
/// exits, so stale routes must still converge to the successor.
export async function demandDrivenShutdownDefersSuccessorRestore(): Promise<void> {
  const source = `
    export class Counter {
      constructor(state) { this.state = state; }
      async fetch(request) {
        const prior = await this.state.storage.get("value") ?? 0;
        const url = new URL(request.url);
        if (url.pathname === "/counter-state") {
          return new Response(String(prior));
        }
        if (url.pathname === "/stream") {
          const encoder = new TextEncoder();
          return new Response(new ReadableStream({
            start(controller) {
              controller.enqueue(encoder.encode("open"));
            },
          }));
        }
        const value = prior + 1;
        await this.state.storage.put("value", value);
        return new Response(String(value));
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const name = url.searchParams.get("cell") ?? "cell-0";
        const id = env.COUNTERS.idFromName(name);
        if (url.pathname === "/scope") {
          return new Response("Counter:" + id.toString());
        }
        if (url.pathname === "/stream") {
          return env.COUNTERS.get(id).fetch("http://counter/stream");
        }
        const response = await env.COUNTERS.get(id).fetch("http://counter/");
        return new Response(JSON.stringify({ value: Number(await response.text()) }), {
          headers: { "content-type": "application/json" },
        });
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Counter"],
    sqliteClasses: ["Counter"],
    // Make materialization observably slower than ownership acquisition. The
    // donor must exit without waiting for these reads, and cold cells must not
    // start them until a request arrives.
    replicaGetDelayMs: 1_000,
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "COUNTERS",
        class_name: "Counter",
      }],
    },
  });
  const ownerDir = await Deno.makeTempDir({ prefix: "cells-paced-owner-" });
  const peerDir = await Deno.makeTempDir({ prefix: "cells-paced-peer-" });
  const routerDir = await Deno.makeTempDir({ prefix: "cells-paced-router-" });
  const ports: number[] = [];
  while (ports.length < 6) {
    const port = availableLoopbackPort();
    if (!ports.includes(port)) ports.push(port);
  }
  const [ownerPort, ownerInternalPort, peerPort, peerInternalPort, routerPort, routerInternalPort] =
    ports;
  const children: Deno.ChildProcess[] = [];
  const ownerLogs: Promise<string>[] = [];

  const startNode = (
    node: string,
    port: number,
    internalPort: number,
    directory: string,
    paced: boolean,
    forcePressure = false,
  ) => {
    const child = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${port}`,
        "--internal-listen",
        `127.0.0.1:${internalPort}`,
        "--advertise",
        `127.0.0.1:${internalPort}`,
      ],
      env: {
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        CELLD_NODE: node,
        CELLD_WORKERS: "2",
        CELLD_MAX_RESIDENT_CELLS: "100",
        ...(forcePressure ? { CELLD_MAX_RSS_MB: "1" } : {}),
        CELLD_RELEASES: "8",
        // Long enough to observe and abandon all eight body pins, but still a
        // bounded no-progress interval if one cancellation never arrives.
        CELLD_SHUTDOWN_DRAIN_MS: "5000",
        CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
        CELLD_PACED_HANDOFF: paced ? "on" : "off",
        CELLD_OUTPUT_GATE: "0",
        TMPDIR: directory,
        RUST_LOG: "celld=info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    children.push(child);
    const logs = [
      new Response(child.stdout).text(),
      new Response(child.stderr).text(),
    ];
    if (node === "paced-owner") ownerLogs.push(...logs);
    return child;
  };

  let loading = true;
  const failures: string[] = [];
  let attemptFailures = 0;
  const successful = new Map<string, number>();
  let requestsDuringHandoff = 0;
  try {
    const owner = startNode("paced-owner", ownerPort, ownerInternalPort, ownerDir, true);
    const cells = Array.from({ length: 12 }, (_, index) => `cell-${index}`);
    const scopes = new Map<string, string>();
    const initialValues = new Map<string, number>();
    for (const cell of cells) {
      try {
        assert.deepEqual(await waitForJson(ownerPort, `/?cell=${cell}`), { value: 1 });
      } catch (error) {
        try {
          owner.kill("SIGKILL");
        } catch {
          // The process already reported the startup failure.
        }
        const status = await owner.status;
        const logs = (await Promise.all(ownerLogs)).join("\n");
        throw new Error(
          `${error instanceof Error ? error.message : String(error)}; ` +
            `owner exited with ${status.code}\n${logs}`,
        );
      }
      scopes.set(
        cell,
        await (await fetch(`http://127.0.0.1:${ownerPort}/scope?cell=${cell}`)).text(),
      );
      const state = await waitForJson(ownerPort, `/counter-state?cell=${cell}`) as {
        value: number;
      };
      initialValues.set(cell, state.value);
    }

    const peer = startNode("paced-peer", peerPort, peerInternalPort, peerDir, false);
    await waitForJson(peerPort, "/?cell=peer-startup");
    const lease = JSON.parse(
      bucket.readText("nodes/paced-peer.json") ?? "null",
    ) as { paced_handoff?: boolean } | null;
    assert.equal(
      lease?.paced_handoff,
      true,
      "a new peer must advertise paced ownership handoff support",
    );

    // Keep one saturated node in the ingress path. It can route requests, but
    // the donor must not select it as an adoption target. This is the route
    // cache that a two-node handoff test cannot exercise.
    const router = startNode(
      "paced-router",
      routerPort,
      routerInternalPort,
      routerDir,
      false,
      true,
    );
    await waitForJson(routerPort, "/__celld/health");
    const pressureDeadline = Date.now() + 10_000;
    while (Date.now() < pressureDeadline) {
      const record = JSON.parse(
        bucket.readText("nodes/paced-router.json") ?? "null",
      ) as { load?: { pressured?: boolean } } | null;
      if (record?.load?.pressured) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const routerLease = JSON.parse(
      bucket.readText("nodes/paced-router.json") ?? "null",
    ) as { load?: { pressured?: boolean } } | null;
    assert.equal(
      routerLease?.load?.pressured,
      true,
      "the ingress-only router must be excluded from successor selection",
    );

    // Fill the complete eight-cell handoff batch with forwarded response
    // streams. Each response has sent its head and first body chunk, but its
    // producer is still active on the owner. Abandoning the caller after
    // shutdown starts must cross the pooled peer connection explicitly and
    // release every owner-side activity pin.
    const pinnedCells = [...scopes.entries()]
      .sort((left, right) => left[1].localeCompare(right[1]))
      .slice(0, 8)
      .map(([cell]) => cell);
    const streaming = await Promise.all(pinnedCells.map(async (cell) => {
      const response = await fetch(`http://127.0.0.1:${routerPort}/stream?cell=${cell}`);
      assert.equal(response.status, 200);
      const reader = response.body?.getReader();
      assert(reader, "the streamed response must have a body");
      const first = await reader.read();
      assert.equal(first.done, false);
      assert.equal(new TextDecoder().decode(first.value), "open");
      return reader;
    }));

    // Keep one cell continuously active with several queued calls. A drain
    // which only retries idle eviction never finds a gap under this load and
    // reaches its no-progress deadline. Quiescing must stop fresh local routes,
    // let the admitted calls finish, and route the waiting calls to the peer.
    const hotCell = cells.find((cell) => !pinnedCells.includes(cell));
    assert(hotCell, "the test needs a non-streaming cell for concurrent traffic");
    const load = Promise.all(Array.from({ length: 8 }, async () => {
      while (loading) {
        let terminal: string | null = null;
        for (let attempt = 0; attempt < 3; attempt++) {
          try {
            const response = await fetch(`http://127.0.0.1:${routerPort}/?cell=${hotCell}`, {
              signal: AbortSignal.timeout(5_000),
            });
            const body = await response.text();
            if (response.status === 200) {
              successful.set(hotCell, (successful.get(hotCell) ?? 0) + 1);
              terminal = null;
              break;
            }
            attemptFailures++;
            terminal = `HTTP ${response.status}: ${body}`;
          } catch (error) {
            attemptFailures++;
            terminal = error instanceof Error ? error.message : String(error);
          }
        }
        if (terminal !== null) failures.push(terminal);
        requestsDuringHandoff++;
      }
    }));

    await new Promise((resolve) => setTimeout(resolve, 100));
    owner.kill("SIGTERM");
    // The donor, not the caller, interrupts response bodies at the quiesce
    // boundary. A client cannot retain an ownership epoch by keeping a stream
    // open after the pod starts terminating.
    await Promise.all(streaming.map(async (reader) => {
      const next = await reader.read();
      assert.equal(next.done, true, "shutdown must terminate the pinned response body");
    }));
    let status: Deno.CommandStatus;
    try {
      status = await waitForExit(owner, 15_000);
    } catch (error) {
      loading = false;
      owner.kill("SIGKILL");
      await owner.status;
      const logs = (await Promise.all(ownerLogs)).join("\n");
      const coordination = Object.fromEntries(
        bucket.keys()
          .filter((key) => key.startsWith("nodes/") || key.endsWith("/own.json"))
          .map((key) => [key, bucket.readText(key)]),
      );
      throw new Error(
        `${error instanceof Error ? error.message : String(error)}; ` +
          `coordination=${JSON.stringify(coordination)}\n${logs}`,
      );
    }
    const accepted = await waitForJson(peerInternalPort, "/state") as {
      restoring?: number;
      published?: string[];
    };
    assert.ok(
      (accepted.restoring ?? 0) <= 1,
      `only the continuously requested cell can be restoring: ${JSON.stringify(accepted)}`,
    );
    assert.ok(
      (accepted.published?.length ?? 0) < cells.length + 1,
      `cold handed-off cells must stay dormant after donor exit: ${JSON.stringify(accepted)}`,
    );
    // Continue through the third router after the donor has gone. Its cached
    // routes still name the donor, and each must converge to the authoritative
    // successor without waiting for the donor's node lease to expire.
    await new Promise((resolve) => setTimeout(resolve, 10_500));
    loading = false;
    await load;
    assert.equal(status.success, true, `owner exited with ${status.code}`);
    const logs = (await Promise.all(ownerLogs)).join("\n");
    assert.equal(
      failures.length,
      0,
      `traffic failed during handoff (${failures.length}): ${
        failures.slice(0, 5).join("; ")
      }\n${logs}`,
    );
    assert.ok(requestsDuringHandoff > 0, "the test must overlap traffic and shutdown");
    assert.ok(
      attemptFailures <= 24,
      `quiesce cancellation must stay bounded; saw ${attemptFailures} failed attempts`,
    );

    for (const [cell, scope] of scopes) {
      const ownership = JSON.parse(
        bucket.readText(`cells/${scope}/own.json`) ?? "null",
      ) as { node?: string; epoch?: number } | null;
      assert.equal(ownership?.node, "paced-peer", `${cell} must finish on the successor`);
      assert.ok((ownership?.epoch ?? 0) >= 2, `${cell} must advance beyond the released epoch`);
      const response = await waitForJson(peerPort, `/counter-state?cell=${cell}`) as {
        value: number;
      };
      const acknowledged = (initialValues.get(cell) ?? 0) + (successful.get(cell) ?? 0);
      assert.ok(
        response.value >= acknowledged,
        `${cell} must retain all ${acknowledged} acknowledged increments across the handoff; ` +
          `restored ${response.value}`,
      );
    }

    const materialized = await waitForJson(peerInternalPort, "/state") as {
      restoring?: number;
      published?: string[];
    };
    assert.equal(materialized.restoring ?? 0, 0);
    assert.equal(
      materialized.published?.length,
      cells.length + 1,
      `direct demand must materialize every handed-off cell: ${JSON.stringify(materialized)}`,
    );

    assert.equal(
      logs.split("\n").filter((line) => line.includes('event="cell_handoff_accepted"')).length,
      cells.length,
      `every cell needs an ownership acknowledgement:\n${logs}`,
    );
    assert.ok(
      logs.includes('event="cell_handoff_timing"'),
      `the donor must emit per-phase handoff timings:\n${logs}`,
    );
    peer.kill("SIGTERM");
    await peer.status;
    router.kill("SIGTERM");
    await router.status;
  } finally {
    loading = false;
    await stop(children, [bucket.server], [ownerDir, peerDir, routerDir]);
  }
}

/// A fresh process withholds its first health 200 while another donor's
/// drain token is live, opens it when the token expires, and never demotes
/// it afterward. A second node proves the bounded fall-open: with the token
/// still live, a short CELLD_READY_FLEET_GATE_MS reports healthy anyway and
/// records a ready_gate_expired event. Requests are never gated — only the
/// readiness answer an orchestrator uses to advance a rollout.
export async function firstReadinessWaitsForASettledFleet(): Promise<void> {
  const source = `
    export class Counter {
      constructor(state) { this.state = state; }
      async fetch() {
        const value = (await this.state.storage.get("value") ?? 0) + 1;
        await this.state.storage.put("value", value);
        return new Response(String(value));
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const name = url.searchParams.get("cell") ?? "cell-0";
        const response = await env.COUNTERS.get(env.COUNTERS.idFromName(name)).fetch("http://counter/");
        return new Response(JSON.stringify({ value: Number(await response.text()) }), {
          headers: { "content-type": "application/json" },
        });
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Counter"],
    sqliteClasses: ["Counter"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "COUNTERS",
        class_name: "Counter",
      }],
    },
  });
  // A live foreign claim: the fleet is mid-handoff before either node starts.
  bucket.writeText(
    "drain/token.json",
    JSON.stringify({ node: "departing-donor", expires_ms: Date.now() + 300_000 }),
  );
  const gatedDir = await Deno.makeTempDir({ prefix: "cells-ready-gate-" });
  const expiryDir = await Deno.makeTempDir({ prefix: "cells-ready-gate-expiry-" });
  const ports: number[] = [];
  while (ports.length < 4) {
    const port = availableLoopbackPort();
    if (!ports.includes(port)) ports.push(port);
  }
  const [gatedPort, gatedInternalPort, expiryPort, expiryInternalPort] = ports;
  const children: Deno.ChildProcess[] = [];
  const logs: Promise<string>[] = [];
  const startNode = (
    node: string,
    port: number,
    internalPort: number,
    directory: string,
    gateMs?: string,
  ) => {
    const child = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${port}`,
        "--internal-listen",
        `127.0.0.1:${internalPort}`,
        "--advertise",
        `127.0.0.1:${internalPort}`,
      ],
      env: {
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        CELLD_NODE: node,
        CELLD_WORKERS: "2",
        CELLD_SHUTDOWN_DRAIN_MS: "2000",
        // Teardown must not wait on the planted token.
        CELLD_DRAIN_TOKEN_WAIT_MS: "0",
        CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
        CELLD_OUTPUT_GATE: "0",
        ...(gateMs === undefined ? {} : { CELLD_READY_FLEET_GATE_MS: gateMs }),
        TMPDIR: directory,
        RUST_LOG: "celld=info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    children.push(child);
    logs.push(
      new Response(child.stdout).text(),
      new Response(child.stderr).text(),
    );
    return child;
  };
  const health = async (port: number): Promise<number> => {
    const response = await fetch(`http://127.0.0.1:${port}/__celld/health`, {
      signal: AbortSignal.timeout(1_000),
    });
    await response.text();
    return response.status;
  };
  try {
    const gated = startNode("ready-gated", gatedPort, gatedInternalPort, gatedDir);
    // Requests are served while the gate holds; only readiness waits.
    assert.deepEqual(await waitForJson(gatedPort, "/?cell=gate-probe"), { value: 1 });
    for (let check = 0; check < 3; check++) {
      assert.equal(
        await health(gatedPort),
        503,
        "the first readiness must wait while another donor's token is live",
      );
      await new Promise((resolve) => setTimeout(resolve, 700));
    }
    // The donor's release writes an expired record; the gate must open.
    bucket.writeText(
      "drain/token.json",
      JSON.stringify({ node: "departing-donor", expires_ms: 0 }),
    );
    const openDeadline = Date.now() + 10_000;
    let opened = 0;
    while (Date.now() < openDeadline) {
      opened = await health(gatedPort);
      if (opened === 200) break;
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    assert.equal(opened, 200, "readiness must open once the fleet settles");
    // One-shot: a later donor's live token must not demote readiness.
    bucket.writeText(
      "drain/token.json",
      JSON.stringify({ node: "later-donor", expires_ms: Date.now() + 300_000 }),
    );
    await new Promise((resolve) => setTimeout(resolve, 2_500));
    assert.equal(
      await health(gatedPort),
      200,
      "fleet state must never demote readiness after the gate opens",
    );
    // Bounded fall-open: the token is live, so a short gate expires instead.
    const expiry = startNode(
      "ready-expiry",
      expiryPort,
      expiryInternalPort,
      expiryDir,
      "2000",
    );
    assert.deepEqual(await waitForJson(expiryPort, "/?cell=expiry-probe"), { value: 1 });
    const expiryDeadline = Date.now() + 10_000;
    let expired = 0;
    while (Date.now() < expiryDeadline) {
      expired = await health(expiryPort);
      if (expired === 200) break;
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    assert.equal(expired, 200, "the gate must fall open at its deadline");
    gated.kill("SIGKILL");
    expiry.kill("SIGKILL");
    await Promise.all([gated.status, expiry.status]);
    const output = (await Promise.all(logs)).join("\n");
    assert.ok(
      output.includes('event="ready_gate_open"'),
      `the settled gate must record ready_gate_open:\n${output}`,
    );
    assert.ok(
      output.includes('event="ready_gate_expired"'),
      `the expired gate must record ready_gate_expired:\n${output}`,
    );
  } finally {
    await stop(children, [bucket.server], [gatedDir, expiryDir]);
  }
}

/// Two donors stopped in the same instant serialize their drains through
/// the fleet drain token: one claims it, the other waits, and both hand
/// every cell to the surviving successor with no bypass, no failed traffic,
/// and no lost increment. The final release leaves an expired token behind.
export async function simultaneousDonorsSerializeTheirDrains(): Promise<void> {
  const source = `
    export class Counter {
      constructor(state) { this.state = state; }
      async fetch(request) {
        const prior = await this.state.storage.get("value") ?? 0;
        const url = new URL(request.url);
        if (url.pathname === "/counter-state") {
          return new Response(String(prior));
        }
        const value = prior + 1;
        await this.state.storage.put("value", value);
        return new Response(String(value));
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const name = url.searchParams.get("cell") ?? "cell-0";
        const id = env.COUNTERS.idFromName(name);
        if (url.pathname === "/scope") {
          return new Response("Counter:" + id.toString());
        }
        if (url.pathname === "/counter-state") {
          const response = await env.COUNTERS.get(id).fetch("http://counter/counter-state");
          return new Response(JSON.stringify({ value: Number(await response.text()) }), {
            headers: { "content-type": "application/json" },
          });
        }
        const response = await env.COUNTERS.get(id).fetch("http://counter/");
        return new Response(JSON.stringify({ value: Number(await response.text()) }), {
          headers: { "content-type": "application/json" },
        });
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Counter"],
    sqliteClasses: ["Counter"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "COUNTERS",
        class_name: "Counter",
      }],
    },
  });
  const donorADir = await Deno.makeTempDir({ prefix: "cells-serial-a-" });
  const donorBDir = await Deno.makeTempDir({ prefix: "cells-serial-b-" });
  const survivorDir = await Deno.makeTempDir({ prefix: "cells-serial-survivor-" });
  const ports: number[] = [];
  while (ports.length < 6) {
    const port = availableLoopbackPort();
    if (!ports.includes(port)) ports.push(port);
  }
  const [
    donorAPort,
    donorAInternalPort,
    donorBPort,
    donorBInternalPort,
    survivorPort,
    survivorInternalPort,
  ] = ports;
  const children: Deno.ChildProcess[] = [];
  const donorLogs: Promise<string>[] = [];
  const startNode = (
    node: string,
    port: number,
    internalPort: number,
    directory: string,
    donor: boolean,
  ) => {
    const child = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${port}`,
        "--internal-listen",
        `127.0.0.1:${internalPort}`,
        "--advertise",
        `127.0.0.1:${internalPort}`,
      ],
      env: {
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        CELLD_NODE: node,
        CELLD_WORKERS: "2",
        CELLD_MAX_RESIDENT_CELLS: "100",
        CELLD_RELEASES: "8",
        CELLD_SHUTDOWN_DRAIN_MS: "5000",
        // The survivor's teardown must not wait on a token, but the donors
        // must: waiting is the serialization under test.
        CELLD_DRAIN_TOKEN_WAIT_MS: donor ? "30000" : "0",
        CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
        CELLD_PACED_HANDOFF: donor ? "on" : "off",
        CELLD_OUTPUT_GATE: "0",
        TMPDIR: directory,
        RUST_LOG: "celld=info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    children.push(child);
    const streams = [
      new Response(child.stdout).text(),
      new Response(child.stderr).text(),
    ];
    if (donor) donorLogs.push(...streams);
    return child;
  };
  let loading = true;
  const failures: string[] = [];
  let attemptFailures = 0;
  const successful = new Map<string, number>();
  try {
    const donorA = startNode("serial-donor-a", donorAPort, donorAInternalPort, donorADir, true);
    const donorB = startNode("serial-donor-b", donorBPort, donorBInternalPort, donorBDir, true);
    const scopes = new Map<string, string>();
    const initialValues = new Map<string, number>();
    const warm = async (port: number, cells: string[]) => {
      for (const cell of cells) {
        assert.deepEqual(await waitForJson(port, `/?cell=${cell}`), { value: 1 });
        scopes.set(
          cell,
          await (await fetch(`http://127.0.0.1:${port}/scope?cell=${cell}`)).text(),
        );
        const state = await waitForJson(port, `/counter-state?cell=${cell}`) as {
          value: number;
        };
        initialValues.set(cell, state.value);
      }
    };
    const donorACells = Array.from({ length: 6 }, (_, index) => `cell-a-${index}`);
    const donorBCells = Array.from({ length: 6 }, (_, index) => `cell-b-${index}`);
    await warm(donorAPort, donorACells);
    await warm(donorBPort, donorBCells);
    const survivor = startNode(
      "serial-survivor",
      survivorPort,
      survivorInternalPort,
      survivorDir,
      false,
    );
    assert.deepEqual(await waitForJson(survivorPort, "/?cell=survivor-anchor"), { value: 1 });

    // Continuous traffic through the survivor keeps one cell hot on each
    // donor, so the first drain takes long enough that the second donor
    // observably waits for the token.
    const trafficCells = ["cell-a-0", "cell-b-0"];
    const load = Promise.all(trafficCells.flatMap((cell) =>
      Array.from({ length: 3 }, async () => {
        while (loading) {
          let terminal: string | null = null;
          for (let attempt = 0; attempt < 3; attempt++) {
            try {
              const response = await fetch(
                `http://127.0.0.1:${survivorPort}/?cell=${cell}`,
                { signal: AbortSignal.timeout(5_000) },
              );
              const body = await response.text();
              if (response.status === 200) {
                successful.set(cell, (successful.get(cell) ?? 0) + 1);
                terminal = null;
                break;
              }
              attemptFailures++;
              terminal = `HTTP ${response.status}: ${body}`;
            } catch (error) {
              attemptFailures++;
              terminal = error instanceof Error ? error.message : String(error);
            }
          }
          if (terminal !== null) failures.push(terminal);
        }
      })
    ));

    await new Promise((resolve) => setTimeout(resolve, 200));
    donorA.kill("SIGTERM");
    donorB.kill("SIGTERM");
    const statusA = await waitForExit(donorA, 30_000);
    const statusB = await waitForExit(donorB, 45_000);
    loading = false;
    await load;
    assert.equal(statusA.success, true, `donor A exited with ${statusA.code}`);
    assert.equal(statusB.success, true, `donor B exited with ${statusB.code}`);
    const logs = (await Promise.all(donorLogs)).join("\n");
    const acquired = logs.split("\n").filter((line) =>
      line.includes('event="drain_token_acquired"')
    );
    assert.equal(
      acquired.length,
      2,
      `each donor must acquire the drain token exactly once:\n${logs}`,
    );
    assert.ok(
      !logs.includes('event="drain_token_bypassed"'),
      `no donor may bypass the token in an uncontended-grace fleet:\n${logs}`,
    );
    const waits = acquired.map((line) => Number(line.match(/waited_ms=(\d+)/)?.[1] ?? "-1"));
    assert.ok(
      waits.every((wait) => wait >= 0),
      `every acquisition must record its wait:\n${acquired.join("\n")}`,
    );
    assert.ok(
      Math.max(...waits) >= 500,
      `the second donor must observably wait for the first drain: waits=${waits.join(",")}`,
    );
    const finalToken = JSON.parse(bucket.readText("drain/token.json") ?? "null") as {
      expires_ms?: number;
    } | null;
    assert.equal(
      finalToken?.expires_ms,
      0,
      "the last release must leave an expired token, not a live claim",
    );
    for (const [cell, scope] of scopes) {
      const ownership = JSON.parse(
        bucket.readText(`cells/${scope}/own.json`) ?? "null",
      ) as { node?: string; epoch?: number } | null;
      assert.equal(ownership?.node, "serial-survivor", `${cell} must finish on the survivor`);
      assert.ok((ownership?.epoch ?? 0) >= 2, `${cell} must advance beyond the released epoch`);
      const response = await waitForJson(survivorPort, `/counter-state?cell=${cell}`) as {
        value: number;
      };
      const acknowledged = (initialValues.get(cell) ?? 0) + (successful.get(cell) ?? 0);
      assert.ok(
        response.value >= acknowledged,
        `${cell} must retain all ${acknowledged} acknowledged increments; restored ${response.value}`,
      );
    }
    assert.equal(
      failures.length,
      0,
      `traffic failed during the serialized drains (${failures.length}): ${
        failures.slice(0, 5).join("; ")
      }\n${logs}`,
    );
    assert.ok(
      attemptFailures <= 48,
      `retries across two drains must stay bounded; saw ${attemptFailures} failed attempts`,
    );
    survivor.kill("SIGKILL");
    await survivor.status;
  } finally {
    loading = false;
    await stop(children, [bucket.server], [donorADir, donorBDir, survivorDir]);
  }
}
