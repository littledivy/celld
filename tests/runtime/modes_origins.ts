// The `origins` suite: one script served identically across every
// runtime mode and storage origin. Extracted verbatim from
// runtime_modes.ts; the harness lives in modes_shared.ts.
import assert from "node:assert/strict";
import {
  assertAlarmFires,
  assertAlarmValue,
  assertCounterSequence,
  assertCounterValue,
  assertWebSocketEcho,
  availableLoopbackPort,
  binary,
  installationStorageConfig,
  localServer,
  managedBucket,
  type ManagedStorageOrigin,
  origin,
  type RecordedRequest,
  stop,
  waitForBody,
} from "./modes_shared.ts";

export async function sameWorkerServesAcrossRuntimeModes(
  storageOrigin: ManagedStorageOrigin,
): Promise<void> {
  const expectedBody = `mode-parity-${crypto.randomUUID()}`;
  const source = `
    export class Counter {
      constructor(state) {
        this.storage = state.storage;
      }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.pathname === "/arm") {
          await this.storage.put("alarm-count", 0);
          await this.storage.setAlarm(Date.now() + 100);
          return new Response("armed");
        }
        if (url.pathname === "/alarm-status") {
          return new Response(String(await this.storage.get("alarm-count") ?? 0));
        }
        if (url.pathname === "/ws") {
          const pair = new WebSocketPair();
          const server = pair[0];
          server.accept();
          server.addEventListener("message", (event) => {
            server.send("echo:" + event.data);
          });
          return new Response(null, { status: 101, webSocket: pair[1] });
        }
        const value = (await this.storage.get("value") ?? 0) + 1;
        await this.storage.put("value", value);
        return new Response(String(value));
      }
      async alarm() {
        const value = await this.storage.get("alarm-count") ?? 0;
        await this.storage.put("alarm-count", value + 1);
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (["/counter", "/arm", "/alarm-status", "/ws"].includes(url.pathname)) {
          const id = env.COUNTER.idFromName(url.searchParams.get("name") ?? "default");
          return env.COUNTER.get(id).fetch(request);
        }
        return new Response(${JSON.stringify(expectedBody)});
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Counter"],
    sqliteClasses: ["Counter"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "COUNTER",
        class_name: "Counter",
      }],
    },
  });
  const ownershipRecordCount = () =>
    bucket.keys().filter((key) => key.startsWith("cells/") && key.endsWith("/own.json")).length;
  const offlineRequests: RecordedRequest[] = [];
  const offlineControl = localServer((request) => {
    offlineRequests.push({
      method: request.method,
      pathname: new URL(request.url).pathname,
    });
    return new Response(null, { status: 503 });
  });
  let onlinePresenceConnections = 0;
  const onlinePresenceMessages: Array<Record<string, unknown>> = [];
  const onlineRequests: RecordedRequest[] = [];
  let onlineControlAvailable = true;
  const onlinePresenceSockets = new Set<WebSocket>();
  const onlineControl = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    onlineRequests.push({ method: request.method, pathname });
    assert.equal(
      request.headers.get("Authorization"),
      "Bearer installation-secret",
    );
    if (!onlineControlAvailable) {
      return new Response(null, { status: 503 });
    }
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      const { socket, response } = Deno.upgradeWebSocket(request);
      onlinePresenceSockets.add(socket);
      socket.onopen = () => onlinePresenceConnections++;
      socket.onclose = () => onlinePresenceSockets.delete(socket);
      socket.onmessage = (event) => {
        if (typeof event.data !== "string") return;
        onlinePresenceMessages.push(JSON.parse(event.data));
      };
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
  const standaloneRuntime = await Deno.makeTempDir({ prefix: "cells-parity-standalone-" });
  const standaloneRemoteRuntime = await Deno.makeTempDir({
    prefix: "cells-parity-standalone-remote-",
  });
  const onlineConfig = await Deno.makeTempDir({ prefix: "cells-parity-online-config-" });
  const onlineRuntime = await Deno.makeTempDir({ prefix: "cells-parity-online-runtime-" });
  const onlineRemoteRuntime = await Deno.makeTempDir({
    prefix: "cells-parity-online-remote-",
  });
  const onlineDiagnosticRuntime = await Deno.makeTempDir({
    prefix: "cells-parity-online-diagnostic-",
  });
  const offlineConfig = await Deno.makeTempDir({ prefix: "cells-parity-offline-config-" });
  const offlineRuntime = await Deno.makeTempDir({ prefix: "cells-parity-offline-runtime-" });
  const offlineRemoteRuntime = await Deno.makeTempDir({
    prefix: "cells-parity-offline-remote-",
  });
  const children: Deno.ChildProcess[] = [];

  const writeManagedConfig = async (
    directory: string,
    installationId: string,
    controlUrl: string,
  ) => {
    await Deno.writeTextFile(
      `${directory}/cloud.json`,
      JSON.stringify({
        version: 1,
        installation_id: installationId,
        installation_token: "installation-secret",
        credential_version: 1,
        fleet_id: "fleet-parity-integration",
        environment_id: "environment-parity-integration",
        control_url: controlUrl,
        environment: "prod",
        script_name: "hello",
        ...installationStorageConfig(storageOrigin, origin(bucket.server)),
      }),
    );
  };
  await writeManagedConfig(
    onlineConfig,
    "inst_parity_online",
    origin(onlineControl),
  );
  await writeManagedConfig(
    offlineConfig,
    "inst_parity_offline",
    origin(offlineControl),
  );

  const commonEnvironment = {
    CELLD_TTL_MS: "1000",
    // Bucket posture pinned: this suite asserts pre-fleet-default
    // semantics (idle I/O counts, ack-time C1 reads).
    CELLD_DURABILITY: "bucket",
    CELLD_PRESENCE_HEARTBEAT_MS: "100",
    CELLD_PRESENCE_SHADOW: "1",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    AWS_ACCESS_KEY_ID: "standard-chain-access",
    AWS_SECRET_ACCESS_KEY: "standard-chain-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  try {
    const standalonePort = availableLoopbackPort();
    const standalone = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${standalonePort}`,
      ],
      env: {
        ...commonEnvironment,
        TMPDIR: standaloneRuntime,
        CELLD_NODE: "parity-standalone-before-crash",
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        RUST_LOG: "info",
      },
      stdout: "null",
      stderr: "inherit",
    }).spawn();
    children.push(standalone);
    await waitForBody(standalonePort, expectedBody);
    const standaloneOwnership = ownershipRecordCount();
    await assertCounterSequence(standalonePort, "standalone");
    await assertAlarmFires(standalonePort, "standalone");
    await assertWebSocketEcho(standalonePort, "standalone");
    assert.equal(ownershipRecordCount(), standaloneOwnership + 1);
    // Fire a write whose replica upload cannot land: the output gate holds
    // its ack, so it is abandoned unacknowledged. The restart re-acquires
    // the next epoch from the bucket, so the unacked write is legitimately
    // discarded — RPO=0 covers acknowledged writes.
    bucket.faults.failReplicaWrites = true;
    fetch(
      `http://127.0.0.1:${standalonePort}/counter?name=${encodeURIComponent("standalone")}`,
      { signal: AbortSignal.timeout(1_500) },
    ).then((response) => response.body?.cancel()).catch(() => {});
    await new Promise((resolve) => setTimeout(resolve, 500));
    standalone.kill("SIGKILL");
    await standalone.status;
    bucket.faults.failReplicaWrites = false;
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    const standaloneRestart = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${standalonePort}`,
      ],
      env: {
        ...commonEnvironment,
        TMPDIR: standaloneRuntime,
        CELLD_NODE: "parity-standalone-after-crash",
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        RUST_LOG: "info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const standaloneRestartLogs = Promise.all([
      new Response(standaloneRestart.stdout).text(),
      new Response(standaloneRestart.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(standaloneRestart);
    await waitForBody(standalonePort, expectedBody);
    await assertCounterValue(standalonePort, "standalone", "3");
    await assertAlarmValue(standalonePort, "standalone", "1");
    await assertWebSocketEcho(standalonePort, "standalone");
    assert.equal(ownershipRecordCount(), standaloneOwnership + 1);
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    standaloneRestart.kill("SIGKILL");
    await standaloneRestart.status;
    assert.match(
      await standaloneRestartLogs,
      /restored remote replica/,
    );
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    const standaloneRemote = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${standalonePort}`,
      ],
      env: {
        ...commonEnvironment,
        TMPDIR: standaloneRemoteRuntime,
        CELLD_NODE: "parity-standalone-after-host-loss",
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        RUST_LOG: "info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const standaloneRemoteLogs = Promise.all([
      new Response(standaloneRemote.stdout).text(),
      new Response(standaloneRemote.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(standaloneRemote);
    await waitForBody(standalonePort, expectedBody);
    await assertCounterValue(standalonePort, "standalone", "4");
    await assertAlarmValue(standalonePort, "standalone", "1");
    await assertWebSocketEcho(standalonePort, "standalone");
    assert.equal(ownershipRecordCount(), standaloneOwnership + 1);
    standaloneRemote.kill("SIGTERM");
    await standaloneRemote.status;
    const standaloneRemoteLogText = await standaloneRemoteLogs;
    assert.match(standaloneRemoteLogText, /restored remote replica/);
    assert.doesNotMatch(standaloneRemoteLogText, /restored local crash epoch/);

    const onlinePort = availableLoopbackPort();
    let onlineInternalPort = availableLoopbackPort();
    while (onlineInternalPort === onlinePort) {
      onlineInternalPort = availableLoopbackPort();
    }
    const online = new Deno.Command(binary, {
      args: [
        "--control-plane",
        "--listen",
        `127.0.0.1:${onlinePort}`,
        "--internal-listen",
        `127.0.0.1:${onlineInternalPort}`,
      ],
      env: {
        ...commonEnvironment,
        CELLD_CONFIG_DIR: onlineConfig,
        TMPDIR: onlineRuntime,
        CELLD_NODE: "parity-managed-online-before-crash",
        RUST_LOG: "info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const onlineLogs = Promise.all([
      new Response(online.stdout).text(),
      new Response(online.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(online);
    await waitForBody(onlinePort, expectedBody);
    const onlineOwnership = ownershipRecordCount();
    await assertCounterSequence(onlinePort, "managed-online");
    await assertAlarmFires(onlinePort, "managed-online");
    await assertWebSocketEcho(onlinePort, "managed-online");
    assert.equal(ownershipRecordCount(), onlineOwnership + 1);
    // Fire a write whose replica upload cannot land: the output gate holds
    // its ack, so it is abandoned unacknowledged. The restart re-acquires
    // the next epoch from the bucket, so the unacked write is legitimately
    // discarded — RPO=0 covers acknowledged writes.
    bucket.faults.failReplicaWrites = true;
    fetch(
      `http://127.0.0.1:${onlinePort}/counter?name=${encodeURIComponent("managed-online")}`,
      { signal: AbortSignal.timeout(1_500) },
    ).then((response) => response.body?.cancel()).catch(() => {});
    await new Promise((resolve) => setTimeout(resolve, 500));
    online.kill("SIGKILL");
    await online.status;
    bucket.faults.failReplicaWrites = false;
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    const onlineLogText = await onlineLogs;
    assert.match(
      onlineLogText,
      /managed_state="connected"/,
      `managed-online mode must report its stable connected state:\n${onlineLogText}`,
    );
    const onlineRestartPort = onlinePort;
    const onlineRestart = new Deno.Command(binary, {
      args: [
        "--control-plane",
        "--listen",
        `127.0.0.1:${onlineRestartPort}`,
        "--internal-listen",
        `127.0.0.1:${onlineInternalPort}`,
      ],
      env: {
        ...commonEnvironment,
        CELLD_CONFIG_DIR: onlineConfig,
        TMPDIR: onlineRuntime,
        CELLD_NODE: "parity-managed-online-after-crash",
        RUST_LOG: "info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const onlineRestartLogs = Promise.all([
      new Response(onlineRestart.stdout).text(),
      new Response(onlineRestart.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(onlineRestart);
    await waitForBody(onlineRestartPort, expectedBody);
    await assertCounterValue(onlineRestartPort, "managed-online", "3");
    await assertAlarmValue(onlineRestartPort, "managed-online", "1");
    await assertWebSocketEcho(onlineRestartPort, "managed-online");
    assert.equal(ownershipRecordCount(), onlineOwnership + 1);
    const activityDeadline = Date.now() + 5_000;
    while (
      !onlinePresenceMessages.some((message) =>
        Number(
          (message.activity as Record<string, unknown> | undefined)?.acquired,
        ) >= 1
      ) &&
      Date.now() < activityDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const activity = onlinePresenceMessages.find((message) =>
      Number(
        (message.activity as Record<string, unknown> | undefined)?.acquired,
      ) >= 1
    )?.activity as Record<string, unknown> | undefined;
    assert.deepEqual(activity, {
      acquired: 1,
      proxied: 0,
      expired_owner_leases: 0,
      restored: 0,
      advanced_epochs: 0,
      handed_off: 0,
      handoff_failed: 0,
    });
    const presenceDeadline = Date.now() + 5_000;
    while (
      onlinePresenceConnections === 0 &&
      Date.now() < presenceDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.ok(
      onlinePresenceConnections > 0,
      `managed-online mode must establish its advisory presence connection; requests=${
        JSON.stringify(onlineRequests)
      }`,
    );
    const onlineNode = "parity-managed-online-after-crash";
    const onlineNodeKey = `nodes/${onlineNode}.json`;
    const onlineNodeRecord = bucket.readText(onlineNodeKey);
    assert.ok(onlineNodeRecord, "managed restart must publish its authoritative lease");
    assert.equal(
      JSON.parse(onlineNodeRecord).addr,
      `127.0.0.1:${onlineInternalPort}`,
    );
    const shadowDeadline = Date.now() + 5_000;
    while (
      !onlinePresenceMessages.some((message) =>
        (message.lease_shadow as Record<string, unknown> | undefined)
            ?.bucket_status === "live" &&
        (message.lease_shadow as Record<string, unknown> | undefined)
            ?.node === onlineNode
      ) &&
      Date.now() < shadowDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const shadow = onlinePresenceMessages.find((message) =>
      (message.lease_shadow as Record<string, unknown> | undefined)
          ?.bucket_status === "live" &&
      (message.lease_shadow as Record<string, unknown> | undefined)
          ?.node === onlineNode
    )?.lease_shadow as Record<string, unknown> | undefined;
    assert.ok(shadow, "shadow mode must independently read the bucket node lease");
    assert.equal(shadow.node, onlineNode);
    assert.equal(shadow.advertise, `127.0.0.1:${onlineInternalPort}`);
    assert.ok(Number(shadow.expires_ms) > Number(shadow.checked_at_ms));
    // Count only what diagnose could be responsible for. The node under test
    // keeps its own agent loop running against this control plane, and that
    // loop retries on a two-second backoff, so a poll lands inside almost any
    // window. `celld diagnose` reads the installation record off disk and
    // never calls the control plane at all, so attributing an agent retry to
    // it measures the node's schedule rather than diagnose's behaviour.
    const controlRequests = () =>
      onlineRequests.filter((request) => !request.pathname.endsWith("/api/agent/commands/next"))
        .length;
    const controlRequestsBeforeDiagnostic = controlRequests();
    const diagnosed = await new Deno.Command(binary, {
      args: [
        "diagnose",
        "--control-plane",
        "--listen",
        "127.0.0.1:0",
        "--peer",
        onlineNode,
      ],
      env: {
        CELLD_CONFIG_DIR: onlineConfig,
        TMPDIR: onlineDiagnosticRuntime,
        AWS_ACCESS_KEY_ID: "standard-chain-access",
        AWS_SECRET_ACCESS_KEY: "standard-chain-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        RUST_LOG: "error",
      },
      stdout: "piped",
      stderr: "piped",
    }).output();
    const diagnosticOutput = [
      new TextDecoder().decode(diagnosed.stdout),
      new TextDecoder().decode(diagnosed.stderr),
    ].join("\n");
    assert.equal(diagnosed.success, true, diagnosticOutput);
    assert.match(
      diagnosticOutput,
      new RegExp(
        `ok peer ${onlineNode} at 127\\.0\\.0\\.1:${onlineInternalPort} \\(signed direct probe\\)`,
      ),
    );
    assert.equal(
      controlRequests(),
      controlRequestsBeforeDiagnostic,
      "managed diagnostics must use the cached installation and stay off CMCP",
    );

    const onlineLeaseWrites = () =>
      bucket.requests.filter((request) =>
        request.method === "PUT" &&
        request.pathname.includes(`/nodes/${onlineNode}.json`)
      ).length;
    const controlRequestsBeforeOutage = onlineRequests.length;
    const leaseWritesBeforeOutage = onlineLeaseWrites();
    onlineControlAvailable = false;
    for (const socket of onlinePresenceSockets) {
      socket.close(1012, "injected control-plane outage");
    }
    const reconnectDeadline = Date.now() + 5_000;
    while (
      onlineRequests.length === controlRequestsBeforeOutage &&
      Date.now() < reconnectDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.ok(
      onlineRequests.length > controlRequestsBeforeOutage,
      "a connected node must notice and retry after the advisory channel disappears",
    );
    await assertCounterValue(onlineRestartPort, "managed-online", "4");
    await assertAlarmFires(onlineRestartPort, "managed-online");
    await assertWebSocketEcho(onlineRestartPort, "managed-online");
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    assert.ok(
      onlineLeaseWrites() > leaseWritesBeforeOutage,
      "CMCP loss must not stop authoritative bucket-lease renewal",
    );

    await new Promise((resolve) => setTimeout(resolve, 1_200));
    onlineRestart.kill("SIGKILL");
    await onlineRestart.status;
    const onlineRestartLogText = await onlineRestartLogs;
    assert.match(
      onlineRestartLogText,
      /managed_state="connected"/,
      `managed-online restart must reconnect:\n${onlineRestartLogText}`,
    );
    assert.match(
      onlineRestartLogText,
      /managed_state="control_plane_unavailable"/,
      `live CMCP loss must be visible without stopping the runtime:\n${onlineRestartLogText}`,
    );
    assert.match(
      onlineRestartLogText,
      /restored remote replica/,
    );
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    onlineControlAvailable = true;
    const onlineRemotePort = onlinePort;
    const onlineRemote = new Deno.Command(binary, {
      args: [
        "--control-plane",
        "--listen",
        `127.0.0.1:${onlineRemotePort}`,
        "--internal-listen",
        `127.0.0.1:${onlineInternalPort}`,
      ],
      env: {
        ...commonEnvironment,
        CELLD_CONFIG_DIR: onlineConfig,
        TMPDIR: onlineRemoteRuntime,
        CELLD_NODE: "parity-managed-online-after-host-loss",
        RUST_LOG: "info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const onlineRemoteLogs = Promise.all([
      new Response(onlineRemote.stdout).text(),
      new Response(onlineRemote.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(onlineRemote);
    await waitForBody(onlineRemotePort, expectedBody);
    await assertCounterValue(onlineRemotePort, "managed-online", "5");
    await assertAlarmValue(onlineRemotePort, "managed-online", "1");
    await assertWebSocketEcho(onlineRemotePort, "managed-online");
    assert.equal(ownershipRecordCount(), onlineOwnership + 1);
    onlineRemote.kill("SIGTERM");
    await onlineRemote.status;
    const onlineRemoteLogText = await onlineRemoteLogs;
    assert.match(onlineRemoteLogText, /managed_state="connected"/);
    assert.match(onlineRemoteLogText, /restored remote replica/);
    assert.doesNotMatch(onlineRemoteLogText, /restored local crash epoch/);

    const offlinePort = availableLoopbackPort();
    const offline = new Deno.Command(binary, {
      args: ["--control-plane", "--listen", `127.0.0.1:${offlinePort}`],
      env: {
        ...commonEnvironment,
        CELLD_CONFIG_DIR: offlineConfig,
        TMPDIR: offlineRuntime,
        CELLD_NODE: "parity-managed-offline-before-crash",
        RUST_LOG: "info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const offlineLogs = Promise.all([
      new Response(offline.stdout).text(),
      new Response(offline.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(offline);
    await waitForBody(offlinePort, expectedBody);
    const offlineOwnership = ownershipRecordCount();
    await assertCounterSequence(offlinePort, "managed-offline");
    await assertAlarmFires(offlinePort, "managed-offline");
    await assertWebSocketEcho(offlinePort, "managed-offline");
    assert.equal(ownershipRecordCount(), offlineOwnership + 1);
    // Fire a write whose replica upload cannot land: the output gate holds
    // its ack, so it is abandoned unacknowledged. The restart re-acquires
    // the next epoch from the bucket, so the unacked write is legitimately
    // discarded — RPO=0 covers acknowledged writes.
    bucket.faults.failReplicaWrites = true;
    fetch(
      `http://127.0.0.1:${offlinePort}/counter?name=${encodeURIComponent("managed-offline")}`,
      { signal: AbortSignal.timeout(1_500) },
    ).then((response) => response.body?.cancel()).catch(() => {});
    await new Promise((resolve) => setTimeout(resolve, 500));
    offline.kill("SIGKILL");
    await offline.status;
    bucket.faults.failReplicaWrites = false;
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    const offlineLogText = await offlineLogs;
    assert.match(
      offlineLogText,
      /managed_state="control_plane_unavailable"/,
      `managed-offline mode must report outage without claiming a fleet outage:\n${offlineLogText}`,
    );
    const offlineRestartPort = offlinePort;
    const offlineRestart = new Deno.Command(binary, {
      args: ["--control-plane", "--listen", `127.0.0.1:${offlineRestartPort}`],
      env: {
        ...commonEnvironment,
        CELLD_CONFIG_DIR: offlineConfig,
        TMPDIR: offlineRuntime,
        CELLD_NODE: "parity-managed-offline-after-crash",
        RUST_LOG: "info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const offlineRestartLogs = Promise.all([
      new Response(offlineRestart.stdout).text(),
      new Response(offlineRestart.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(offlineRestart);
    await waitForBody(offlineRestartPort, expectedBody);
    try {
      await assertCounterValue(offlineRestartPort, "managed-offline", "3");
      await assertAlarmValue(offlineRestartPort, "managed-offline", "1");
      await assertWebSocketEcho(offlineRestartPort, "managed-offline");
    } catch (cause) {
      const status = await Promise.race([
        offlineRestart.status,
        new Promise<null>((resolve) => setTimeout(() => resolve(null), 1_000)),
      ]);
      if (status !== null) {
        throw new Error(
          `managed-offline restart exited with code ${status.code} after readiness:\n${await offlineRestartLogs}`,
          { cause },
        );
      }
      throw new Error("managed-offline restart stopped accepting requests after readiness", {
        cause,
      });
    }
    assert.equal(ownershipRecordCount(), offlineOwnership + 1);
    assert.ok(
      offlineRequests.length > 0,
      "managed-offline mode must attempt but not depend on CMCP",
    );
    assert.ok(
      onlineRequests.some((request) => request.pathname === "/api/agent/presence"),
      "managed-online mode must exercise the advisory channel",
    );
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    offlineRestart.kill("SIGKILL");
    await offlineRestart.status;
    const offlineRestartLogText = await offlineRestartLogs;
    assert.match(
      offlineRestartLogText,
      /managed_state="control_plane_unavailable"/,
      `managed-offline restart must remain independent of CMCP:\n${offlineRestartLogText}`,
    );
    assert.match(
      offlineRestartLogText,
      /restored remote replica/,
    );
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    const offlineRemotePort = offlinePort;
    const offlineRemote = new Deno.Command(binary, {
      args: ["--control-plane", "--listen", `127.0.0.1:${offlineRemotePort}`],
      env: {
        ...commonEnvironment,
        CELLD_CONFIG_DIR: offlineConfig,
        TMPDIR: offlineRemoteRuntime,
        CELLD_NODE: "parity-managed-offline-after-host-loss",
        RUST_LOG: "info",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const offlineRemoteLogs = Promise.all([
      new Response(offlineRemote.stdout).text(),
      new Response(offlineRemote.stderr).text(),
    ]).then((parts) => parts.join("\n"));
    children.push(offlineRemote);
    await waitForBody(offlineRemotePort, expectedBody);
    await assertCounterValue(offlineRemotePort, "managed-offline", "4");
    await assertAlarmValue(offlineRemotePort, "managed-offline", "1");
    await assertWebSocketEcho(offlineRemotePort, "managed-offline");
    assert.equal(ownershipRecordCount(), offlineOwnership + 1);
    offlineRemote.kill("SIGTERM");
    await offlineRemote.status;
    const offlineRemoteLogText = await offlineRemoteLogs;
    assert.match(offlineRemoteLogText, /managed_state="control_plane_unavailable"/);
    assert.match(offlineRemoteLogText, /restored remote replica/);
    assert.doesNotMatch(offlineRemoteLogText, /restored local crash epoch/);

    const accessKeys = bucket.accessKeys();
    assert.ok(
      accessKeys.includes("standalone-access"),
      "the standalone path must use its local credential chain",
    );
    if (storageOrigin === "managed_r2") {
      assert.ok(
        accessKeys.includes("managed-access"),
        "managed R2 must use its delivered installation credential",
      );
      assert.equal(
        accessKeys.includes("standard-chain-access"),
        false,
        "managed R2 must not fall back to the local standard credential chain",
      );
    } else {
      assert.ok(
        accessKeys.includes("standard-chain-access"),
        "managed + BYO must use the local standard credential chain",
      );
      assert.equal(
        accessKeys.includes("managed-access"),
        false,
        "managed + BYO must not invent a CMCP storage credential",
      );
    }
  } finally {
    await stop(
      children,
      [offlineControl, onlineControl, bucket.server],
      [
        standaloneRuntime,
        standaloneRemoteRuntime,
        onlineConfig,
        onlineRuntime,
        onlineRemoteRuntime,
        onlineDiagnosticRuntime,
        offlineConfig,
        offlineRuntime,
        offlineRemoteRuntime,
      ],
    );
  }
}
