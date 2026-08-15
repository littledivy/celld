// Enrollment and credential suites, extracted verbatim from
// runtime_modes.ts: first enrollment, expired claims, a second machine,
// BYO cold start, and the credential CLI. The harness lives in
// modes_shared.ts.
import assert from "node:assert/strict";
import {
  availableLoopbackPort,
  binary,
  localServer,
  managedBucket,
  origin,
  type RecordedRequest,
  stop,
  waitForBody,
  waitForExit,
} from "./modes_shared.ts";

export async function credentialLifecycleCommands(): Promise<void> {
  const requests: Array<{
    pathname: string;
    authorization: string | null;
    body: Record<string, unknown>;
  }> = [];
  const control = localServer(async (request) => {
    const pathname = new URL(request.url).pathname;
    const authorization = request.headers.get("Authorization");
    const body = await request.json().catch(() => ({})) as Record<string, unknown>;
    requests.push({ pathname, authorization, body });
    if (pathname === "/api/agent/credentials/next") {
      if (authorization === "Bearer revoked-control-token") {
        return Response.json({ error: "unauthorized" }, { status: 401 });
      }
      assert.equal(authorization, "Bearer old-control-token");
      return Response.json({
        status: "rotation_pending",
        credential_handoff_id: "rotate_process_integration_v2",
        credential_version: 2,
        instance_token: "new-control-token",
        bucket: "managed-test",
        endpoint: "http://127.0.0.1:9000",
        region: "auto",
        access_key_id: "new-access-key",
        secret_access_key: "new-storage-secret",
      });
    }
    if (pathname === "/api/agent/credentials/ack") {
      assert.equal(authorization, "Bearer new-control-token");
      assert.deepEqual(body, {
        handoff_id: "rotate_process_integration_v2",
      });
      return Response.json({ ok: true });
    }
    if (pathname === "/api/agent/credentials/revoke") {
      assert.equal(authorization, "Bearer new-control-token");
      assert.deepEqual(body, {
        installation_id: "inst_process_lifecycle",
      });
      return Response.json({ ok: true });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });
  const configDirectory = await Deno.makeTempDir({ prefix: "cells-credential-lifecycle-" });
  const revokedDirectory = await Deno.makeTempDir({ prefix: "cells-revoked-credential-" });
  const baseConfig = {
    version: 1,
    credential_version: 1,
    fleet_id: "fleet-process-integration",
    environment_id: "environment-process-integration",
    control_url: origin(control),
    environment: "prod",
    script_name: "hello",
    storage: {
      bucket: "managed-test",
      endpoint: "http://127.0.0.1:9000",
      region: "auto",
      access_key_id: "old-access-key",
      secret_access_key: "old-storage-secret",
    },
  };
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      ...baseConfig,
      installation_id: "inst_process_lifecycle",
      installation_token: "old-control-token",
    }),
  );
  await Deno.writeTextFile(
    `${revokedDirectory}/cloud.json`,
    JSON.stringify({
      ...baseConfig,
      installation_id: "inst_revoked_process",
      installation_token: "revoked-control-token",
    }),
  );

  try {
    const refreshed = await new Deno.Command(binary, {
      args: ["credentials", "refresh"],
      env: {
        CELLD_CONFIG_DIR: configDirectory,
        RUST_LOG: "error",
      },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(
      refreshed.success,
      true,
      new TextDecoder().decode(refreshed.stderr),
    );
    const config = JSON.parse(
      await Deno.readTextFile(`${configDirectory}/cloud.json`),
    );
    assert.equal(config.credential_version, 2);
    assert.equal(config.installation_token, "new-control-token");
    assert.equal(config.storage.access_key_id, "new-access-key");
    assert.equal(config.storage.secret_access_key, "new-storage-secret");
    assert.equal(config.credential_handoff_id, null);
    assert.equal(config.previous_credential, null);

    const disconnected = await new Deno.Command(binary, {
      args: ["disconnect", "--yes"],
      env: {
        CELLD_CONFIG_DIR: configDirectory,
        RUST_LOG: "error",
      },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(
      disconnected.success,
      true,
      new TextDecoder().decode(disconnected.stderr),
    );
    await assert.rejects(
      Deno.stat(`${configDirectory}/cloud.json`),
      Deno.errors.NotFound,
    );
    const archives = [];
    for await (const entry of Deno.readDir(configDirectory)) {
      if (entry.name.startsWith("cloud.json.disconnected-")) {
        archives.push(entry.name);
      }
    }
    assert.equal(archives.length, 1);

    const revoked = await new Deno.Command(binary, {
      args: ["credentials", "refresh"],
      env: {
        CELLD_CONFIG_DIR: revokedDirectory,
        RUST_LOG: "error",
      },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert.equal(revoked.success, false);
    assert.match(
      new TextDecoder().decode(revoked.stderr),
      /installation credential is revoked/,
    );
    assert.equal(
      JSON.parse(await Deno.readTextFile(`${revokedDirectory}/cloud.json`))
        .installation_token,
      "revoked-control-token",
      "a rejected refresh must not destroy the local recovery record",
    );

    assert.deepEqual(
      requests.map((request) => request.pathname),
      [
        "/api/agent/credentials/next",
        "/api/agent/credentials/ack",
        "/api/agent/credentials/revoke",
        "/api/agent/credentials/next",
      ],
    );
  } finally {
    await stop([], [control], [configDirectory, revokedDirectory]);
  }
}

export async function freshEnrollmentAndExpiredClaims(): Promise<void> {
  const connectedRequests: Array<{
    pathname: string;
    body: Record<string, unknown>;
  }> = [];
  let connectedPolls = 0;
  const connectedControl = localServer(async (request) => {
    const pathname = new URL(request.url).pathname;
    const body = await request.json().catch(() => ({})) as Record<string, unknown>;
    connectedRequests.push({ pathname, body });
    if (pathname === "/api/instances/claims") {
      assert.equal(body.environment, "prod");
      assert.equal(typeof body.instance_id, "string");
      assert.ok(String(body.instance_id).length > 10);
      return Response.json({
        device_code: "fresh-device-code",
        verification_uri_complete: "https://celld.dev/control/auth/fresh",
        expires_in: 10,
        interval: 1,
      });
    }
    if (pathname === "/api/instances/claims/token") {
      assert.deepEqual(body, { device_code: "fresh-device-code" });
      connectedPolls++;
      if (connectedPolls === 1) {
        return Response.json({ status: "pending", interval: 1 });
      }
      return Response.json({
        status: "connected",
        credential_handoff_id: "fresh-handoff",
        credential_version: 1,
        instance_token: "fresh-control-token",
        fleet_id: "fleet-fresh",
        environment_id: "environment-fresh",
        bucket: "managed-test",
        endpoint: "http://127.0.0.1:9000",
        region: "auto",
        access_key_id: "fresh-access-key",
        secret_access_key: "fresh-storage-secret",
        session_token: "fresh-session-token",
        script_name: "hello",
      });
    }
    if (pathname === "/api/agent/credentials/ack") {
      assert.equal(
        request.headers.get("Authorization"),
        "Bearer fresh-control-token",
      );
      assert.deepEqual(body, { handoff_id: "fresh-handoff" });
      return Response.json({ ok: true });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });

  const expiredRequests: string[] = [];
  const expiredControl = localServer(async (request) => {
    const pathname = new URL(request.url).pathname;
    expiredRequests.push(pathname);
    if (pathname === "/api/instances/claims") {
      return Response.json({
        device_code: "expired-device-code",
        verification_uri_complete: "https://celld.dev/control/auth/expired",
        expires_in: 5,
        interval: 1,
      });
    }
    if (pathname === "/api/instances/claims/token") {
      assert.deepEqual(await request.json(), {
        device_code: "expired-device-code",
      });
      return Response.json({ error: "expired" }, { status: 410 });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });

  const connectedDirectory = await Deno.makeTempDir({ prefix: "cells-fresh-enrollment-" });
  const expiredDirectory = await Deno.makeTempDir({ prefix: "cells-expired-enrollment-" });
  const connect = (directory: string, controlUrl: string) =>
    new Deno.Command(binary, {
      args: [
        "connect",
        "--control-url",
        controlUrl,
        "--env",
        "prod",
      ],
      env: {
        CELLD_CONFIG_DIR: directory,
        RUST_LOG: "error",
      },
      stdout: "piped",
      stderr: "piped",
    }).output();

  try {
    const connected = await connect(connectedDirectory, origin(connectedControl));
    const connectedOutput = [
      new TextDecoder().decode(connected.stdout),
      new TextDecoder().decode(connected.stderr),
    ].join("\n");
    assert.equal(connected.success, true, connectedOutput);
    assert.match(connectedOutput, /https:\/\/celld\.dev\/control\/auth\/fresh/);
    assert.match(connectedOutput, /Connected to the Managed Control Plane/);
    assert.deepEqual(
      connectedRequests.map((request) => request.pathname),
      [
        "/api/instances/claims",
        "/api/instances/claims/token",
        "/api/instances/claims/token",
        "/api/agent/credentials/ack",
      ],
    );
    const saved = JSON.parse(
      await Deno.readTextFile(`${connectedDirectory}/cloud.json`),
    );
    assert.equal(saved.installation_token, "fresh-control-token");
    assert.equal(saved.credential_version, 1);
    assert.equal(saved.fleet_id, "fleet-fresh");
    assert.equal(saved.environment_id, "environment-fresh");
    assert.equal("script_name" in saved, false);
    assert.equal(saved.storage.bucket, "managed-test");
    assert.equal(saved.storage.access_key_id, "fresh-access-key");
    assert.equal(saved.storage.secret_access_key, "fresh-storage-secret");
    assert.equal(saved.storage.session_token, "fresh-session-token");
    assert.equal(saved.credential_handoff_id, null);
    assert.equal(saved.pending_claim, null);

    const requestCount = connectedRequests.length;
    const repeated = await connect(connectedDirectory, origin(connectedControl));
    assert.equal(
      repeated.success,
      true,
      new TextDecoder().decode(repeated.stderr),
    );
    assert.equal(
      connectedRequests.length,
      requestCount,
      "an enrolled installation must not create or poll another claim",
    );

    const expired = await connect(expiredDirectory, origin(expiredControl));
    const expiredOutput = [
      new TextDecoder().decode(expired.stdout),
      new TextDecoder().decode(expired.stderr),
    ].join("\n");
    assert.equal(expired.success, false);
    assert.match(expiredOutput, /activation link expired/);
    assert.deepEqual(expiredRequests, [
      "/api/instances/claims",
      "/api/instances/claims/token",
    ]);
    const expiredConfig = JSON.parse(
      await Deno.readTextFile(`${expiredDirectory}/cloud.json`),
    );
    assert.equal(expiredConfig.installation_token, null);
    assert.equal(expiredConfig.storage, null);
    assert.equal(
      expiredConfig.pending_claim.verification_uri_complete,
      "https://celld.dev/control/auth/expired",
    );
  } finally {
    await stop(
      [],
      [connectedControl, expiredControl],
      [connectedDirectory, expiredDirectory],
    );
  }
}

export async function byoEnrollmentColdStartsWithoutControlPlane(): Promise<void> {
  const expectedBody = `cmcp-byo-${crypto.randomUUID()}`;
  const bucket = managedBucket(`export default {
    fetch() { return new Response(${JSON.stringify(expectedBody)}); }
  };`);
  const bucketEndpoint = origin(bucket.server);
  const configDirectory = await Deno.makeTempDir({ prefix: "cells-byo-enrollment-" });
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "cells-byo-runtime-" });
  const requests: Array<{ pathname: string; body: Record<string, unknown> }> = [];
  const control = localServer(async (request) => {
    const pathname = new URL(request.url).pathname;
    const body = await request.json().catch(() => ({})) as Record<string, unknown>;
    requests.push({ pathname, body });
    if (pathname === "/api/instances/claims") {
      assert.deepEqual(
        {
          storage_origin: body.storage_origin,
          bucket: body.bucket,
          endpoint: body.endpoint,
          region: body.region,
          access_key_id: body.access_key_id,
          secret_access_key: body.secret_access_key,
          session_token: body.session_token,
        },
        {
          storage_origin: "byo",
          bucket: "managed-test",
          endpoint: bucketEndpoint,
          region: "auto",
          access_key_id: undefined,
          secret_access_key: undefined,
          session_token: undefined,
        },
      );
      return Response.json({
        device_code: "byo-device-code",
        verification_uri_complete: "https://celld.dev/control/auth/byo",
        expires_in: 10,
        interval: 1,
      });
    }
    if (pathname === "/api/instances/claims/token") {
      assert.deepEqual(body, { device_code: "byo-device-code" });
      return Response.json({
        status: "connected",
        storage_origin: "byo",
        credential_version: 1,
        instance_token: "byo-control-token",
        fleet_id: "fleet-byo",
        environment_id: "environment-byo",
        bucket: "managed-test",
        endpoint: bucketEndpoint,
        region: "auto",
        script_name: "hello",
      });
    }
    return Response.json({ error: "control_unavailable" }, { status: 503 });
  });
  const port = availableLoopbackPort();
  const commonEnvironment = {
    CELLD_CONFIG_DIR: configDirectory,
    TMPDIR: runtimeDirectory,
    CELLD_CONTROL_URL: origin(control),
    CELLD_TTL_MS: "1000",
    // Bucket posture pinned: this suite asserts pre-fleet-default
    // semantics (idle I/O counts, ack-time C1 reads).
    CELLD_DURABILITY: "bucket",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    AWS_ACCESS_KEY_ID: "byo-access-key",
    AWS_SECRET_ACCESS_KEY: "byo-storage-secret",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  let child: Deno.ChildProcess | null = null;
  try {
    child = new Deno.Command(binary, {
      args: [
        "--control-plane",
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        bucketEndpoint,
        "--region",
        "auto",
        "--listen",
        `127.0.0.1:${port}`,
      ],
      env: {
        ...commonEnvironment,
        CELLD_NODE: "cmcp-byo-enrollment",
      },
      stdout: "null",
      stderr: "piped",
    }).spawn();
    await waitForBody(port, expectedBody);
    child.kill("SIGTERM");
    await child.status;
    child = null;

    const savedText = await Deno.readTextFile(`${configDirectory}/cloud.json`);
    const saved = JSON.parse(savedText);
    assert.equal(saved.installation_token, "byo-control-token");
    assert.equal(saved.storage, null);
    assert.deepEqual(saved.byo_storage, {
      bucket: "managed-test",
      endpoint: bucketEndpoint,
      region: "auto",
    });
    assert.doesNotMatch(savedText, /byo-access-key|byo-storage-secret/);
    assert.equal(
      requests.some((request) => request.pathname === "/api/agent/credentials/ack"),
      false,
    );

    await control.shutdown();
    const enrollmentRequests = requests.filter((request) =>
      request.pathname.startsWith("/api/instances/claims")
    ).length;
    child = new Deno.Command(binary, {
      args: [
        "--control-plane",
        "--listen",
        `127.0.0.1:${port}`,
      ],
      env: {
        ...commonEnvironment,
        CELLD_NODE: "cmcp-byo-offline-restart",
      },
      stdout: "null",
      stderr: "piped",
    }).spawn();
    await waitForBody(port, expectedBody);
    assert.equal(
      requests.filter((request) => request.pathname.startsWith("/api/instances/claims")).length,
      enrollmentRequests,
      "cached CMCP+BYO restart must not require a new claim",
    );
  } finally {
    await stop(
      child ? [child] : [],
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

export async function simultaneousFirstEnrollment(): Promise<void> {
  const requests: Array<{
    pathname: string;
    body: Record<string, unknown>;
  }> = [];
  let polls = 0;
  const control = localServer(async (request) => {
    const pathname = new URL(request.url).pathname;
    const body = await request.json().catch(() => ({})) as Record<string, unknown>;
    requests.push({ pathname, body });
    if (pathname === "/api/instances/claims") {
      assert.equal(body.environment, "prod");
      return Response.json({
        device_code: "shared-device-code",
        verification_uri_complete: "https://celld.dev/control/auth/shared",
        expires_in: 10,
        interval: 1,
      });
    }
    if (pathname === "/api/instances/claims/token") {
      assert.deepEqual(body, { device_code: "shared-device-code" });
      polls++;
      if (polls === 1) {
        return Response.json({ status: "pending", interval: 1 });
      }
      return Response.json({
        status: "connected",
        credential_handoff_id: "shared-handoff",
        credential_version: 1,
        instance_token: "shared-control-token",
        fleet_id: "fleet-shared",
        environment_id: "environment-shared",
        bucket: "managed-test",
        endpoint: "http://127.0.0.1:9000",
        region: "auto",
        access_key_id: "shared-access-key",
        secret_access_key: "shared-storage-secret",
        session_token: null,
        script_name: "hello",
      });
    }
    if (pathname === "/api/agent/credentials/ack") {
      assert.equal(
        request.headers.get("Authorization"),
        "Bearer shared-control-token",
      );
      assert.deepEqual(body, { handoff_id: "shared-handoff" });
      return Response.json({ ok: true });
    }
    return Response.json({ error: "not_found" }, { status: 404 });
  });
  const configDirectory = await Deno.makeTempDir({
    prefix: "cells-shared-enrollment-",
  });
  const connect = () =>
    new Deno.Command(binary, {
      args: [
        "connect",
        "--control-url",
        origin(control),
        "--env",
        "prod",
      ],
      env: {
        CELLD_CONFIG_DIR: configDirectory,
        RUST_LOG: "error",
      },
      stdout: "piped",
      stderr: "piped",
    }).output();

  try {
    const [first, second] = await Promise.all([connect(), connect()]);
    const outputs = [first, second].map((result) =>
      [
        new TextDecoder().decode(result.stdout),
        new TextDecoder().decode(result.stderr),
      ].join("\n")
    );
    assert.equal(first.success, true, outputs[0]);
    assert.equal(second.success, true, outputs[1]);
    for (const output of outputs) {
      assert.match(
        output,
        /https:\/\/celld\.dev\/control\/auth\/shared/,
        "every simultaneous waiter must display the same approval URL",
      );
    }
    assert.deepEqual(
      requests.map((request) => request.pathname),
      [
        "/api/instances/claims",
        "/api/instances/claims/token",
        "/api/instances/claims/token",
        "/api/agent/credentials/ack",
      ],
      "two first-start processes must create and consume exactly one claim",
    );
    assert.equal(
      requests.filter((request) => request.pathname === "/api/instances/claims").length,
      1,
    );

    const saved = JSON.parse(
      await Deno.readTextFile(`${configDirectory}/cloud.json`),
    );
    assert.equal(saved.installation_token, "shared-control-token");
    assert.equal(saved.fleet_id, "fleet-shared");
    assert.equal(saved.environment_id, "environment-shared");
    assert.equal(saved.storage.access_key_id, "shared-access-key");
    assert.equal(saved.storage.secret_access_key, "shared-storage-secret");
    assert.equal(saved.credential_handoff_id, null);
    assert.equal(saved.pending_claim, null);
  } finally {
    await stop([], [control], [configDirectory]);
  }
}

export async function secondMachineEnrollment(): Promise<void> {
  interface MachineClaim {
    deviceCode: string;
    handoffId: string;
    controlToken: string;
    accessKeyId: string;
    storageSecret: string;
  }

  const claimsByInstallation = new Map<string, MachineClaim>();
  const claimsByDeviceCode = new Map<string, MachineClaim>();
  const requests: Array<{
    pathname: string;
    authorization: string | null;
    body: Record<string, unknown>;
  }> = [];
  const control = localServer(async (request) => {
    const pathname = new URL(request.url).pathname;
    const authorization = request.headers.get("Authorization");
    const body = await request.json().catch(() => ({})) as Record<string, unknown>;
    requests.push({ pathname, authorization, body });

    if (pathname === "/api/instances/claims") {
      const installationId = String(body.instance_id);
      assert.equal(body.environment, "prod");
      assert.equal(claimsByInstallation.has(installationId), false);
      const ordinal = claimsByInstallation.size + 1;
      const claim = {
        deviceCode: `machine-${ordinal}-device-code`,
        handoffId: `machine-${ordinal}-handoff`,
        controlToken: `machine-${ordinal}-control-token`,
        accessKeyId: `machine-${ordinal}-access-key`,
        storageSecret: `machine-${ordinal}-storage-secret`,
      };
      claimsByInstallation.set(installationId, claim);
      claimsByDeviceCode.set(claim.deviceCode, claim);
      return Response.json({
        device_code: claim.deviceCode,
        verification_uri_complete: `https://celld.dev/control/auth/machine-${ordinal}`,
        expires_in: 10,
        interval: 1,
      });
    }

    if (pathname === "/api/instances/claims/token") {
      const claim = claimsByDeviceCode.get(String(body.device_code));
      assert.ok(claim, "poll must use a device code issued to this machine");
      return Response.json({
        status: "connected",
        credential_handoff_id: claim.handoffId,
        credential_version: 1,
        instance_token: claim.controlToken,
        fleet_id: "fleet-two-machines",
        environment_id: "environment-two-machines",
        bucket: "managed-test",
        endpoint: "http://127.0.0.1:9000",
        region: "auto",
        access_key_id: claim.accessKeyId,
        secret_access_key: claim.storageSecret,
        session_token: null,
        script_name: "hello",
      });
    }

    if (pathname === "/api/agent/credentials/ack") {
      const claim = [...claimsByInstallation.values()].find((candidate) =>
        authorization === `Bearer ${candidate.controlToken}`
      );
      assert.ok(claim, "handoff acknowledgement must use the machine credential");
      assert.deepEqual(body, { handoff_id: claim.handoffId });
      return Response.json({ ok: true });
    }

    return Response.json({ error: "not_found" }, { status: 404 });
  });
  const directories = await Promise.all([
    Deno.makeTempDir({ prefix: "cells-machine-one-" }),
    Deno.makeTempDir({ prefix: "cells-machine-two-" }),
  ]);
  const connect = (directory: string) =>
    new Deno.Command(binary, {
      args: [
        "connect",
        "--control-url",
        origin(control),
        "--env",
        "prod",
      ],
      env: {
        CELLD_CONFIG_DIR: directory,
        RUST_LOG: "error",
      },
      stdout: "piped",
      stderr: "piped",
    }).output();

  try {
    const results = await Promise.all(directories.map(connect));
    for (const result of results) {
      assert.equal(
        result.success,
        true,
        new TextDecoder().decode(result.stderr),
      );
    }

    assert.equal(claimsByInstallation.size, 2);
    assert.equal(claimsByDeviceCode.size, 2);
    assert.equal(
      requests.filter((request) => request.pathname === "/api/instances/claims").length,
      2,
    );
    assert.equal(
      requests.filter((request) => request.pathname === "/api/instances/claims/token").length,
      2,
    );
    assert.equal(
      requests.filter((request) => request.pathname === "/api/agent/credentials/ack").length,
      2,
    );

    const saved = await Promise.all(
      directories.map(async (directory) =>
        JSON.parse(await Deno.readTextFile(`${directory}/cloud.json`))
      ),
    );
    assert.notEqual(saved[0].installation_id, saved[1].installation_id);
    assert.equal(
      claimsByInstallation.has(saved[0].installation_id),
      true,
    );
    assert.equal(
      claimsByInstallation.has(saved[1].installation_id),
      true,
    );
    assert.equal(saved[0].fleet_id, "fleet-two-machines");
    assert.equal(saved[1].fleet_id, "fleet-two-machines");
    assert.equal(saved[0].environment_id, "environment-two-machines");
    assert.equal(saved[1].environment_id, "environment-two-machines");
    assert.notEqual(saved[0].installation_token, saved[1].installation_token);
    assert.notEqual(
      saved[0].storage.access_key_id,
      saved[1].storage.access_key_id,
    );
    assert.notEqual(
      saved[0].storage.secret_access_key,
      saved[1].storage.secret_access_key,
    );
  } finally {
    await stop([], [control], directories);
  }
}

export async function standaloneNeverContactsControlPlane(): Promise<void> {
  const controlRequests: RecordedRequest[] = [];
  const bucketRequests: RecordedRequest[] = [];
  const control = localServer((request) => {
    controlRequests.push({
      method: request.method,
      pathname: new URL(request.url).pathname,
    });
    return new Response(null, { status: 503 });
  });
  const bucket = localServer((request) => {
    bucketRequests.push({
      method: request.method,
      pathname: new URL(request.url).pathname,
    });
    return new Response(
      "<Error><Code>AccessDenied</Code><Message>test rejection</Message></Error>",
      {
        status: 403,
        headers: { "Content-Type": "application/xml" },
      },
    );
  });
  const configDirectory = await Deno.makeTempDir({ prefix: "cells-standalone-mode-" });
  const environment = {
    CELLD_CONFIG_DIR: configDirectory,
    CELLD_CONTROL_URL: origin(control),
    AWS_ACCESS_KEY_ID: "standalone-access",
    AWS_SECRET_ACCESS_KEY: "standalone-secret",
    AWS_REGION: "us-east-1",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  const bare = await new Deno.Command(binary, {
    env: environment,
    stdout: "piped",
    stderr: "piped",
  }).output();
  const bareOutput = new TextDecoder().decode(bare.stdout) +
    new TextDecoder().decode(bare.stderr);
  assert.equal(bare.success, true);
  assert.match(bareOutput, /celld --bucket s3:\/\/NAME/);
  assert.deepEqual(
    controlRequests,
    [],
    "bare startup must show standalone help without contacting the configured control origin",
  );

  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://standalone-test",
      "--endpoint",
      origin(bucket),
      "--listen",
      "127.0.0.1:0",
    ],
    env: environment,
    stdout: "null",
    stderr: "null",
  }).spawn();

  try {
    const status = await waitForExit(child, 10_000);
    assert.equal(status.success, false);
    assert.ok(bucketRequests.length > 0, "standalone startup must validate its bucket");
    assert.deepEqual(
      controlRequests,
      [],
      "standalone bucket startup must never contact the configured control origin",
    );
  } finally {
    await stop([child], [control, bucket], [configDirectory]);
  }
}
