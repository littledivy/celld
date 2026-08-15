// Managed-mode startup and failover: what a node does when the control
// plane is unreachable, revoked, cached, or replaced by a peer.
// Extracted verbatim from runtime_modes.ts.
import assert from "node:assert/strict";
import {
  binary,
  listeningDemoPorts,
  localServer,
  managedBucket,
  origin,
  type RecordedRequest,
  stop,
  waitForBody,
  waitForExit,
  waitForManagedNodes,
  waitForNewDemoPort,
} from "./modes_shared.ts";

export async function managedStartupFailureStatesAreSpecific(): Promise<void> {
  for (
    const testCase of [
      {
        name: "bucket-unavailable",
        status: 503,
        state: "bucket_unavailable",
        error: /bucket unavailable or inaccessible/,
      },
      {
        name: "credential-revoked",
        status: 403,
        state: "credential_revoked",
        error: /managed storage credential was rejected or revoked/,
      },
    ]
  ) {
    const bucket = localServer(() =>
      new Response(
        `<Error><Code>${
          testCase.status === 403 ? "AccessDenied" : "ServiceUnavailable"
        }</Code></Error>`,
        {
          status: testCase.status,
          headers: { "Content-Type": "application/xml" },
        },
      )
    );
    const configDirectory = await Deno.makeTempDir({
      prefix: `cells-${testCase.name}-config-`,
    });
    const runtimeDirectory = await Deno.makeTempDir({
      prefix: `cells-${testCase.name}-runtime-`,
    });
    await Deno.writeTextFile(
      `${configDirectory}/cloud.json`,
      JSON.stringify({
        version: 1,
        installation_id: `inst_${testCase.name.replace("-", "_")}`,
        installation_token: "installation-secret",
        credential_version: 1,
        fleet_id: "fleet-startup-state",
        environment_id: "environment-startup-state",
        control_url: "http://127.0.0.1:9",
        environment: "prod",
        script_name: "hello",
        storage: {
          bucket: "managed-test",
          endpoint: origin(bucket),
          region: "auto",
          access_key_id: "managed-access",
          secret_access_key: "managed-secret",
        },
      }),
    );
    const child = new Deno.Command(binary, {
      args: ["--control-plane"],
      env: {
        CELLD_CONFIG_DIR: configDirectory,
        TMPDIR: runtimeDirectory,
        AWS_EC2_METADATA_DISABLED: "true",
        AWS_MAX_ATTEMPTS: "1",
        RUST_LOG: "celld=info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const output = Promise.all([
      new Response(child.stdout).text(),
      new Response(child.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    try {
      const status = await waitForExit(child, 10_000);
      const logs = await output;
      assert.equal(status.success, false);
      assert.match(logs, new RegExp(`managed_state="${testCase.state}"`));
      assert.match(logs, testCase.error);
    } finally {
      await stop(
        [child],
        [bucket],
        [configDirectory, runtimeDirectory],
      );
    }
  }
}

export async function revokedControlCredentialDoesNotStopServing(): Promise<void> {
  const expectedBody = `revoked-control-${crypto.randomUUID()}`;
  const source = `export default { fetch() { return new Response(${
    JSON.stringify(expectedBody)
  }); } };`;
  const bucket = managedBucket(source);
  const controlRequests: RecordedRequest[] = [];
  const control = localServer((request) => {
    controlRequests.push({
      method: request.method,
      pathname: new URL(request.url).pathname,
    });
    return Response.json({ error: "unauthorized" }, { status: 403 });
  });
  const configDirectory = await Deno.makeTempDir({
    prefix: "cells-revoked-control-config-",
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "cells-revoked-control-runtime-",
  });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_revoked_control",
      installation_token: "revoked-control-token",
      credential_version: 1,
      fleet_id: "fleet-revoked-control",
      environment_id: "environment-revoked-control",
      control_url: origin(control),
      environment: "prod",
      script_name: "hello",
      storage: {
        bucket: "managed-test",
        endpoint: origin(bucket.server),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
      },
    }),
  );
  const before = await listeningDemoPorts();
  const child = new Deno.Command(binary, {
    args: ["--control-plane"],
    env: {
      CELLD_CONFIG_DIR: configDirectory,
      TMPDIR: runtimeDirectory,
      CELLD_TTL_MS: "60000",
      // Bucket posture pinned: this suite asserts pre-fleet-default
      // semantics (idle I/O counts, ack-time C1 reads).
      CELLD_DURABILITY: "bucket",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "info",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const output = Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ]).then((parts) => parts.join("\n"));
  try {
    const port = await waitForNewDemoPort(before);
    await waitForBody(port, expectedBody);
    const presenceDeadline = Date.now() + 5_000;
    while (
      !controlRequests.some((request) => request.pathname === "/api/agent/presence") &&
      Date.now() < presenceDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.ok(
      controlRequests.some((request) => request.pathname === "/api/agent/presence"),
      "the rejected credential must be exercised on the advisory socket",
    );
    await waitForBody(port, expectedBody);
    child.kill("SIGTERM");
    await child.status;
    const logs = await output;
    assert.match(
      logs,
      /managed_state="credential_revoked"/,
      `revoked control credentials must produce a stable state:\n${logs}`,
    );
    assert.doesNotMatch(
      logs,
      /credential rejected or revoked; serving cannot start/,
      "control credential revocation must not imply a bucket-backed serving outage",
    );
  } finally {
    await stop(
      [child],
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

export async function twoCachedManagedNodesStartWhileControlIsUnavailable(): Promise<void> {
  const uniqueBody = `managed-offline-${crypto.randomUUID()}`;
  const source = `export default { fetch() { return new Response(${
    JSON.stringify(uniqueBody)
  }); } };`;
  const bucket = managedBucket(source);
  const controlRequests: RecordedRequest[] = [];
  const control = localServer((request) => {
    controlRequests.push({
      method: request.method,
      pathname: new URL(request.url).pathname,
    });
    return new Response(null, { status: 503 });
  });
  const configDirectory = await Deno.makeTempDir({ prefix: "cells-managed-mode-" });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_offline_integration",
      installation_token: "installation-secret",
      fleet_id: "fleet-offline-integration",
      environment_id: "environment-offline-integration",
      control_url: origin(control),
      environment: "prod",
      script_name: "hello",
      storage: {
        bucket: "managed-test",
        endpoint: origin(bucket.server),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
      },
    }),
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "cells-managed-runtime-" });
  const environment = {
    CELLD_CONFIG_DIR: configDirectory,
    TMPDIR: runtimeDirectory,
    CELLD_TTL_MS: "60000",
    // Bucket posture pinned: this suite asserts pre-fleet-default
    // semantics (idle I/O counts, ack-time C1 reads).
    CELLD_DURABILITY: "bucket",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  const children: Deno.ChildProcess[] = [];
  try {
    children.push(
      new Deno.Command(binary, {
        args: ["--control-plane"],
        env: environment,
        stdout: "null",
        stderr: "inherit",
      }).spawn(),
    );
    const first = await waitForManagedNodes(uniqueBody, 1);
    children.push(
      new Deno.Command(binary, {
        args: ["--control-plane"],
        env: environment,
        stdout: "null",
        stderr: "inherit",
      }).spawn(),
    );
    const both = await waitForManagedNodes(uniqueBody, 2);
    assert.equal(new Set(both).size >= 2, true);
    assert.ok(both.includes(first[0]));
    assert.ok(
      controlRequests.length > 0,
      "managed nodes should attempt their advisory control connection",
    );
    assert.ok(
      bucket.requests.some((request) =>
        request.method === "GET" &&
        request.pathname.endsWith("/deploy/current.json")
      ),
      "managed nodes must load deployment state directly from the bucket",
    );
  } finally {
    await stop(
      children,
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

export async function warmManagedRestartUsesSavedEnrollment(): Promise<void> {
  const expectedBody = `managed-warm-restart-${crypto.randomUUID()}`;
  const source = `export default { fetch() { return new Response(${
    JSON.stringify(expectedBody)
  }); } };`;
  const bucket = managedBucket(source);
  const controlRequests: RecordedRequest[] = [];
  let presenceConnections = 0;
  const control = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    controlRequests.push({
      method: request.method,
      pathname,
    });
    assert.equal(
      request.headers.get("Authorization"),
      "Bearer warm-installation-secret",
    );
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onopen = () => presenceConnections++;
      return response;
    }
    if (
      pathname === "/api/agent/commands/next" &&
      request.method === "POST"
    ) {
      return new Response(null, { status: 204 });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });
  const configDirectory = await Deno.makeTempDir({
    prefix: "cells-managed-warm-config-",
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "cells-managed-warm-runtime-",
  });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_warm_restart",
      installation_token: "warm-installation-secret",
      credential_version: 1,
      fleet_id: "fleet-warm-restart",
      environment_id: "environment-warm-restart",
      control_url: origin(control),
      environment: "prod",
      script_name: "hello",
      storage: {
        bucket: "managed-test",
        endpoint: origin(bucket.server),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
      },
    }),
  );
  const environment = {
    CELLD_CONFIG_DIR: configDirectory,
    TMPDIR: runtimeDirectory,
    CELLD_TTL_MS: "60000",
    // Bucket posture pinned: this suite asserts pre-fleet-default
    // semantics (idle I/O counts, ack-time C1 reads).
    CELLD_DURABILITY: "bucket",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  const children: Deno.ChildProcess[] = [];
  const nodeKeys = () =>
    new Set(
      bucket.keys().filter((key) => key.startsWith("nodes/") && key.endsWith(".json")),
    );

  try {
    const beforeFirst = await listeningDemoPorts();
    const first = new Deno.Command(binary, {
      args: ["--control-plane"],
      env: environment,
      stdout: "null",
      stderr: "inherit",
    }).spawn();
    children.push(first);
    const firstPort = await waitForNewDemoPort(beforeFirst);
    await waitForBody(firstPort, expectedBody);
    const firstNodeKeys = nodeKeys();
    assert.equal(firstNodeKeys.size, 1);
    first.kill("SIGTERM");
    await first.status;

    const beforeSecond = await listeningDemoPorts();
    const second = new Deno.Command(binary, {
      args: ["--control-plane"],
      env: environment,
      stdout: "null",
      stderr: "inherit",
    }).spawn();
    children.push(second);
    const secondPort = await waitForNewDemoPort(beforeSecond);
    await waitForBody(secondPort, expectedBody);
    const secondNodeKeys = nodeKeys();
    assert.ok(
      [...secondNodeKeys].some((key) => !firstNodeKeys.has(key)),
      "a managed restart must create a fresh node-session identity",
    );

    const presenceDeadline = Date.now() + 5_000;
    while (presenceConnections < 2 && Date.now() < presenceDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.ok(
      presenceConnections >= 2,
      "both warm starts must reconnect the advisory managed channel",
    );
    assert.equal(
      controlRequests.some((request) => request.pathname.startsWith("/api/instances/claims")),
      false,
      "a warm start must never return to browser enrollment",
    );
    assert.ok(
      bucket.requests.filter((request) =>
        request.method === "GET" &&
        request.pathname.endsWith("/deploy/current.json")
      ).length >= 2,
      "each start must load the authoritative deployment from the bucket",
    );
  } finally {
    await stop(
      children,
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

export async function twoBareManagedNodesProxyAndFailOver(): Promise<void> {
  const healthBody = `two-node-demo-${crypto.randomUUID()}`;
  const source = `
    export class Counter {
      constructor(state) {
        this.storage = state.storage;
      }
      async fetch() {
        const value = (await this.storage.get("value") ?? 0) + 1;
        await this.storage.put("value", value);
        return new Response(String(value));
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const id = env.COUNTER.idFromName("two-node-demo");
        if (url.pathname === "/") return new Response(${JSON.stringify(healthBody)});
        if (url.pathname === "/scope") {
          return new Response("Counter:" + id.toString());
        }
        try {
          const response = await env.COUNTER.get(id).fetch("http://counter/");
          return new Response(await response.text());
        } catch (error) {
          return new Response(JSON.stringify({
            name: error?.name,
            code: error?.code,
            retryable: error?.retryable,
          }), {
            status: 503,
            headers: { "content-type": "application/json" },
          });
        }
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Counter"],
    sqliteClasses: ["Counter"],
    // A takeover must overlap independent LTX reads. The fleet needed about
    // eleven minutes to replay 5,394 files serially after a node fence.
    replicaGetDelayMs: 100,
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "COUNTER",
        class_name: "Counter",
      }],
    },
  });
  let presenceConnections = 0;
  const control = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onopen = () => presenceConnections++;
      return response;
    }
    if (
      pathname === "/api/agent/commands/next" &&
      request.method === "POST"
    ) {
      return new Response(null, { status: 204 });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });
  const configDirectory = await Deno.makeTempDir({
    prefix: "cells-two-node-demo-config-",
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "cells-two-node-demo-runtime-",
  });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_two_node_demo",
      installation_token: "installation-secret",
      credential_version: 1,
      fleet_id: "fleet-two-node-demo",
      environment_id: "environment-two-node-demo",
      control_url: origin(control),
      environment: "prod",
      script_name: "hello",
      storage: {
        bucket: "managed-test",
        endpoint: origin(bucket.server),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
      },
    }),
  );
  const environment = {
    CELLD_CONFIG_DIR: configDirectory,
    TMPDIR: runtimeDirectory,
    CELLD_TTL_MS: "1000",
    // Bucket posture pinned: this suite asserts pre-fleet-default
    // semantics (idle I/O counts, ack-time C1 reads).
    CELLD_DURABILITY: "bucket",
    CELLD_PRESENCE_HEARTBEAT_MS: "100",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "info",
  };
  const children: Deno.ChildProcess[] = [];
  try {
    const beforeA = await listeningDemoPorts();
    const nodeA = new Deno.Command(binary, {
      args: ["--control-plane"],
      env: environment,
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const nodeALogs = Promise.all([
      new Response(nodeA.stdout).text(),
      new Response(nodeA.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(nodeA);
    const portA = await waitForNewDemoPort(beforeA);
    await waitForBody(portA, healthBody);

    const beforeB = await listeningDemoPorts();
    const nodeB = new Deno.Command(binary, {
      args: ["--control-plane"],
      env: environment,
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const nodeBLogs = Promise.all([
      new Response(nodeB.stdout).text(),
      new Response(nodeB.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(nodeB);
    const portB = await waitForNewDemoPort(beforeB);
    await waitForBody(portB, healthBody);
    assert.notEqual(portA, portB);

    const scope = await (await fetch(`http://127.0.0.1:${portA}/scope`)).text();
    const ownershipKey = `cells/${scope}/own.json`;
    const first = await fetch(`http://127.0.0.1:${portA}/cell`);
    assert.equal(first.status, 200);
    assert.equal(await first.text(), "1");
    const ownershipBefore = bucket.readText(ownershipKey);
    assert.ok(ownershipBefore, "node A must publish cell ownership");

    const proxied = await fetch(`http://127.0.0.1:${portB}/cell`);
    assert.equal(proxied.status, 200);
    assert.equal(await proxied.text(), "2");
    assert.ok(
      bucket.keys().filter((key) => key.endsWith(".ltx")).length >= 2,
      "two acknowledged writes must leave multiple restore inputs",
    );
    assert.equal(
      bucket.readText(ownershipKey),
      ownershipBefore,
      "proxying through node B must not move ownership",
    );

    nodeA.kill("SIGKILL");
    await nodeA.status;
    const beforeExpiry = await fetch(`http://127.0.0.1:${portB}/cell`);
    assert.equal(beforeExpiry.status, 503);
    assert.deepEqual(await beforeExpiry.json(), {
      name: "DurableObjectRoutingError",
      code: "owner_unreachable",
      retryable: true,
    });
    assert.equal(
      bucket.readText(ownershipKey),
      ownershipBefore,
      "an unreachable owner with a live lease must not be displaced",
    );

    await new Promise((resolve) => setTimeout(resolve, 1_200));
    const deadline = Date.now() + 5_000;
    let recovered: Response | null = null;
    while (Date.now() < deadline) {
      const response = await fetch(`http://127.0.0.1:${portB}/cell`);
      if (response.status === 200) {
        recovered = response;
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assert.ok(recovered, "node B must take over after node A's lease expires");
    assert.equal(await recovered.text(), "3");
    assert.ok(
      bucket.maxConcurrentReplicaGets() > 1,
      "a takeover must download independent LTX files concurrently",
    );
    const ownershipAfter = bucket.readText(ownershipKey);
    assert.ok(ownershipAfter);
    const beforeRecord = JSON.parse(ownershipBefore);
    const afterRecord = JSON.parse(ownershipAfter);
    assert.notEqual(afterRecord.node, beforeRecord.node);
    assert.equal(afterRecord.epoch, beforeRecord.epoch + 1);

    nodeB.kill("SIGTERM");
    await nodeB.status;
    const logsA = await nodeALogs;
    const logsB = await nodeBLogs;
    // ltx restores the taken-over cell from the bucket's replica objects
    // (the litestream era matched its local-crash wording here).
    assert.match(logsB, /restored remote replica/);
    assert.match(logsA, /managed_state="connected"/);
    assert.match(logsB, /managed_state="connected"/);
    assert.ok(presenceConnections >= 2);
  } finally {
    await stop(
      children,
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

// Regression case for denoland/celld#142 (celld.dev#28): a cell whose only
// writes originate in alarm() handlers must ship LTX segments and survive
// owner loss. On v0.1.0 the replicator only learned of a write from the
// response path's await_durable, so alarm-only cells never looked dirty and
// nothing uploaded until an unrelated HTTP write flushed the backlog.
export async function alarmOnlyWritesAreDurablyReplicated(): Promise<void> {
  const healthBody = `alarm-only-demo-${crypto.randomUUID()}`;
  const source = `
    export class Agent {
      constructor(state) {
        this.storage = state.storage;
      }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.pathname === "/arm") {
          await this.storage.setAlarm(Date.now() + 100);
          return new Response("armed");
        }
        return new Response(String((await this.storage.get("fires")) ?? 0));
      }
      async alarm() {
        const fires = ((await this.storage.get("fires")) ?? 0) + 1;
        await this.storage.put("fires", fires);
        if (fires < 5) await this.storage.setAlarm(Date.now() + 100);
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const id = env.AGENT.idFromName("alarm-only-demo");
        if (url.pathname === "/") return new Response(${JSON.stringify(healthBody)});
        if (url.pathname === "/scope") {
          return new Response("Agent:" + id.toString());
        }
        try {
          const response = await env.AGENT.get(id).fetch("http://agent" + url.pathname);
          return new Response(await response.text(), { status: response.status });
        } catch (error) {
          return new Response(JSON.stringify({
            name: error?.name,
            code: error?.code,
            retryable: error?.retryable,
          }), {
            status: 503,
            headers: { "content-type": "application/json" },
          });
        }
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
  const control = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      const { response } = Deno.upgradeWebSocket(request);
      return response;
    }
    if (pathname === "/api/agent/commands/next" && request.method === "POST") {
      return new Response(null, { status: 204 });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });
  const configDirectory = await Deno.makeTempDir({
    prefix: "cells-alarm-only-config-",
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "cells-alarm-only-runtime-",
  });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_alarm_only",
      installation_token: "installation-secret",
      credential_version: 1,
      fleet_id: "fleet-alarm-only",
      environment_id: "environment-alarm-only",
      control_url: origin(control),
      environment: "prod",
      script_name: "hello",
      storage: {
        bucket: "managed-test",
        endpoint: origin(bucket.server),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
      },
    }),
  );
  const environment = {
    CELLD_CONFIG_DIR: configDirectory,
    TMPDIR: runtimeDirectory,
    CELLD_TTL_MS: "1000",
    // Bucket posture pinned: this suite asserts pre-fleet-default
    // semantics (idle I/O counts, ack-time C1 reads).
    CELLD_DURABILITY: "bucket",
    CELLD_PRESENCE_HEARTBEAT_MS: "100",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    // Alarms in this test are always due within 100 ms; keep their cell
    // resident so every fire runs on the owner rather than through a wake.
    CELLD_ALARM_RESIDENT_MS: "60000",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "info",
  };
  const children: Deno.ChildProcess[] = [];
  try {
    const beforeA = await listeningDemoPorts();
    const nodeA = new Deno.Command(binary, {
      args: ["--control-plane"],
      env: environment,
      stdout: "null",
      stderr: "null",
    }).spawn();
    children.push(nodeA);
    const portA = await waitForNewDemoPort(beforeA);
    await waitForBody(portA, healthBody);

    const beforeB = await listeningDemoPorts();
    const nodeB = new Deno.Command(binary, {
      args: ["--control-plane"],
      env: environment,
      stdout: "null",
      stderr: "null",
    }).spawn();
    children.push(nodeB);
    const portB = await waitForNewDemoPort(beforeB);
    await waitForBody(portB, healthBody);

    const scope = await (await fetch(`http://127.0.0.1:${portA}/scope`)).text();
    const segments = () =>
      bucket.keys().filter((key) => key.startsWith(`cells/${scope}/`) && key.endsWith(".ltx"))
        .length;

    // One HTTP write arms the loop. The output gate proves the arm before
    // acknowledging it, so any segment it ships is up when this returns.
    const armed = await fetch(`http://127.0.0.1:${portA}/arm`);
    assert.equal(armed.status, 200);
    assert.equal(await armed.text(), "armed");
    const base = segments();

    // The property under test: with no further HTTP touching the cell, the
    // alarm writes alone must reach the bucket. Poll the bucket only — a
    // request to the cell here could flush the backlog and mask the bug.
    const shipDeadline = Date.now() + 20_000;
    while (segments() <= base && Date.now() < shipDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assert.ok(
      segments() > base,
      "alarm-driven writes must ship LTX segments without any HTTP write",
    );

    const fireDeadline = Date.now() + 20_000;
    let fires = 0;
    while (fires < 5 && Date.now() < fireDeadline) {
      const response = await fetch(`http://127.0.0.1:${portA}/fires`);
      fires = Number(await response.text());
      if (fires < 5) await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assert.equal(fires, 5, "the alarm loop must complete its five fires");

    nodeA.kill("SIGKILL");
    await nodeA.status;
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    const recoverDeadline = Date.now() + 10_000;
    let survivor = -1;
    while (Date.now() < recoverDeadline) {
      const response = await fetch(`http://127.0.0.1:${portB}/fires`);
      if (response.status === 200) {
        survivor = Number(await response.text());
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    // At most the final in-flight alarm may be unproven at the kill, and
    // at-least-once delivery may refire it once after the restore; anything
    // below 4 is lost durable history (v0.1.0 read 0 here).
    assert.ok(
      survivor >= 4 && survivor <= 6,
      `a survivor must restore the alarm-written state, read ${survivor}`,
    );
  } finally {
    await stop(
      children,
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}
