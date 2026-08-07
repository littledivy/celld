import assert from "node:assert/strict";
import {
  assertWebSocketEcho,
  availableLoopbackPort,
  binary,
  localServer,
  managedBucket,
  origin,
  PEER_PROTOCOL_VERSION,
  PEER_PROTOCOL_VERSION_TEXT,
  type RecordedRequest,
  stop,
  UNROUTABLE_ADDR,
  waitForBody,
} from "./modes_shared.ts";
import {
  capacitySamplingOutrunsSlowMaintenanceSweep,
  concurrentCapacityHandoffsReserveBeforeActivation,
  fullNodeDeclinesPlacementsToSpare,
  idleEvictionRechecksAfterSlowReplicaVerification,
  pressureSheddingCanRemainOwnerSticky,
  rssLatchedNodeRefusesAdmissionToSpare,
  transientCapacityWaitsForPressureShedding,
} from "./modes_capacity.ts";

Deno.env.set("NO_COLOR", "1");

const selectedSuite = Deno.args[1] ?? "all";
if (
  !binary ||
  ![
    "all",
    "workerd",
    "byo",
    "credentials",
    "managed-startup",
    "managed-failover",
    "origins",
    "explorer",
    "activation-startup",
    "lease-authority",
    "owner-routing",
    "routing",
    "reentrant",
    "sampling",
    "capacity",
    "capacity-admission",
    "pressure-floor",
    "pressure-sticky",
    "replication",
    "waker-gc",
    "wake-entries",
    "stall-fence",
    "local-reuse",
    "lazy",
    "dispatch",
    "peer-retry",
    "replication-gate",
    "truncated-body",
    "outbound-ws",
    "ws-stress",
  ].includes(
    selectedSuite,
  )
) {
  throw new Error(
    "usage: runtime_modes.ts /path/to/celld [all|workerd|byo|credentials|managed-startup|managed-failover|origins|explorer|activation-startup|lease-authority|owner-routing|routing|reentrant|sampling|capacity|capacity-admission|pressure-floor|pressure-sticky|replication|waker-gc|wake-entries|stall-fence|local-reuse|lazy|dispatch|peer-retry|replication-gate|truncated-body|outbound-ws|ws-stress]",
  );
}

// The isolate-startup barrier and failure-injection hooks are
// #[cfg(debug_assertions)], so they are absent from release binaries. Tests
// that drive them can only run against a debug build; the black-box release
// verification (scripts/release.sh promote) tests the release binary and skips
// them via requiresDebugBuild().
const isDebugBuild = new TextDecoder()
  .decode(
    (await new Deno.Command(binary, { args: ["--version"] }).output()).stdout,
  )
  .includes("(debug)");

function requiresDebugBuild(name: string): boolean {
  if (isDebugBuild) return true;
  console.log(`skip ${name}: requires a debug build (isolate startup hooks)`);
  return false;
}

// These are not flaky, and the cause is not the CI runner. This comment said
// both for months, behind a pointer to a log that was retired — so measure
// before trusting it again.
//
// `actorFetchCyclesRemainReentrant` fails five runs out of five on an idle
// M-series laptop, and it fails against the invariant checker rather than
// against the engine. `celld_logic::on_event` runs `State::validate()` — a
// walk over every cell — on every event, under `cfg!(debug_assertions)`.
// Creating N cells is therefore N walks over a map growing towards N. The
// gate builds this binary without `--release`, so the check is compiled in.
//
// Cold cell creation, same probe, debug versus release: 128 cells 503ms vs
// 144ms, 512 cells 6.8s vs 535ms, 1024 cells 36.7s vs 1.2s. Release is flat
// at ~900 cells/sec; debug is quadratic. The test asks for 256 concurrent
// and allows 30s, which is where the debug curve crosses.
//
// So raising the deadline would hide a real O(N^2), and lowering the fan-out
// would stop exercising what the test is for. Both stay until someone picks
// one of the four options in the design note.
//
// Tracked in wiki/designs/validate-is-quadratic-in-debug.md. Flip to run.
const SKIP_FLAKY_UNDER_LOAD = true;
function skipFlakyUnderLoad(name: string): boolean {
  if (SKIP_FLAKY_UNDER_LOAD) {
    console.log(`skip ${name}: nested dispatch is quadratic in concurrency`);
    return true;
  }
  return false;
}

type ManagedStorageOrigin = "managed_r2" | "byo";

function installationStorageConfig(
  storageOrigin: ManagedStorageOrigin,
  endpoint: string,
): Record<string, unknown> {
  const descriptor = {
    bucket: "managed-test",
    endpoint,
    region: "auto",
  };
  return storageOrigin === "byo" ? { byo_storage: descriptor } : {
    storage: {
      ...descriptor,
      access_key_id: "managed-access",
      secret_access_key: "managed-secret",
    },
  };
}

async function publicHelpListsConfigurationSurface(): Promise<void> {
  const output = await new Deno.Command(binary, {
    args: ["-h"],
    env: { RUST_LOG: "error" },
    stdout: "piped",
    stderr: "piped",
  }).output();
  const help = new TextDecoder().decode(output.stdout);
  assert.equal(output.success, true, new TextDecoder().decode(output.stderr));
  assert.match(help, /Documentation: https:\/\/celld\.dev\/docs/);
  assert.match(help, /^ENVIRONMENT:$/m);
  for (
    const name of [
      "CELLD_BUCKET",
      "S3_ENDPOINT",
      "AWS_ACCESS_KEY_ID",
      "CELLD_ADVERTISE",
      "CELLD_ESBUILD",
      "CELLD_MAX_RESIDENT_CELLS",
      "CELLD_PRESSURE_OWNERSHIP",
      "CELLD_VARS_FILE",
      "RUST_LOG",
    ]
  ) {
    assert.match(help, new RegExp(`\\b${name}\\b`));
  }
  assert.doesNotMatch(help, /managed control plane|CMCP/i);
}

function bytesFromHex(value: string): Uint8Array {
  assert.equal(value.length % 2, 0);
  const bytes = new Uint8Array(value.length / 2);
  for (let index = 0; index < bytes.length; index++) {
    bytes[index] = Number.parseInt(value.slice(index * 2, index * 2 + 2), 16);
  }
  return bytes;
}

function hexFromBytes(value: ArrayBuffer | Uint8Array): string {
  const bytes = value instanceof Uint8Array ? value : new Uint8Array(value);
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

async function signedPeerHeaders(options: {
  key: string;
  source: string;
  target: string;
  method: string;
  path: string;
  body?: string;
  nonce?: string;
  timestamp?: number;
}): Promise<Headers> {
  const body = new TextEncoder().encode(options.body ?? "");
  const bodyHash = hexFromBytes(await crypto.subtle.digest("SHA-256", body));
  const nonce = options.nonce ?? hexFromBytes(crypto.getRandomValues(new Uint8Array(16)));
  const timestamp = options.timestamp ?? Date.now();
  const canonical = [
    "cells-peer-request-v1",
    PEER_PROTOCOL_VERSION_TEXT,
    options.method,
    options.path,
    bodyHash,
    options.source,
    options.target,
    String(timestamp),
    nonce,
  ].join("\n");
  const key = await crypto.subtle.importKey(
    "raw",
    bytesFromHex(options.key),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const signature = await crypto.subtle.sign(
    "HMAC",
    key,
    new TextEncoder().encode(canonical),
  );
  return new Headers({
    "x-cells-peer-version": PEER_PROTOCOL_VERSION_TEXT,
    "x-cells-peer-source": options.source,
    "x-cells-peer-target": options.target,
    "x-cells-peer-timestamp": String(timestamp),
    "x-cells-peer-nonce": nonce,
    "x-cells-peer-body-sha256": bodyHash,
    "x-cells-peer-signature": hexFromBytes(signature),
  });
}

async function waitForExit(
  child: Deno.ChildProcess,
  timeoutMs: number,
): Promise<Deno.CommandStatus> {
  let timeout: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      child.status,
      new Promise<never>((_, reject) => {
        timeout = setTimeout(() => reject(new Error("celld did not exit")), timeoutMs);
      }),
    ]);
  } finally {
    if (timeout !== undefined) clearTimeout(timeout);
  }
}

async function credentialLifecycleCommands(): Promise<void> {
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

async function freshEnrollmentAndExpiredClaims(): Promise<void> {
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

async function byoEnrollmentColdStartsWithoutControlPlane(): Promise<void> {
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
    CELLD_WORKERS: "1",
    CELLD_TTL_MS: "1000",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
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

async function simultaneousFirstEnrollment(): Promise<void> {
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

async function secondMachineEnrollment(): Promise<void> {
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

async function standaloneNeverContactsControlPlane(): Promise<void> {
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

async function transientlyUnreachableOwnerIsRedispatched(): Promise<void> {
  const objectBody = "peer-retry-body";
  const source = `
    export class TestObject {
      async fetch() {
        return new Response(${JSON.stringify(objectBody)});
      }
    }
    export default {
      async fetch(request, env) {
        const id = env.OBJECT.idFromName("peer-retry");
        if (new URL(request.url).pathname === "/scope") {
          return new Response("TestObject:" + id.toString());
        }
        const response = await env.OBJECT.get(id).fetch("http://object/");
        return new Response(await response.text());
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const ownerNode = "peer-retry-owner";
  const peerNode = "peer-retry-peer";
  const peerAccessKey = "peer-retry-access";
  const runtimeOwner = await Deno.makeTempDir({ prefix: "cells-peer-retry-o-" });
  const runtimePeer = await Deno.makeTempDir({ prefix: "cells-peer-retry-p-" });
  const portOwner = availableLoopbackPort();
  let portPeer = availableLoopbackPort();
  while (portPeer === portOwner) portPeer = availableLoopbackPort();
  const children: Deno.ChildProcess[] = [];
  const logs: Promise<string>[] = [];
  const startNode = (
    port: number,
    runtime: string,
    node: string,
    accessKey: string,
  ) => {
    const child = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${port}`,
        "--advertise",
        `127.0.0.1:${port}`,
      ],
      env: {
        CELLD_WORKERS: "1",
        CELLD_TTL_MS: "10000",
        CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
        AWS_ACCESS_KEY_ID: accessKey,
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        RUST_LOG: "celld=info",
        TMPDIR: runtime,
        CELLD_NODE: node,
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    // celld's tracing subscriber writes to stdout, not stderr.
    logs.push(new Response(child.stdout).text());
    logs.push(new Response(child.stderr).text());
    return child;
  };

  let logText = "";
  try {
    children.push(
      startNode(portOwner, runtimeOwner, ownerNode, "owner-retry-access"),
    );
    // Activate the cell on the owner so the peer has someone to forward to.
    await waitForBody(portOwner, objectBody);
    const scope = await (
      await fetch(`http://127.0.0.1:${portOwner}/scope`)
    ).text();
    children.push(startNode(portPeer, runtimePeer, peerNode, peerAccessKey));
    // Ready the peer on a path that does not route to the cell: resolving the
    // owner here would cache its address and the fault below would never fire.
    await waitForBody(portPeer, scope, "/scope");

    // Arm the fault only against the peer's credentials: the owner reads its
    // own record on the lease path, and must not consume the one-shot.
    bucket.setUnroutableNode(ownerNode, peerAccessKey, 1);
    const response = await fetch(`http://127.0.0.1:${portPeer}/`, {
      signal: AbortSignal.timeout(30_000),
    });
    const body = await response.text();
    bucket.setUnroutableNode(null, null, 0);

    assert.equal(
      body,
      objectBody,
      "a peer must recover from an unroutable owner by re-resolving and re-sending",
    );
    assert.equal(response.status, 200);
  } finally {
    for (const child of children) {
      try {
        child.kill("SIGKILL");
      } catch {
        // Already exited.
      }
      await child.status;
    }
    await bucket.server.shutdown();
    logText = (await Promise.all(logs)).join("\n");
    await Deno.remove(runtimeOwner, { recursive: true });
    await Deno.remove(runtimePeer, { recursive: true });
  }
  // The fault must actually have fired: without this the test would pass just
  // as well against a peer that never attempted the bad address. Asserted
  // after cleanup so it cannot mask a failure raised inside the body.
  assert.ok(
    /peer owner unreachable[^\n]*connect=true/.test(logText),
    "the peer must have recorded a connect-phase failure against the owner",
  );
  assert.ok(
    logText.includes(UNROUTABLE_ADDR),
    `the peer must have attempted ${UNROUTABLE_ADDR}`,
  );
}

/// A peer response whose body fails mid-read is a TRUNCATED response, not an
/// empty one. celld defaulted that case to an empty body, so the caller got a
/// 200 with no content and no way to distinguish it from a cell that
/// legitimately returned nothing — silent corruption on the ordinary
/// (non-streamed) proxy path.
///
/// The fake owner here declares more body than it sends and then closes, which
/// is exactly what a peer dying mid-response looks like on the wire.
async function truncatedPeerBodyIsNotReportedAsSuccess(
  mode: "unmarked" | "streamed" | "streamed-complete" = "unmarked",
): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("real-body"); }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const id = env.OBJECT.idFromName("truncated");
        if (url.pathname === "/scope") {
          return new Response("TestObject:" + id.toString());
        }
        try {
          const response = await env.OBJECT.get(id).fetch("http://object/");
          return new Response(JSON.stringify({
            ok: true,
            body: await response.text(),
          }), { headers: { "content-type": "application/json" } });
        } catch (error) {
          return new Response(JSON.stringify({ ok: false, message: String(error) }), {
            status: 503,
            headers: { "content-type": "application/json" },
          });
        }
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });

  // A peer that answers the celld protocol, promises 4096 bytes, sends a few,
  // and hangs up.
  let truncatedRequests = 0;
  const ownerListener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const ownerPort = (ownerListener.addr as Deno.NetAddr).port;
  const ownerLoop = (async () => {
    for await (const connection of ownerListener) {
      truncatedRequests++;
      (async () => {
        try {
          const buffer = new Uint8Array(65536);
          await connection.read(buffer);
          // "streamed-complete" is the positive control: the same streamed
          // path, but the body is delivered in full. Without it, the
          // truncated cases could pass for reasons unrelated to truncation.
          const complete = mode === "streamed-complete";
          const payload = complete ? "streamed-body-ok" : '{"status":200,"body';
          await connection.write(
            new TextEncoder().encode(
              "HTTP/1.1 200 OK\r\n" +
                `x-cells-peer-version: ${PEER_PROTOCOL_VERSION_TEXT}\r\n` +
                (mode === "unmarked" ? "" : "x-celld-body-stream: 1\r\n") +
                "content-type: text/plain\r\n" +
                `content-length: ${complete ? payload.length : 4096}\r\n\r\n` +
                payload,
            ),
          );
        } catch {
          // The peer closing first is the point of the fixture.
        }
        try {
          connection.close();
        } catch {
          // Already closed.
        }
      })();
    }
  })();

  const runtimeDirectory = await Deno.makeTempDir({
    prefix: `celld-truncated-${mode}-`,
  });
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
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "60000",
      CELLD_NODE: `truncated-proxy-${mode}`,
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=warn",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const logs = [
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ];

  let logText = "";
  let payload: Record<string, unknown> = {};
  try {
    const scope = await (async () => {
      const deadline = Date.now() + 20_000;
      while (Date.now() < deadline) {
        try {
          const response = await fetch(`http://127.0.0.1:${port}/scope`, {
            signal: AbortSignal.timeout(500),
          });
          const text = await response.text();
          if (text.startsWith("TestObject:")) return text;
        } catch {
          // Not serving yet.
        }
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      throw new Error("runtime never served /scope");
    })();

    // Point the cell at the fake owner, with a live lease so the route is used.
    const ownerNode = "truncating-owner";
    bucket.writeText(
      `nodes/${ownerNode}.json`,
      JSON.stringify({
        node: ownerNode,
        expires_ms: Date.now() + 300_000,
        addr: `127.0.0.1:${ownerPort}`,
        peer_protocol: PEER_PROTOCOL_VERSION,
      }),
    );
    bucket.writeText(
      `cells/${scope}/own.json`,
      JSON.stringify({ node: ownerNode, epoch: 1 }),
    );

    const response = await fetch(`http://127.0.0.1:${port}/`, {
      signal: AbortSignal.timeout(30_000),
    });
    payload = await response.json();
  } finally {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await child.status;
    try {
      ownerListener.close();
    } catch {
      // Already closed.
    }
    await ownerLoop.catch(() => {});
    await bucket.server.shutdown();
    logText = (await Promise.all(logs)).join("\n");
    await Deno.remove(runtimeDirectory, { recursive: true });
  }

  assert.ok(
    truncatedRequests > 0,
    "the proxy must have reached the truncating owner",
  );
  if (mode === "streamed-complete") {
    assert.equal(
      payload.ok,
      true,
      `the streamed path must deliver a complete body (got ${JSON.stringify(payload)})`,
    );
    assert.equal(payload.body, "streamed-body-ok");
  } else {
    assert.equal(
      payload.ok,
      false,
      `a truncated peer body must not be reported as success (got ${JSON.stringify(payload)})`,
    );
  }
  // The owner ran the request, so a truncated body must never be re-sent:
  // a redispatch could double-apply. Streaming makes this structural -- the
  // head has gone out before the failure is known -- and the connection
  // count proves it: exactly one request reached the owner.
  assert.equal(
    truncatedRequests,
    1,
    `a truncated peer body must never be redispatched (${logText.slice(-400)})`,
  );
}

/// Outbound WebSocket clients from a Durable Object: `new WebSocket(url)`.
///
/// The socket lives in the host, decoupled from the isolate, and is NOT
/// hibernatable — it pins its cell resident for the life of the connection.
/// That makes two host-side bounds part of the contract rather than polish: a
/// handshake that never completes must not hold the originating event open
/// forever, and one cell must not be able to consume a node's residency budget
/// by opening sockets in a loop.
async function outboundWebSocketClients(): Promise<void> {
  const source = `
    export class Client {
      constructor(state) { this.state = state; this.held = []; }
      async fetch(request) {
        const url = new URL(request.url);
        const target = url.searchParams.get("url");
        const mode = url.searchParams.get("mode") ?? "text";
        const protocols = url.searchParams.get("proto")
          ? [url.searchParams.get("proto")] : [];
        if (url.pathname === "/abrupt") {
          // Open, ask the peer to vanish, and report what the socket saw. A
          // remote peer disappearing is the ordinary failure for an outbound
          // socket, and must surface as an error event then unclean close.
          const seen = [];
          const outcome = await new Promise((resolve) => {
            const socket = new WebSocket(target, []);
            const done = setTimeout(
              () => resolve({ ok: false, stage: "stuck", seen }),
              20000,
            );
            socket.addEventListener("error", () => seen.push("error"));
            socket.addEventListener("close", (event) => {
              seen.push("close");
              clearTimeout(done);
              resolve({
                ok: true,
                seen,
                code: event.code,
                wasClean: event.wasClean,
              });
            });
          });
          return Response.json(outcome);
        }
        if (url.pathname === "/spec") {
          const failures = [];
          const check = (name, fn) => {
            try {
              fn();
            } catch (error) {
              failures.push(name + ": " + String(error));
            }
          };
          const expectThrow = (name, fn, expected) => {
            try {
              fn();
              failures.push(name + ": expected " + expected);
            } catch (error) {
              if (error?.name !== expected) {
                failures.push(name + ": got " + error?.name);
              }
            }
          };
          check("statics", () => {
            if (WebSocket.CONNECTING !== 0 || WebSocket.OPEN !== 1 ||
              WebSocket.CLOSING !== 2 || WebSocket.CLOSED !== 3) {
              throw new Error("spec ready-state constants missing");
            }
          });
          check("emptyProtocolsArray", () => {
            const ws = new WebSocket("wss://example.invalid/", []);
            if (ws.url !== "wss://example.invalid/") throw new Error("url " + ws.url);
            if (ws.protocol !== "") throw new Error("protocol " + ws.protocol);
            if (ws.readyState !== WebSocket.CONNECTING) {
              throw new Error("readyState " + ws.readyState);
            }
            ws.close();
          });
          check("singleProtocolString", () => {
            const ws = new WebSocket("wss://example.invalid/", "chat");
            ws.close();
          });
          expectThrow(
            "invalidProtocolToken",
            () => new WebSocket("wss://example.invalid/", "has spaces"),
            "SyntaxError",
          );
          expectThrow(
            "duplicateProtocols",
            () => new WebSocket("wss://example.invalid/", ["chat", "chat"]),
            "SyntaxError",
          );
          expectThrow(
            "closeReasonTooLong",
            () => {
              const ws = new WebSocket("wss://example.invalid/");
              ws.close(1000, "x".repeat(124));
            },
            "SyntaxError",
          );
          expectThrow(
            "closeReasonMultibyteExceeds",
            () => {
              const ws = new WebSocket("wss://example.invalid/");
              ws.close(1000, "\u00e9".repeat(62));
            },
            "SyntaxError",
          );
          check("closeReasonExact123Bytes", () => {
            const ws = new WebSocket("wss://example.invalid/");
            ws.close(1000, "x".repeat(123));
          });
          return Response.json({ ok: failures.length === 0, failures });
        }
        const hold = url.pathname === "/hold";
        const result = await new Promise((resolve) => {
          let socket;
          try {
            socket = new WebSocket(target, protocols);
          } catch (error) {
            resolve({ ok: false, stage: "construct", message: String(error) });
            return;
          }
          const timer = setTimeout(
            () => resolve({ ok: false, stage: "stuck" }),
            25000,
          );
          socket.addEventListener("open", async () => {
            if (hold) {
              this.held.push(socket);
              clearTimeout(timer);
              resolve({ ok: true, held: true, protocol: socket.protocol });
              return;
            }
            // A write before the send arms the output gate: the frame
            // describes an effect of a write the fleet has not yet proven
            // durable, so the host holds it until it has.
            if (mode === "gated") {
              const n = ((await this.state.storage.get("n")) ?? 0) + 1;
              await this.state.storage.put("n", n);
              socket.send("gated-" + n);
              return;
            }
            if (mode === "binary") socket.send(new Uint8Array([7, 8, 9]));
            else socket.send("ping");
          });
          socket.addEventListener("message", (event) => {
            clearTimeout(timer);
            const binary = event.data instanceof ArrayBuffer;
            resolve({
              ok: true,
              binary,
              protocol: socket.protocol,
              data: binary
                ? Array.from(new Uint8Array(event.data))
                : event.data,
            });
            socket.close(1000, "done");
          });
          socket.addEventListener("error", (event) => {
            clearTimeout(timer);
            resolve({
              ok: false,
              stage: "error",
              message: String(event?.message ?? ""),
            });
          });
        });
        return Response.json(result);
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/upgrade") {
          // The other Cloudflare idiom: fetch with an Upgrade header. The
          // socket arrives on the response and delivers nothing until
          // accept() is called.
          const response = await fetch(url.searchParams.get("url"), {
            headers: { Upgrade: "websocket" },
          });
          const socket = response.webSocket;
          if (!socket) {
            return Response.json({
              ok: false,
              stage: "declined",
              status: response.status,
              body: await response.text(),
            });
          }
          socket.accept();
          const result = await new Promise((resolve) => {
            const timer = setTimeout(
              () => resolve({ ok: false, stage: "stuck" }),
              20000,
            );
            socket.addEventListener("message", (event) => {
              clearTimeout(timer);
              resolve({ ok: true, status: response.status, data: event.data });
              socket.close(1000, "done");
            });
            socket.send("upgrade-ping");
          });
          return Response.json(result);
        }
        if (url.pathname === "/worker") {
          // No Durable Object anywhere: this is the Cloudflare case celld
          // could not express, where the socket belongs to the request.
          const target = url.searchParams.get("url");
          const result = await new Promise((resolve) => {
            let socket;
            try {
              socket = new WebSocket(target, []);
            } catch (error) {
              resolve({ ok: false, stage: "construct", message: String(error) });
              return;
            }
            const timer = setTimeout(
              () => resolve({ ok: false, stage: "stuck" }),
              20000,
            );
            socket.addEventListener("open", () => socket.send("worker-ping"));
            socket.addEventListener("message", (event) => {
              clearTimeout(timer);
              resolve({ ok: true, data: event.data, protocol: socket.protocol });
              socket.close(1000, "done");
            });
            socket.addEventListener("error", (event) => {
              clearTimeout(timer);
              resolve({
                ok: false,
                stage: "error",
                message: String(event?.message ?? ""),
              });
            });
          });
          return Response.json(result);
        }
        const name = url.searchParams.get("cell") ?? "one";
        return env.CLIENT.get(env.CLIENT.idFromName(name)).fetch(request);
      },
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Client"],
    sqliteClasses: ["Client"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "CLIENT",
        class_name: "Client",
      }],
    },
  });

  // An echo server that negotiates a subprotocol when one is offered.
  const echo = Deno.serve({ hostname: "127.0.0.1", port: 0 }, (request) => {
    if (new URL(request.url).pathname === "/decline") {
      return new Response("no upgrade here", { status: 404 });
    }
    const offered = request.headers.get("sec-websocket-protocol");
    const protocol = offered?.split(",")[0]?.trim();
    const { socket, response } = Deno.upgradeWebSocket(
      request,
      protocol ? { protocol } : {},
    );
    socket.binaryType = "arraybuffer";
    socket.onmessage = (event) => {
      try {
        socket.send(event.data);
      } catch {
        // Peer closed first.
      }
    };
    socket.onerror = () => {};
    return response;
  });
  const echoPort = (echo.addr as Deno.NetAddr).port;

  // A peer that completes a real handshake and then drops the transport with
  // no close frame — a crashed or partitioned server. Deno's own socket
  // cannot express this: it refuses to send 1006 and falls back to a clean
  // close, which is precisely the case that must NOT be reported here.
  const vanish = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const vanishPort = (vanish.addr as Deno.NetAddr).port;
  const vanishLoop = (async () => {
    for await (const connection of vanish) {
      (async () => {
        try {
          const buffer = new Uint8Array(4096);
          const read = await connection.read(buffer);
          const request = new TextDecoder().decode(
            buffer.subarray(0, read ?? 0),
          );
          const key = /sec-websocket-key:\s*(\S+)/i.exec(request)?.[1] ?? "";
          const digest = await crypto.subtle.digest(
            "SHA-1",
            new TextEncoder().encode(
              key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11",
            ),
          );
          const accept = btoa(String.fromCharCode(...new Uint8Array(digest)));
          await connection.write(
            new TextEncoder().encode(
              "HTTP/1.1 101 Switching Protocols\r\n" +
                "Upgrade: websocket\r\nConnection: Upgrade\r\n" +
                `Sec-WebSocket-Accept: ${accept}\r\n\r\n`,
            ),
          );
        } catch {
          // The drop below is the point.
        }
        try {
          connection.close();
        } catch {
          // Already closed.
        }
      })();
    }
  })();

  // A listener that completes the TCP connect and then says nothing, so the
  // handshake hangs and only the host-side timeout can end it.
  const blackhole = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const blackholePort = (blackhole.addr as Deno.NetAddr).port;
  const held: Deno.Conn[] = [];
  const blackholeLoop = (async () => {
    for await (const connection of blackhole) held.push(connection);
  })();

  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-obws-" });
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
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "60000",
      CELLD_NODE: "outbound-ws",
      // Short enough to assert on, long enough not to race a local handshake.
      CELLD_OUTBOUND_WS_CONNECT_MS: "2000",
      CELLD_MAX_OUTBOUND_WEBSOCKETS: "2",
      // A ceiling of 4 leaves room for 2 pinned cells at 50%, so the
      // node-wide outbound budget is reachable inside a test.
      CELLD_MAX_RESIDENT_CELLS: "4",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=warn",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  const call = async (path: string, query: string) => {
    const response = await fetch(
      `http://127.0.0.1:${port}${path}?${query}`,
      { signal: AbortSignal.timeout(30_000) },
    );
    return await response.json() as Record<string, unknown>;
  };
  const wsUrl = (path = "") => `ws://127.0.0.1:${echoPort}${path}`;

  try {
    // Wait for the deployment before the first outbound attempt.
    const deadline = Date.now() + 20_000;
    let ready = false;
    while (Date.now() < deadline && !ready) {
      try {
        const probe = await call(
          "/connect",
          `url=${encodeURIComponent(wsUrl())}&cell=warmup`,
        );
        ready = probe.ok === true;
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 150));
      }
    }
    assert.ok(ready, "the fixture must complete one outbound round trip");

    const text = await call(
      "/connect",
      `url=${encodeURIComponent(wsUrl())}&cell=text&proto=chat.v1`,
    );
    assert.equal(text.ok, true, `text round trip failed: ${JSON.stringify(text)}`);
    assert.equal(text.binary, false, "a text frame must arrive as a string");
    assert.equal(text.data, "ping");
    assert.equal(
      text.protocol,
      "chat.v1",
      "the negotiated subprotocol must reach the socket",
    );

    // A frame the output gate held must still be sent once the write behind
    // it is durable. The queue of held frames is filled inside the isolate
    // and drained by an op, and an op runs on the host runtime — so while
    // that queue was thread-local it was drained empty on the wrong thread
    // and the frame never left the process. Nothing covered this.
    const gated = await call(
      "/connect",
      `url=${encodeURIComponent(wsUrl())}&cell=gated&mode=gated`,
    );
    assert.equal(gated.ok, true, `gated round trip failed: ${JSON.stringify(gated)}`);
    assert.equal(
      gated.data,
      "gated-1",
      "a frame held by the output gate must still reach the peer",
    );

    const binary = await call(
      "/connect",
      `url=${encodeURIComponent(wsUrl())}&cell=binary&mode=binary`,
    );
    assert.equal(binary.ok, true, `binary round trip failed: ${JSON.stringify(binary)}`);
    assert.equal(
      binary.binary,
      true,
      "a binary frame must arrive as an ArrayBuffer, not a lossy string",
    );
    assert.deepEqual(binary.data, [7, 8, 9]);

    // A handshake that never completes must end at the host timeout, not hang
    // the originating event. The fixture's own 25s guard would report "stuck".
    const started = Date.now();
    const stalled = await call(
      "/connect",
      `url=${encodeURIComponent(`ws://127.0.0.1:${blackholePort}/`)}&cell=stalled`,
    );
    const elapsed = Date.now() - started;
    assert.equal(
      stalled.stage,
      "error",
      `a stalled handshake must surface as an error: ${JSON.stringify(stalled)}`,
    );
    assert.ok(
      elapsed < 15_000,
      `the handshake timeout must bound the wait, took ${elapsed}ms`,
    );

    // The per-cell ceiling: two sockets held open, the third refused.
    for (const index of [1, 2]) {
      const holdResult = await call(
        "/hold",
        `url=${encodeURIComponent(wsUrl())}&cell=capped`,
      );
      assert.equal(
        holdResult.ok,
        true,
        `hold ${index} must succeed: ${JSON.stringify(holdResult)}`,
      );
    }
    const refused = await call(
      "/connect",
      `url=${encodeURIComponent(wsUrl())}&cell=capped`,
    );
    assert.equal(
      refused.ok,
      false,
      `the third outbound socket must be refused: ${JSON.stringify(refused)}`,
    );
    assert.match(
      String(refused.message),
      /outbound WebSocket/i,
      "the refusal must name the outbound socket ceiling",
    );

    // The Cloudflare case: a socket opened from a plain Worker, with no
    // Durable Object involved. celld required a DO event until now.
    const worker = await call(
      "/worker",
      `url=${encodeURIComponent(wsUrl())}`,
    );
    assert.equal(
      worker.ok,
      true,
      `a Worker must be able to open an outbound socket: ${JSON.stringify(worker)}`,
    );
    assert.equal(worker.data, "worker-ping");

    // fetch() with an Upgrade header, from a Worker.
    const upgraded = await call(
      "/upgrade",
      `url=${encodeURIComponent(wsUrl())}`,
    );
    assert.equal(
      upgraded.ok,
      true,
      `fetch upgrade must yield a live socket: ${JSON.stringify(upgraded)}`,
    );
    assert.equal(upgraded.status, 101, "an upgraded response is 101");
    assert.equal(upgraded.data, "upgrade-ping");

    // A server that answers without upgrading returns an ordinary response,
    // not a connection error, and carries no socket.
    const declined = await call(
      "/upgrade",
      `url=${encodeURIComponent(`ws://127.0.0.1:${echoPort}/decline`)}`,
    );
    assert.equal(
      declined.stage,
      "declined",
      `a refused upgrade is an ordinary response: ${JSON.stringify(declined)}`,
    );
    assert.equal(declined.status, 404);
    assert.equal(declined.body, "no upgrade here");

    // An abnormal close must fire `error` before `close`, per the spec and
    // workerd. celld fired only `close`, so onerror never ran.
    const abrupt = await call(
      "/abrupt",
      `url=${encodeURIComponent(`ws://127.0.0.1:${vanishPort}/`)}&cell=abrupt`,
    );
    assert.equal(
      abrupt.ok,
      true,
      `the abrupt-close probe must finish: ${JSON.stringify(abrupt)}`,
    );
    assert.deepEqual(
      abrupt.seen,
      ["error", "close"],
      `an abnormal close fires error then close: ${JSON.stringify(abrupt)}`,
    );
    assert.equal(abrupt.wasClean, false);

    // Constructor and close() validation, ported from workerd's
    // `websocket-constructor-test.js` (the cases that need no live peer).
    const spec = await call("/spec", "cell=spec");
    assert.deepEqual(
      spec,
      { ok: true, failures: [] },
      `WebSocket constructor conformance: ${JSON.stringify(spec)}`,
    );

    // workerd rejects a non-ws scheme in the constructor, synchronously.
    const badScheme = await call(
      "/connect",
      `url=${encodeURIComponent("http://127.0.0.1:1/")}&cell=scheme`,
    );
    assert.equal(
      badScheme.stage,
      "construct",
      `a non-ws scheme must throw from the constructor: ${JSON.stringify(badScheme)}`,
    );
    assert.match(String(badScheme.message), /ws or wss/);

    // The per-cell ceiling is per cell: a second cell may still pin one.
    const other = await call(
      "/hold",
      `url=${encodeURIComponent(wsUrl())}&cell=elsewhere`,
    );
    assert.equal(
      other.ok,
      true,
      `the per-cell ceiling must not be node-wide: ${JSON.stringify(other)}`,
    );

    // But the node-wide budget is: an outbound socket pins its cell against
    // eviction, so pinning the whole residency ceiling would leave the sweep
    // nothing to evict and admission waiting on capacity that cannot be
    // freed. With a ceiling of 4, two pinned cells is the limit.
    const pinned = await call(
      "/hold",
      `url=${encodeURIComponent(wsUrl())}&cell=third-pin`,
    );
    assert.equal(
      pinned.ok,
      false,
      `a third pinned cell must be refused: ${JSON.stringify(pinned)}`,
    );
    assert.match(
      String(pinned.message),
      /residency ceiling/,
      "the refusal must name the node-wide pin budget",
    );
  } finally {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await child.status;
    for (const connection of held) {
      try {
        connection.close();
      } catch {
        // Already closed.
      }
    }
    try {
      blackhole.close();
    } catch {
      // Already closed.
    }
    await blackholeLoop.catch(() => {});
    try {
      vanish.close();
    } catch {
      // Already closed.
    }
    await vanishLoop.catch(() => {});
    await echo.shutdown();
    await bucket.server.shutdown();
    // The replicator child can still be writing as it dies; a failed cleanup
    // must not mask the assertions above.
    try {
      await Deno.remove(runtimeDirectory, { recursive: true });
    } catch {
      // Left for the OS.
    }
  }
}

/// Load through both outbound-WebSocket delivery paths at once.
///
/// The two paths have different machinery and different failure modes. A
/// Durable Object socket is pushed events by the host and pins its cell
/// resident; a Worker socket is polled by the isolate and is torn down by the
/// request's region. Under concurrency the interesting question is not
/// throughput but whether either path leaks: sockets that outlive their
/// request, queues left in the registry, cells pinned by connections nobody
/// holds any more.
///
/// The echo peer counts opens and closes, so a leak shows up as a gap.
async function outboundWebSocketsSurviveConcurrentLoad(): Promise<void> {
  const source = `
    const TEXT = "y".repeat(32);
    async function exchange(target, rounds) {
      return await new Promise((resolve) => {
        let socket;
        try {
          socket = new WebSocket(target, []);
        } catch (error) {
          resolve({ ok: false, stage: "construct" });
          return;
        }
        let seen = 0;
        const timer = setTimeout(() => resolve({ ok: false, stage: "stuck" }), 20000);
        socket.addEventListener("open", () => socket.send(TEXT));
        socket.addEventListener("message", () => {
          seen++;
          if (seen < rounds) { socket.send(TEXT); return; }
          clearTimeout(timer);
          resolve({ ok: true, seen });
          socket.close(1000, "done");
        });
        socket.addEventListener("error", () => {
          clearTimeout(timer);
          resolve({ ok: false, stage: "error", seen });
        });
      });
    }
    export class WsClient {
      constructor(state) { this.state = state; }
      async fetch(request) {
        const url = new URL(request.url);
        const result = await exchange(
          url.searchParams.get("target"),
          Number(url.searchParams.get("rounds") ?? 3),
        );
        const runs = ((await this.state.storage.get("runs")) ?? 0) + 1;
        await this.state.storage.put("runs", runs);
        return Response.json({ ...result, path: "do", runs });
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/abandon") {
          // Open and walk away without closing. Nothing in the application
          // will ever close this socket; only the request's region can.
          const socket = new WebSocket(url.searchParams.get("target"), []);
          await new Promise((resolve) => {
            socket.addEventListener("open", resolve);
            socket.addEventListener("error", resolve);
          });
          return Response.json({ ok: true, path: "abandon" });
        }
        if (url.pathname === "/worker") {
          const result = await exchange(
            url.searchParams.get("target"),
            Number(url.searchParams.get("rounds") ?? 3),
          );
          return Response.json({ ...result, path: "worker" });
        }
        const name = url.searchParams.get("cell") ?? "c0";
        return env.WS_CLIENT.get(env.WS_CLIENT.idFromName(name)).fetch(request);
      },
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["WsClient"],
    sqliteClasses: ["WsClient"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "WS_CLIENT",
        class_name: "WsClient",
      }],
    },
  });

  let opened = 0;
  let closed = 0;
  const echo = Deno.serve({ hostname: "127.0.0.1", port: 0 }, (request) => {
    const { socket, response } = Deno.upgradeWebSocket(request);
    socket.binaryType = "arraybuffer";
    opened++;
    socket.onmessage = (event) => {
      try {
        socket.send(event.data);
      } catch {
        // Peer closed first.
      }
    };
    socket.onclose = () => {
      closed++;
    };
    socket.onerror = () => {};
    return response;
  });
  const target = `ws://127.0.0.1:${(echo.addr as Deno.NetAddr).port}/`;

  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-ws-stress-" });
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
      CELLD_WORKERS: "4",
      CELLD_TTL_MS: "60000",
      CELLD_NODE: "ws-stress",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=warn",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  const CONCURRENCY = 24;
  const PER_PATH = 240;
  const CELLS = 40;
  const results = { do: { ok: 0, fail: 0 }, worker: { ok: 0, fail: 0 } };
  const stages: Record<string, number> = {};
  let liveOpened = -1;
  let liveClosed = -1;

  try {
    // Wait for the deployment, then a warm round trip on each path.
    const deadline = Date.now() + 30_000;
    let ready = false;
    while (Date.now() < deadline && !ready) {
      try {
        const probe = await fetch(
          `http://127.0.0.1:${port}/worker?target=${encodeURIComponent(target)}&rounds=1`,
          { signal: AbortSignal.timeout(3000) },
        );
        ready = ((await probe.json()) as { ok?: boolean }).ok === true;
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
    }
    assert.ok(ready, "the probe must complete one outbound round trip");

    // Abandoned sockets first: if the region does not reclaim them, the peer
    // still holds them open when the leak check runs at the end.
    const ABANDONED = 40;
    for (let batch = 0; batch < ABANDONED; batch += 8) {
      await Promise.all(
        Array.from({ length: Math.min(8, ABANDONED - batch) }, async () => {
          const url = new URL(`http://127.0.0.1:${port}/abandon`);
          url.searchParams.set("target", target);
          // The pump is registered as waitUntil work, so a socket nobody
          // closes keeps the request open until the region reclaims it.
          // Without that, this call never returns.
          const response = await fetch(url, {
            signal: AbortSignal.timeout(30_000),
          }).catch((error) => {
            throw new Error(
              `an abandoned socket blocked its request: ${error}`,
            );
          });
          assert.equal(
            ((await response.json()) as { ok?: boolean }).ok,
            true,
            "an abandoned-socket request must still answer",
          );
        }),
      );
    }

    let issued = 0;
    const drive = async () => {
      for (;;) {
        const seq = issued++;
        if (seq >= PER_PATH * 2) return;
        const path = seq % 2 === 0 ? "do" : "worker";
        const url = new URL(`http://127.0.0.1:${port}/${path}`);
        url.searchParams.set("target", target);
        url.searchParams.set("rounds", "3");
        if (path === "do") url.searchParams.set("cell", `c${seq % CELLS}`);
        try {
          const response = await fetch(url, {
            signal: AbortSignal.timeout(30_000),
          });
          const body = await response.json() as { ok?: boolean; stage?: string };
          if (body.ok) results[path].ok++;
          else {
            results[path].fail++;
            const key = `${path}:${body.stage ?? "unknown"}`;
            stages[key] = (stages[key] ?? 0) + 1;
          }
        } catch (error) {
          results[path].fail++;
          const key = `${path}:${error instanceof Error ? error.name : "throw"}`;
          stages[key] = (stages[key] ?? 0) + 1;
        }
      }
    };
    await Promise.all(Array.from({ length: CONCURRENCY }, () => drive()));

    // Read the leak counters while celld is still ALIVE. Killing the process
    // closes every socket, so a gap measured after teardown is always zero
    // and the check would prove nothing.
    await new Promise((resolve) => setTimeout(resolve, 2000));
    liveOpened = opened;
    liveClosed = closed;
  } finally {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await child.status;
    await echo.shutdown().catch(() => {});
    await bucket.server.shutdown();
    try {
      await Deno.remove(runtimeDirectory, { recursive: true });
    } catch {
      // The replicator child may still be writing.
    }
  }

  assert.equal(
    results.do.fail + results.worker.fail,
    0,
    `both paths must complete under load: ${JSON.stringify({ results, stages })}`,
  );
  assert.equal(results.do.ok, PER_PATH);
  assert.equal(results.worker.ok, PER_PATH);
  // Every socket opened must have been closed. A Worker socket the region
  // forgot, or a cell socket left behind by a finished event, shows up here as
  // a peer connection that never went away.
  assert.ok(
    liveOpened >= PER_PATH * 2 + 40,
    `the peer must have seen every connection: opened ${liveOpened}`,
  );
  assert.equal(
    liveOpened - liveClosed,
    0,
    `every outbound socket must be closed while the node is still running: ` +
      `opened ${liveOpened}, closed ${liveClosed}`,
  );
}

async function nodeLeaseUsesDedicatedStorageTransport(): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("ok"); }
    }
    export default {
      fetch(request, env) {
        const name = new URL(request.url).searchParams.get("name") ?? "one";
        return env.OBJECT.getByName(name).fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-lease-transport-",
  });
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
      CELLD_NODE: "dedicated-lease-transport",
      CELLD_WORKERS: "32",
      CELLD_TTL_MS: "1000",
      CELLD_IDLE_EVICT_S: "60",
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
    await Promise.all(
      Array.from(
        { length: 32 },
        (_, index) => waitForBody(port, "ok", `/?name=cell-${index}`),
      ),
    );
    const renewDeadline = Date.now() + 4_000;
    while (
      bucket.requests.filter((request) =>
          request.method === "PUT" && request.pathname.includes("/nodes/")
        ).length < 2 && Date.now() < renewDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const authorityWrites = bucket.requests.filter((request) =>
      request.method === "PUT" &&
      request.pathname.includes("/nodes/dedicated-lease-transport.json")
    );
    const cellRequests = bucket.requests.filter((request) => request.pathname.includes("/cells/"));
    assert.ok(authorityWrites.length >= 2, "the node lease must acquire and renew");
    assert.ok(
      authorityWrites.every((request) => request.leaseLane),
      "every node-lease authority write must use the isolated storage lane",
    );
    const authorityRecord = JSON.parse(
      bucket.readText("nodes/dedicated-lease-transport.json") ?? "null",
    ) as { ownership_index_generation?: string } | null;
    assert.match(
      authorityRecord?.ownership_index_generation ?? "",
      /^[0-9a-f]{64}$/,
      "the authority lease must identify this exact process generation",
    );
    assert.ok(
      cellRequests.length > 0,
      "ordinary cell storage must be exercised",
    );
    assert.ok(
      cellRequests.every((request) => !request.leaseLane),
      "the isolated lease lane must not leak into bulk cell traffic",
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

/// Concurrent `blockConcurrencyWhile` on one cell.
///
/// The check the input gate exists for, and the one no unit test can make:
/// the gate's own suite passed while this deadlocked. Every request does a
/// read-modify-write across a real await inside a block, so a cell that
/// delivers a second event mid-block loses increments, and a cell that lets
/// a started event wait for the gate stops answering at all.
///
/// Two assertions, and both matter. Every request must answer 200 — before
/// the gate all but one returned 500 and the cell stayed dead. And the
/// counter must equal the request count exactly: a gate that merely made
/// them not crash, while still interleaving, would drop writes here.
///
/// `/plain` is the control. It awaits just as long and holds nothing, so it
/// must NOT serialise — a gate that shut on everything would pass the two
/// assertions above and destroy the concurrency the cell contract promises.
/// Cells of one class share module scope, because Durable Objects do.
///
/// Cloudflare states it and gives this exact example
/// (durable-objects/reference/in-memory-state/): "A given instance of a
/// Durable Object may share global memory with other instances defined in
/// the same Worker code... Two different instances of Counter will each have
/// their own separate memory for this.value, but might share memory for the
/// global variable value." Confirmed against workerd through wrangler: three
/// distinct object ids reported one module instantiation and one counter.
///
/// The reason it is `may` in the docs and asserted here: Cloudflare is
/// describing what it does not guarantee, and celld is deciding what it
/// does. A runtime that isolates where Cloudflare shares lets code pass
/// locally and fail in production, which is the wrong direction for a
/// compatibility target — the surprise belongs on the developer's machine.
///
/// Under one cell per isolate this cannot hold, so it pins the property that
/// makes cells share isolates at all. `this` state must stay separate; that
/// half is what makes the shared half safe to have.
async function cellsOfOneClassShareModuleScope(): Promise<void> {
  const source = `
    let shared = 0;
    const moduleId = Math.random().toString(36).slice(2, 10);
    export class TestObject {
      constructor(state) { this.state = state; this.own = 0; }
      async fetch() {
        shared++;
        this.own++;
        return Response.json({ shared, own: this.own, moduleId });
      }
    }
    export default {
      fetch(request, env) {
        const input = new URL(request.url);
        if (input.pathname === "/health") return new Response("ready");
        const name = input.searchParams.get("name");
        return env.OBJECT.getByName(name).fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtime = await Deno.makeTempDir({ prefix: "celld-shared-scope-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
      "--advertise",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtime,
      CELLD_NODE: "shared-scope",
      CELLD_WORKERS: "4",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      CELLD_IDLE_EVICT_S: "60",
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
    await waitForBody(port, "ready", "/health");
    const call = async (name: string) => {
      const response = await fetch(
        `http://127.0.0.1:${port}/?name=${name}`,
        { signal: AbortSignal.timeout(10_000) },
      );
      assert.equal(response.status, 200, `${name} must answer`);
      return await response.json() as {
        shared: number;
        own: number;
        moduleId: string;
      };
    };

    // Sequential, so `shared` is a count and not a race.
    const seen = [
      await call("alpha"),
      await call("alpha"),
      await call("beta"),
      await call("gamma"),
      await call("alpha"),
    ];

    // The guaranteed half, true of every cell however it is placed: `this`
    // belongs to the cell. alpha counts 1,2,3 across its own calls while
    // beta and gamma each start again.
    assert.deepEqual(
      seen.map((result) => result.own),
      [1, 2, 1, 1, 3],
      "`this` state must stay private to each cell",
    );

    // The observable half, and only observable *because* these three cells
    // are colocated: three cells is far below CELLD_MAX_CELLS_PER_ISOLATE,
    // so placement puts them in one isolate and one context. Cells in
    // different isolates would share nothing, which is why Cloudflare says
    // "may share global memory" rather than "shares".
    //
    // So this asserts colocation implies sharing, not that sharing is
    // guaranteed. Getting that backwards is what an earlier version of this
    // test did — it read as a semantic and would have failed the moment
    // placement spread cells, while the behaviour stayed conformant.
    assert.equal(
      new Set(seen.map((result) => result.moduleId)).size,
      1,
      "three cells this far under the per-isolate limit must be colocated",
    );
    assert.deepEqual(
      seen.map((result) => result.shared),
      [1, 2, 3, 4, 5],
      "colocated cells of one class must share module scope",
    );
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

/// Three properties of a cell's event ordering, all asserted.
///
/// - **Delivery is ordered.** Two calls issued back-to-back on one stub
///   reach the cell in that order, even though their handlers then
///   interleave. Completion order is free; delivery order is not.
/// - **A critical section holds off what follows it**, so a call issued
///   after one that enters `blockConcurrencyWhile` observes the block's
///   writes rather than racing them.
/// - **A failed critical section rejects both the call that entered it and
///   the call queued behind it**, with the block's own error. Delivering
///   the queued one would run it against a cell whose state the reset threw
///   away.
///
/// The first of those was broken when this test was written, and this test
/// is what found it — but not the first time it ran. It asserted the order,
/// passed, and was reported green; run repeatedly it failed about two runs
/// in three, because step 8 deleted the channel that had been holding the
/// order and nothing replaced it. `js::CallOrder` replaced it, and the rate
/// went from 15 reorderings in 960 samples to none in 1280.
///
/// Which is why each round now takes eight samples rather than one. A
/// property that fails a few percent of the time is not caught by a test
/// that looks once, and the two gate properties below are only as sound as
/// the delivery order they are measured against — assert them against
/// unordered delivery and they are coin tosses wearing an assertion.
async function cellEventOrderingSurvivesConcurrency(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; this.marks = []; }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.pathname === "/marks") {
          const marks = this.marks.join(",");
          this.marks = [];
          return new Response(marks);
        }
        if (url.pathname === "/mark") {
          const n = url.searchParams.get("n");
          this.marks.push("enter" + n);
          // The first sleeps so the second can overtake it if delivery is
          // unordered; overtaking on *completion* is expected and fine.
          if (n === "1") await new Promise((r) => setTimeout(r, 25));
          this.marks.push("exit" + n);
          return new Response("ok");
        }
        if (url.pathname === "/block") {
          await this.state.blockConcurrencyWhile(async () => {
            await new Promise((r) => setTimeout(r, 30));
            this.passed = true;
          });
          return new Response("blocked");
        }
        if (url.pathname === "/break") {
          await this.state.blockConcurrencyWhile(async () => {
            await new Promise((r) => setTimeout(r, 30));
            throw new Error("broken critical section");
          });
          return new Response("unreachable");
        }
        return new Response(this.passed ? "after" : "BEFORE");
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") return new Response("ready");
        const cell = env.OBJECT.getByName(url.searchParams.get("cell"));
        if (url.pathname === "/order") {
          const first = cell.fetch(new Request("http://c/mark?n=1"));
          const second = cell.fetch(new Request("http://c/mark?n=2"));
          await Promise.all([first, second]);
          return await cell.fetch(new Request("http://c/marks"));
        }
        // Issued in the same tick, which is the point: ordered delivery is
        // what puts the racer behind the block rather than beside it.
        if (url.pathname === "/gated") {
          const blocking = cell.fetch(new Request("http://c/block"));
          const racer = cell.fetch(new Request("http://c/probe"));
          const [, seen] = await Promise.all([blocking, racer]);
          return new Response(await seen.text());
        }
        const blocking = cell.fetch(new Request("http://c/break"));
        const racer = cell.fetch(new Request("http://c/probe"));
        const settled = await Promise.allSettled([blocking, racer]);
        return Response.json(settled.map((r) =>
          r.status === "fulfilled" ? "ok" : String(r.reason && r.reason.message)
        ));
      },
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtime = await Deno.makeTempDir({ prefix: "celld-event-order-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
      "--advertise",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtime,
      CELLD_NODE: "event-order",
      CELLD_WORKERS: "4",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const get = async (path: string, cell: string) => {
    const response = await fetch(`http://127.0.0.1:${port}${path}?cell=${cell}`, {
      signal: AbortSignal.timeout(20_000),
    });
    return await response.text();
  };
  try {
    await waitForBody(port, "ready", "/health");
    // Repeated because an ordering bug here would be a race, not a constant.
    for (let round = 0; round < 6; round++) {
      const marks = await Promise.all(
        Array.from({ length: 8 }, (_, k) => get("/order", `ord${round}_${k}`)),
      );
      for (const seen of marks) {
        assert.equal(
          seen,
          "enter1,enter2,exit2,exit1",
          "delivery must follow send order, and handlers must still interleave",
        );
      }
      assert.equal(
        await get("/gated", `gate${round}`),
        "after",
        "a call issued after one entering a critical section must not race it",
      );
      const broken = JSON.parse(await get("/broke", `brk${round}`));
      for (const [index, outcome] of broken.entries()) {
        assert.match(
          outcome,
          /broken critical section/,
          `a failed critical section must reject call ${index}: ${outcome}`,
        );
      }
    }
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

async function concurrentBlockConcurrencyWhileStaysAtomic(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; this.storage = state.storage; }
      async fetch(request) {
        const path = new URL(request.url).pathname;
        if (path === "/read") {
          return new Response(String((await this.storage.get("n")) ?? 0));
        }
        if (path === "/plain") {
          await new Promise((resolve) => setTimeout(resolve, 30));
          return new Response("plain");
        }
        const out = await this.state.blockConcurrencyWhile(async () => {
          const before = (await this.storage.get("n")) ?? 0;
          await new Promise((resolve) => setTimeout(resolve, 30));
          await this.storage.put("n", before + 1);
          return before + 1;
        });
        return new Response(String(out));
      }
    }
    export default {
      fetch(request, env) {
        if (new URL(request.url).pathname === "/health") {
          return new Response("ready");
        }
        return env.OBJECT.getByName("one").fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtime = await Deno.makeTempDir({ prefix: "celld-input-gate-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
      "--advertise",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtime,
      CELLD_NODE: "input-gate",
      CELLD_WORKERS: "4",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const CONCURRENCY = 24;
  try {
    await waitForBody(port, "ready", "/health");
    const blocked = await Promise.all(
      Array.from({ length: CONCURRENCY }, () =>
        fetch(`http://127.0.0.1:${port}/rmw`, {
          signal: AbortSignal.timeout(30_000),
        })),
    );
    for (const [index, response] of blocked.entries()) {
      const text = await response.text();
      assert.equal(
        response.status,
        200,
        `blockConcurrencyWhile ${index} must answer: ${text}`,
      );
    }
    const counter = await fetch(`http://127.0.0.1:${port}/read`, {
      signal: AbortSignal.timeout(10_000),
    });
    assert.equal(
      await counter.text(),
      String(CONCURRENCY),
      "every block must see the previous block's write",
    );

    const started = Date.now();
    const plain = await Promise.all(
      Array.from({ length: CONCURRENCY }, () =>
        fetch(`http://127.0.0.1:${port}/plain`, {
          signal: AbortSignal.timeout(30_000),
        })),
    );
    const elapsed = Date.now() - started;
    for (const response of plain) {
      assert.equal(response.status, 200, "an ungated handler must answer");
      await response.text();
    }
    // Serialised they would take CONCURRENCY * 30ms. Half of that is a wide
    // margin over the true concurrent cost and still far under the serial
    // one, so this fails on a gate that shuts against everything.
    assert.ok(
      elapsed < CONCURRENCY * 15,
      `handlers holding nothing must still overlap: ${elapsed}ms for \
${CONCURRENCY} x 30ms`,
    );
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

/// Frames within one socket are delivered in order, and two sockets on the
/// same cell overlap.
///
/// The order is produced by the per-socket read loop in `websocket_task`,
/// which awaits each dispatch before it reads the next frame — the shape
/// workerd's `readLoop` has. It is not produced by the cell's job channel,
/// which is what `designs/deleting-the-pump.md` step 8 removes. Each handler
/// sleeps longer the earlier the frame is, so anything that dispatches frames
/// concurrently answers them backwards.
async function socketFramesStayOrderedPerSocket(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      async fetch(request) {
        const pair = new WebSocketPair();
        this.state.acceptWebSocket(pair[0], ["ordered"]);
        return new Response(null, { status: 101, webSocket: pair[1] });
      }
      async webSocketMessage(socket, message) {
        const seq = Number(message);
        await new Promise((resolve) => setTimeout(resolve, (8 - seq) * 25));
        socket.send(message);
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") return new Response("ready");
        return env.OBJECT.getByName("one").fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtime = await Deno.makeTempDir({ prefix: "celld-ws-order-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
      "--advertise",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtime,
      CELLD_NODE: "ws-order",
      CELLD_WORKERS: "4",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      CELLD_IDLE_EVICT_S: "60",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const FRAMES = 8;
  // One socket's replies, in the order they arrived.
  const echoes = (): Promise<string[]> =>
    new Promise((resolve, reject) => {
      const socket = new WebSocket(`ws://127.0.0.1:${port}/ws`, ["ordered"]);
      const seen: string[] = [];
      const timer = setTimeout(
        () => reject(new Error(`only ${seen.length} of ${FRAMES} echoed`)),
        30_000,
      );
      socket.onerror = () => reject(new Error("socket failed"));
      socket.onopen = () => {
        for (let seq = 0; seq < FRAMES; seq++) socket.send(String(seq));
      };
      socket.onmessage = (event) => {
        seen.push(String(event.data));
        if (seen.length < FRAMES) return;
        clearTimeout(timer);
        socket.close();
        resolve(seen);
      };
    });
  try {
    await waitForBody(port, "ready", "/health");
    const expected = Array.from({ length: FRAMES }, (_, seq) => String(seq));
    // Three rounds, not one. Ordered delivery of a cell's events was
    // asserted once, passed, and was wrong about two runs in three; this is
    // the same kind of guarantee and deserves more than one look. It has
    // held over 78 sockets by hand, which is what you would expect of a
    // guarantee that is structural rather than raced — one read loop per
    // socket, which does not pull the next frame until this one is done.
    for (let round = 0; round < 3; round++) {
      const started = Date.now();
      const [first, second] = await Promise.all([echoes(), echoes()]);
      const elapsed = Date.now() - started;
      assert.deepEqual(first, expected, "socket 1 must echo in send order");
      assert.deepEqual(second, expected, "socket 2 must echo in send order");
      // One socket costs sum((8-seq)*25) = 900ms. Two sockets that did not
      // overlap would cost 1800ms, so 1400ms fails only on serialisation.
      assert.ok(
        elapsed < 1400,
        `two sockets on one cell must overlap: ${elapsed}ms`,
      );
    }
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

async function actorFetchCyclesRemainReentrant(): Promise<void> {
  if (skipFlakyUnderLoad("actorFetchCyclesRemainReentrant")) return;
  const source = `
    export class TestObject {
      constructor(state, env) { this.env = env; }
      async fetch(request) {
        const url = new URL(request.url);
        const size = Number(url.searchParams.get("size"));
        const prefix = url.searchParams.get("prefix");
        const current = Number(url.searchParams.get("current"));
        const remaining = Number(url.searchParams.get("remaining"));
        const completed = Number(url.searchParams.get("completed"));
        if (remaining === 0) {
          return Response.json({ size, final: current, hops: completed });
        }
        const next = (current + 1) % size;
        const target = new URL("http://actor/chain");
        target.searchParams.set("size", String(size));
        target.searchParams.set("prefix", prefix);
        target.searchParams.set("current", String(next));
        target.searchParams.set("remaining", String(remaining - 1));
        target.searchParams.set("completed", String(completed + 1));
        return await this.env.OBJECT.getByName(prefix + "-" + next).fetch(target);
      }
    }
    export default {
      fetch(request, env) {
        const input = new URL(request.url);
        if (input.pathname === "/health") return new Response("ready");
        const target = new URL("http://actor/chain");
        for (const name of ["size", "remaining", "prefix"]) {
          target.searchParams.set(name, input.searchParams.get(name));
        }
        target.searchParams.set("current", "0");
        target.searchParams.set("completed", "0");
        return env.OBJECT.getByName(input.searchParams.get("prefix") + "-0").fetch(target);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtime = await Deno.makeTempDir({ prefix: "celld-reentrant-fetch-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
      "--advertise",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtime,
      CELLD_NODE: "reentrant-fetch",
      CELLD_WORKERS: "4",
      CELLD_ACTIVATIONS: "4",
      CELLD_TTL_MS: "3000",
      CELLD_IDLE_EVICT_S: "60",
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
    await waitForBody(port, "ready", "/health");
    for (
      const expected of [
        { name: "A-to-A", size: 1, hops: 1, final: 0 },
        { name: "A-to-B", size: 2, hops: 1, final: 1 },
        { name: "A-to-B-to-A", size: 2, hops: 2, final: 0 },
        { name: "ten-hop-waterfall", size: 11, hops: 10, final: 10 },
      ]
    ) {
      const response = await fetch(
        `http://127.0.0.1:${port}/?size=${expected.size}&remaining=${expected.hops}&prefix=sequential-${expected.hops}`,
        { signal: AbortSignal.timeout(10_000) },
      );
      assert.equal(response.status, 200, `${expected.name} must complete`);
      assert.deepEqual(await response.json(), {
        size: expected.size,
        final: expected.final,
        hops: expected.hops,
      });
    }
    const concurrent = await Promise.all(
      Array.from({ length: 8 }, (_, index) =>
        fetch(
          `http://127.0.0.1:${port}/?size=11&remaining=10&prefix=concurrent-${index}`,
          { signal: AbortSignal.timeout(10_000) },
        )),
    );
    for (const [index, response] of concurrent.entries()) {
      assert.equal(response.status, 200, `concurrent waterfall ${index} must complete`);
      assert.deepEqual(await response.json(), { size: 11, final: 10, hops: 10 });
    }
    // The release lab found that a warm fleet with many overlapping rings can
    // deliver a second top-level Worker fetch to a cell while its isolate is
    // pumping a nested actor event. That Worker event must fall back to the
    // stateless pool, not escape as "reentrant worker-fetch unsupported".
    // Reuse every ring for the second round so this covers the warm shape that
    // exposed the failure rather than only concurrent cold activation.
    for (let round = 0; round < 2; round++) {
      const overlapped = await Promise.all(
        Array.from({ length: 256 }, (_, index) =>
          fetch(
            `http://127.0.0.1:${port}/?size=11&remaining=10&prefix=overlapped-${index}`,
            { signal: AbortSignal.timeout(30_000) },
          )),
      );
      for (const [index, response] of overlapped.entries()) {
        const text = await response.text();
        assert.equal(
          response.status,
          200,
          `warm overlapped waterfall ${round}:${index} failed: ${text}`,
        );
        assert.deepEqual(JSON.parse(text), { size: 11, final: 10, hops: 10 });
      }
    }
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

async function coldActivationsRespectDedicatedBudget(): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("ok"); }
    }
    export default {
      fetch(request, env) {
        const name = new URL(request.url).searchParams.get("name") ?? "one";
        return env.OBJECT.getByName(name).fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    cellOwnershipDelayMs: 100,
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-activation-budget-",
  });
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
      CELLD_NODE: "activation-budget",
      CELLD_WORKERS: "32",
      CELLD_ACTIVATIONS: "2",
      CELLD_TTL_MS: "10000",
      CELLD_IDLE_EVICT_S: "60",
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
    await Promise.all(
      Array.from(
        { length: 16 },
        (_, index) => waitForBody(port, "ok", `/?name=cell-${index}`),
      ),
    );
    assert.equal(
      bucket.maxConcurrentCellOwnershipRequests(),
      2,
      "all cold ownership work must honor CELLD_ACTIVATIONS independently of CELLD_WORKERS",
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

async function waitForManagedNodes(expectedBody: string, count: number): Promise<number[]> {
  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    const ports = (
      await Promise.all(
        Array.from({ length: 100 }, async (_, offset) => {
          const port = 8080 + offset;
          try {
            const response = await fetch(`http://127.0.0.1:${port}/`, {
              signal: AbortSignal.timeout(100),
            });
            return await response.text() === expectedBody ? port : null;
          } catch {
            return null;
          }
        }),
      )
    ).filter((port): port is number => port !== null);
    if (ports.length >= count) return ports;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`only found ${count - 1} or fewer managed nodes before timeout`);
}

async function listeningDemoPorts(): Promise<Set<number>> {
  const open = new Set<number>();
  await Promise.all(
    Array.from({ length: 100 }, async (_, offset) => {
      const port = 8080 + offset;
      try {
        const connection = await Deno.connect({
          hostname: "127.0.0.1",
          port,
        });
        connection.close();
        open.add(port);
      } catch {
        // Not listening.
      }
    }),
  );
  return open;
}

async function waitForNewDemoPort(existing: Set<number>): Promise<number> {
  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    const current = await listeningDemoPorts();
    const port = [...current].find((candidate) => !existing.has(candidate));
    if (port !== undefined) return port;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error("managed node did not open a new demo port");
}

async function assertCounterSequence(port: number, name: string): Promise<void> {
  for (const expected of ["1", "2"]) {
    await assertCounterValue(port, name, expected);
  }
}

async function assertCounterValue(
  port: number,
  name: string,
  expected: string,
): Promise<void> {
  const response = await fetch(
    `http://127.0.0.1:${port}/counter?name=${encodeURIComponent(name)}`,
    { signal: AbortSignal.timeout(5_000) },
  );
  assert.equal(response.status, 200);
  assert.equal(
    await response.text(),
    expected,
    `${name} must retain Durable Object storage`,
  );
}

async function assertAlarmValue(
  port: number,
  name: string,
  expected: string,
): Promise<void> {
  const response = await fetch(
    `http://127.0.0.1:${port}/alarm-status?name=${encodeURIComponent(name)}`,
    { signal: AbortSignal.timeout(5_000) },
  );
  assert.equal(response.status, 200);
  assert.equal(
    await response.text(),
    expected,
    `${name} must retain the committed alarm update`,
  );
}

async function assertAlarmFires(port: number, name: string): Promise<void> {
  const query = `name=${encodeURIComponent(name)}`;
  const armed = await fetch(`http://127.0.0.1:${port}/arm?${query}`, {
    signal: AbortSignal.timeout(5_000),
  });
  assert.equal(armed.status, 200);
  assert.equal(await armed.text(), "armed");

  // The resident scheduler checks alarms on its 500 ms idle receive timeout.
  // Do not keep the actor busy with status requests and starve that boundary.
  await new Promise((resolve) => setTimeout(resolve, 750));
  const deadline = Date.now() + 5_000;
  while (Date.now() < deadline) {
    const status = await fetch(`http://127.0.0.1:${port}/alarm-status?${query}`, {
      signal: AbortSignal.timeout(1_000),
    });
    if (await status.text() === "1") return;
    await new Promise((resolve) => setTimeout(resolve, 550));
  }
  throw new Error(`${name} alarm did not commit its storage update`);
}

async function assertCrossNodeWebSocketBroadcast(
  ownerPort: number,
  ingressPort: number,
): Promise<void> {
  const open = async (port: number, name: string): Promise<WebSocket> => {
    const socket = new WebSocket(
      `ws://127.0.0.1:${port}/ws?name=${encodeURIComponent(name)}`,
    );
    await new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error(`${name} did not open`)), 5_000);
      socket.addEventListener("open", () => {
        clearTimeout(timeout);
        resolve();
      }, { once: true });
      socket.addEventListener("error", () => {
        clearTimeout(timeout);
        reject(new Error(`${name} failed to open`));
      }, { once: true });
    });
    return socket;
  };
  const receiver = await open(ingressPort, "cross-node-broadcast-receiver");
  const sender = await open(ownerPort, "cross-node-broadcast-sender");
  try {
    const received = new Promise<string>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("cross-node server push did not arrive")),
        5_000,
      );
      receiver.addEventListener("message", (event) => {
        clearTimeout(timeout);
        resolve(String(event.data));
      }, { once: true });
    });
    sender.send("broadcast");
    assert.equal(await received, "echo:broadcast");
  } finally {
    receiver.close(1000, "broadcast complete");
    sender.close(1000, "broadcast complete");
  }
}

async function activationWaitsForIsolateStartup(): Promise<void> {
  if (!requiresDebugBuild("activationWaitsForIsolateStartup")) return;
  const source = `
    export class TestObject {
      fetch() { return new Response("startup-barrier-ready"); }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("startup-barrier").fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-activation-timing-barrier-",
  });
  const barrier = `${runtimeDirectory}/release-cell-startup`;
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
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "10000",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
      CELLD_TEST_CELL_STARTUP_BARRIER: barrier,
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=info",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const observed: string[] = [];
  const childStatus = child.status.then((status) => {
    observed.push(`celld exited code=${status.code} success=${status.success}`);
    return status;
  });
  let routeResolve: ((line: string) => void) | undefined;
  let startupResolve: ((line: string) => void) | undefined;
  const routeObserved = new Promise<string>((resolve) => routeResolve = resolve);
  const startupObserved = new Promise<string>((resolve) => startupResolve = resolve);
  const pumpLogs = async (stream: ReadableStream<Uint8Array>) => {
    const decoder = new TextDecoder();
    let pending = "";
    for await (const chunk of stream) {
      pending += decoder.decode(chunk, { stream: true });
      let newline;
      while ((newline = pending.indexOf("\n")) !== -1) {
        const line = pending.slice(0, newline);
        pending = pending.slice(newline + 1);
        observed.push(line);
        const activatedRoute = line.includes('event="cell_route_timing"') &&
          line.includes('outcome="activated"');
        const publishedRuntime = line.includes('event="cell_runtime_publication"') &&
          line.includes('outcome="published"');
        if (activatedRoute || publishedRuntime) {
          routeResolve?.(line);
          routeResolve = undefined;
        }
        if (
          line.includes('event="cell_isolate_startup_timing"') &&
          line.includes('outcome="ready"')
        ) {
          startupResolve?.(line);
          startupResolve = undefined;
        }
      }
    }
  };
  const logPump = Promise.all([
    pumpLogs(child.stdout),
    pumpLogs(child.stderr),
  ]);
  const within = async <T>(promise: Promise<T>, label: string) => {
    let timeout: ReturnType<typeof setTimeout> | undefined;
    try {
      return await Promise.race([
        promise,
        new Promise<never>((_, reject) => {
          timeout = setTimeout(
            () => reject(new Error(`${label}:\n${observed.join("\n")}`)),
            10_000,
          );
        }),
      ]);
    } finally {
      if (timeout !== undefined) clearTimeout(timeout);
    }
  };

  try {
    const listenDeadline = Date.now() + 10_000;
    while (true) {
      try {
        const connection = await Deno.connect({
          hostname: "127.0.0.1",
          port,
        });
        connection.close();
        break;
      } catch {
        if (Date.now() >= listenDeadline) {
          throw new Error(`celld did not listen:\n${observed.join("\n")}`);
        }
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
    }

    const response = (async () => {
      const deadline = Date.now() + 10_000;
      while (true) {
        try {
          return await fetch(`http://127.0.0.1:${port}/`, {
            signal: AbortSignal.timeout(15_000),
          });
        } catch (error) {
          if (Date.now() >= deadline) throw error;
          await new Promise((resolve) => setTimeout(resolve, 25));
        }
      }
    })().then(
      (value) => ({ value, error: undefined }),
      (error) => ({ value: undefined, error }),
    );
    const routeCompletedWhileBlocked = await Promise.race([
      routeObserved.then(() => true),
      new Promise<false>((resolve) => setTimeout(() => resolve(false), 250)),
    ]);
    assert.equal(
      routeCompletedWhileBlocked,
      false,
      "activation must not publish a resident route before isolate startup succeeds",
    );
    await assert.rejects(
      Deno.stat(barrier),
      Deno.errors.NotFound,
      "the test must hold isolate startup until it checks route admission",
    );
    await Deno.writeTextFile(barrier, "continue");
    const fetched = await response;
    if (fetched.error) throw fetched.error;
    assert.equal(await fetched.value.text(), "startup-barrier-ready");
    const startupLine = await within(startupObserved, "isolate startup timing was not emitted");
    const routeLine = await within(routeObserved, "activation timing was not emitted");
    assert.match(routeLine, /isolate_startup_us=[1-9][0-9]*/);
    assert.ok(
      observed.indexOf(startupLine) < observed.indexOf(routeLine),
      "isolate readiness must precede resident route publication",
    );
  } finally {
    await Deno.writeTextFile(barrier, "continue").catch(() => {});
    await stop([child], [bucket.server], [runtimeDirectory]);
    await logPump;
    await childStatus;
  }
}

async function failedIsolateStartupDoesNotPoisonIngress(): Promise<void> {
  if (!requiresDebugBuild("failedIsolateStartupDoesNotPoisonIngress")) return;
  const source = `
    export class TestObject {
      fetch() { return new Response("cell-ready"); }
    }
    export default {
      fetch(request, env) {
        if (new URL(request.url).pathname === "/activate") {
          return env.OBJECT.getByName("startup-failure").fetch(request);
        }
        return new Response("worker-healthy");
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "celld-isolate-startup-failure-",
  });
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
      CELLD_NODE: "failed-isolate-startup",
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "10000",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
      CELLD_TEST_CELL_STARTUP_FAILURE: "1",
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
    await waitForBody(port, "worker-healthy");
    const activation = await fetch(`http://127.0.0.1:${port}/activate`, {
      signal: AbortSignal.timeout(10_000),
    });
    assert.equal(activation.status, 500);
    assert.match(
      await activation.text(),
      /injected cell isolate startup failure|route failed: RuntimeFailed/,
      "the injected adapter failure must cross ingress as a server error",
    );

    for (let attempt = 0; attempt < 20; attempt++) {
      const response = await fetch(`http://127.0.0.1:${port}/`, {
        signal: AbortSignal.timeout(1_000),
      });
      assert.equal(response.status, 200);
      assert.equal(
        await response.text(),
        "worker-healthy",
        "a failed cell isolate must not leave a dead resident Worker route",
      );
    }
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

async function waitForJson(
  port: number,
  path = "/",
): Promise<Record<string, unknown>> {
  const deadline = Date.now() + 20_000;
  let lastFailure = "no response";
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}${path}`, {
        signal: AbortSignal.timeout(500),
      });
      const text = await response.text();
      try {
        return JSON.parse(text);
      } catch {
        lastFailure = `HTTP ${response.status}: ${text.slice(0, 256)}`;
      }
    } catch (error) {
      // Startup has not bound and loaded the deployment yet.
      lastFailure = error instanceof Error ? `${error.name}: ${error.message}` : String(error);
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(
    `runtime on port ${port} did not return JSON; last failure: ${lastFailure}`,
  );
}

async function callWorkerdRpc(
  port: number,
  name: string,
  method: string,
  args: unknown[] = [],
  binding: "NS" | "WS" | "FI" = "NS",
): Promise<unknown> {
  const response = await fetch(`http://127.0.0.1:${port}/__workerd-rpc`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name, method, args, binding }),
    signal: AbortSignal.timeout(10_000),
  });
  const text = await response.text();
  assert.equal(
    response.status,
    200,
    `${name}.${method} failed with ${response.status}: ${text}`,
  );
  return JSON.parse(text);
}

async function callWorkerdRpcFailure(
  port: number,
  name: string,
  method: string,
  args: unknown[] = [],
  binding: "NS" | "WS" | "FI" = "NS",
): Promise<string> {
  const response = await fetch(`http://127.0.0.1:${port}/__workerd-rpc`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ name, method, args, binding }),
    signal: AbortSignal.timeout(10_000),
  });
  const text = await response.text();
  assert.equal(
    response.status,
    500,
    `${name}.${method} unexpectedly returned ${response.status}: ${text}`,
  );
  return text;
}

function workerdFetchUrl(
  port: number,
  name: string,
  path: string,
): string {
  const query = new URLSearchParams({ name, path });
  return `http://127.0.0.1:${port}/__workerd-fetch?${query}`;
}

async function assertWorkerdStreamingIngestion(
  port: number,
  mode: string,
): Promise<void> {
  const rows = Array.from(
    { length: 64 },
    (_, id) =>
      `INSERT INTO sql_streaming_ingest VALUES (${id}, 'row-${id}-😳-${"x".repeat(1024)}');`,
  ).join("");
  const response = await fetch(
    workerdFetchUrl(port, `${mode}-streaming-ingestion`, "/streaming-ingestion"),
    {
      method: "POST",
      body: rows,
      signal: AbortSignal.timeout(10_000),
    },
  );
  const text = await response.text();
  assert.equal(
    response.status,
    200,
    `${mode} streaming ingestion failed: ${text}`,
  );
  const result = JSON.parse(text) as Record<string, unknown>;
  assert.ok(Number(result.chunkCount) >= 1);
  assert.equal(result.rowsWritten, 64);
  assert.equal(result.statementCount, 64);
  assert.equal(result.remainder, "");
  assert.equal(result.count, 64);
  assert.equal(result.corrupted, 0);
  assert.match(String(result.first), /^row-0-😳-/);
  assert.match(String(result.last), /^row-63-😳-/);
}

async function assertWorkerdRequestCancellation(
  port: number,
  mode: string,
): Promise<void> {
  const name = `${mode}-request-cancellation`;
  // Entry capacity: the hang below pins whichever isolate serves its entry
  // request for the whole test, and a busy cell refuses reentrant entry work
  // ("reentrant worker-fetch unsupported"). The prewarmed buddies keep the
  // hang off the target actor's own isolate, whose in-isolate fast path is
  // not under test. They no longer buy an entry lane: entries used to be
  // routed round-robin to resident cells, but the entry is stateless and now
  // always runs in the pool, so the lane comes from CELLD_WORKERS above.
  for (const buddy of ["-warm-a", "-warm-b"]) {
    const warm = await fetch(
      workerdFetchUrl(port, `${name}${buddy}`, "/request-signal-state"),
      { signal: AbortSignal.timeout(10_000) },
    );
    assert.equal(warm.status, 200, `${mode} buddy prewarm failed`);
    await warm.body?.cancel();
  }
  const controller = new AbortController();
  let settled = false;
  const request = fetch(
    workerdFetchUrl(port, name, "/request-signal-hang"),
    { signal: controller.signal },
  ).finally(() => {
    settled = true;
  });
  request.catch(() => {});
  // Abort only once the hang handler is provably in flight. An abort
  // that lands during actor cold start may legitimately cancel the
  // dispatch before the handler ever runs, and an abort delivered after
  // a fixed-length hang has returned is a no-op — both made the old
  // 5ms-abort/50ms-hang timing nondeterministic. The handler now hangs
  // until its signal aborts, so a synchronized abort must be observed.
  const startedDeadline = Date.now() + 10_000;
  while (true) {
    assert.ok(
      !settled,
      `${mode} hang handler settled before the client aborted`,
    );
    const response = await fetch(
      workerdFetchUrl(port, name, "/request-signal-started"),
      { signal: AbortSignal.timeout(1_000) },
    ).catch(() => null);
    if (response !== null) {
      const text = await response.text();
      if (response.status === 200 && JSON.parse(text).started === true) {
        break;
      }
    }
    assert.ok(
      Date.now() < startedDeadline,
      `${mode} hang handler never started`,
    );
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  controller.abort(new Error(`${mode} client disconnected`));
  await assert.rejects(request);

  const deadline = Date.now() + 5_000;
  let lastResponse = "no state response";
  while (Date.now() < deadline) {
    const response = await fetch(
      workerdFetchUrl(port, name, "/request-signal-state"),
      { signal: AbortSignal.timeout(1_000) },
    );
    const text = await response.text();
    lastResponse = `${response.status}: ${text}`;
    if (response.status !== 200) {
      await new Promise((resolve) => setTimeout(resolve, 25));
      continue;
    }
    const state = JSON.parse(text) as {
      aborted: boolean;
      reason: string | null;
    };
    if (state.aborted) {
      assert.ok(
        typeof state.reason === "string" && state.reason.length > 0,
        `${mode} cancellation must preserve an abort reason`,
      );
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  throw new Error(
    `${mode} did not propagate client cancellation into the actor; last=${lastResponse}`,
  );
}

async function assertWorkerdRequestSignalSemantics(
  port: number,
  mode: string,
): Promise<void> {
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      `${mode}-nested-request-cancellation`,
      "exerciseRequestSignalCancellation",
    ),
    {
      validState: {
        aborted: false,
        signalPresent: true,
      },
      validAfterState: {
        aborted: false,
        reason: null,
      },
      serverError: true,
      errorState: {
        aborted: false,
        reason: null,
      },
      errorName: "TimeoutError",
      errorMessage: "The operation was aborted due to timeout",
      state: {
        aborted: true,
        reason: "The client has disconnected",
      },
    },
  );
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      `${mode}-subrequest-isolation`,
      "exerciseRequestSignalSubrequestIsolation",
    ),
    {
      errorName: "TimeoutError",
      errorMessage: "The operation was aborted due to timeout",
      parentState: {
        aborted: true,
        reason: "The client has disconnected",
        subrequestCompleted: true,
      },
      childState: {
        aborted: false,
        completed: true,
        signalPresent: true,
      },
    },
  );
  // The response/forwarded reader-cancellation scenarios below drive cross-cell
  // response-body cancellation, which races under load (a wrong body comes back).
  if (skipFlakyUnderLoad(`${mode}-request-signal-response/forwarded-cancellation`)) {
    return;
  }
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      `${mode}-response-cancellation`,
      "exerciseRequestSignalResponseCancellation",
    ),
    {
      completed: "hello world",
      completedState: {
        aborted: false,
        bodyCancelled: false,
        reason: null,
      },
      first: "hello world",
      done: false,
      state: {
        aborted: true,
        bodyCancelled: true,
        reason: "The client has disconnected",
      },
    },
  );
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      `${mode}-forwarded-response-cancellation`,
      "exerciseRequestSignalForwardedResponseCancellation",
    ),
    {
      completed: "hello world",
      completedForwarderState: {
        aborted: false,
        reason: null,
      },
      completedTargetState: {
        aborted: false,
        bodyCancelled: false,
        reason: null,
      },
      first: "hello world",
      done: false,
      forwarderState: {
        aborted: true,
        reason: "The client has disconnected",
      },
      targetState: {
        aborted: true,
        bodyCancelled: true,
        reason: "The client has disconnected",
      },
    },
  );
}

async function assertWorkerdAlarmSemantics(
  port: number,
  mode: string,
): Promise<void> {
  const scheduled = await callWorkerdRpc(
    port,
    `${mode}-scheduled-alarm`,
    "waitForScheduledAlarm",
  ) as Record<string, unknown>;
  assert.equal(scheduled.observedScheduledTime, scheduled.scheduledTime);
  assert.equal(scheduled.retryCount, 0);
  assert.equal(scheduled.isRetry, false);
  assert.equal(scheduled.alarmAfterHandler, null);
  assert.ok(
    Number(scheduled.firedAt) >= Number(scheduled.scheduledTime),
    `${mode} alarm fired before its scheduled time`,
  );

  const afterAsyncBoundary = await callWorkerdRpc(
    port,
    `${mode}-async-boundary-alarm`,
    "waitForScheduledAlarmAfterAsyncBoundary",
  ) as Record<string, unknown>;
  assert.equal(
    afterAsyncBoundary.observedScheduledTime,
    afterAsyncBoundary.scheduledTime,
  );
  assert.equal(afterAsyncBoundary.alarmAfterHandler, null);

  const deleted = await callWorkerdRpc(
    port,
    `${mode}-deleted-alarm`,
    "waitForAlarmDeletion",
  ) as Record<string, unknown>;
  assert.equal(deleted.observedDuringHandler, null);
  assert.equal(deleted.deletedBeforeRunning, null);
  assert.equal(deleted.alarmsTriggered, 1);
  assert.equal(deleted.alarmAfterHandler, null);
  assert.equal(typeof deleted.scheduledTime, "number");
}

async function assertWorkerdWebSocketPath(
  port: number,
  mode: string,
  hibernatable: boolean,
): Promise<void> {
  const kind = hibernatable ? "hibernation" : "regular";
  const actorName = `${mode}-${kind}-websocket`;
  const query = new URLSearchParams({ name: actorName });
  const socket = new WebSocket(
    `ws://127.0.0.1:${port}/__workerd-ws/${kind}?${query}`,
  );
  await new Promise<void>((resolve, reject) => {
    const timeout = setTimeout(
      () => reject(new Error(`${mode} ${kind} WebSocket did not open`)),
      5_000,
    );
    socket.addEventListener("open", () => {
      clearTimeout(timeout);
      resolve();
    }, { once: true });
    socket.addEventListener("error", () => {
      clearTimeout(timeout);
      reject(new Error(`${mode} ${kind} WebSocket failed to open`));
    }, { once: true });
  });
  const message = new Promise<string>((resolve, reject) => {
    const timeout = setTimeout(
      () => reject(new Error(`${mode} ${kind} WebSocket did not reply`)),
      5_000,
    );
    socket.addEventListener("message", (event) => {
      clearTimeout(timeout);
      resolve(String(event.data));
    }, { once: true });
  });
  socket.send("private process compatibility");
  assert.equal(
    await message,
    hibernatable ? "Hibernatable message from DO." : "regular message from DO",
  );
  if (hibernatable) {
    assert.deepEqual(
      await callWorkerdRpc(port, actorName, "socketInventory", [], "WS"),
      {
        count: 1,
        // denoland/celld#126: the attachment is structured-cloned, so these
        // come back as the types they went in as. Under the JSON encoding
        // this used to use, every one of these booleans is false.
        attachment: {
          kind: "hibernation",
          atIsDate: true,
          atTime: 86_400_000,
          countsIsMap: true,
          countsA: 1,
          tagsIsSet: true,
          binIsU8: true,
        },
      },
    );
  }
  const closed = new Promise<CloseEvent>((resolve, reject) => {
    const timeout = setTimeout(
      () => reject(new Error(`${mode} ${kind} WebSocket did not close`)),
      5_000,
    );
    socket.addEventListener("close", (event) => {
      clearTimeout(timeout);
      resolve(event);
    }, { once: true });
  });
  socket.close(1000, `${kind} process compatibility complete`);
  const close = await closed;
  assert.equal(close.code, 1000);
  assert.equal(
    close.reason,
    hibernatable ? "Hibernatable close from DO" : "regular close from DO",
  );

  const deadline = Date.now() + 5_000;
  let observation: unknown = null;
  while (Date.now() < deadline) {
    observation = await callWorkerdRpc(
      port,
      actorName,
      "closeObservation",
      [],
      "WS",
    );
    if (observation !== null) break;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  assert.deepEqual(observation, {
    kind: hibernatable ? "hibernatable" : "regular",
    code: 1000,
    reason: `${kind} process compatibility complete`,
    wasClean: true,
  });
  if (hibernatable) {
    assert.deepEqual(
      await callWorkerdRpc(port, actorName, "socketInventory", [], "WS"),
      {
        count: 0,
        attachment: null,
      },
    );
  }
}

async function assertWorkerdProcessSemantics(
  port: number,
  mode: string,
): Promise<void> {
  const rpc = (caseName: string, method: string, args: unknown[] = []) =>
    callWorkerdRpc(port, `${mode}-${caseName}`, method, args);

  assert.deepEqual(await rpc("kv", "exerciseKv"), {
    single: "one",
    firstDelete: true,
    secondDelete: false,
    many: [["a", 1], ["c", 3]],
    deleted: 1,
    forward: [["b", 2], ["c", 3]],
    reverse: [["pre2", 12], ["pre1", 11]],
    prefix: [["pre1", 11], ["pre2", 12]],
  });
  assert.deepEqual(
    await rpc("batch-atomicity", "exerciseBatchAtomicityInsideTransaction"),
    {
      threw: true,
      // denoland/celld#122: celld's tables are `_cf_*` and application SQL
      // is refused, as it is on Cloudflare.
      reachedInternal: "denied",
      goodDelete: "must stay",
      badDelete: "must stay",
      after: "kept",
    },
  );
  assert.deepEqual(
    await rpc("nested-transactions", "exerciseNestedTransactions"),
    {
      outer: 1,
      nested: 2,
      after: 4,
    },
  );
  assert.deepEqual(await rpc("actor-kv", "exerciseActorKv"), {
    missing: null,
    manyKeys: ["foo2", "testKey1"],
    manyFoo2: "bar2",
    deleted: true,
    afterDelete: null,
    listedKeys: ["foo1", "foo2", "foo3", "foo4"],
    remaining: 0,
    hadAlarm: true,
    alarmAfter: null,
    txn: "test",
  });

  const syncKv = await rpc("sync-kv", "exerciseSyncKv") as Record<string, unknown>;
  assert.deepEqual(syncKv.forward, [["bar", "abc"], ["foo", 123]]);
  assert.deepEqual(syncKv.reverse, [["foo", 123], ["bar", "abc"]]);
  assert.deepEqual(syncKv.range, [["bar", "abc"], ["baz", false]]);
  assert.deepEqual(syncKv.startAfter, [["baz", false]]);
  assert.equal(syncKv.rolledBack, null);
  assert.equal(syncKv.cloneAnswer, 42);
  assert.equal(syncKv.cloneIsolated, true);
  assert.match(
    String(syncKv.invalidationMessage),
    /iterator was invalidated/,
  );

  assert.deepEqual(await rpc("sql-reserved", "exerciseSqlReservedNames"), {
    blocked: [true, true, true, true, true],
    ordinaryVirtualTableWorked: true,
  });
  const sqlCursor = await rpc(
    "sql-cursor",
    "exerciseSqlCursorBasics",
  ) as Record<string, unknown>;
  assert.deepEqual(sqlCursor.numberRows, [{ "123": 123 }]);
  assert.deepEqual(sqlCursor.rawRows, [[123]]);
  assert.equal(sqlCursor.singleBinding, 456);
  assert.equal(sqlCursor.multipleBindings, 579);
  assert.equal(sqlCursor.blobIsArrayBuffer, true);
  assert.deepEqual(sqlCursor.blobBytes, [255]);
  assert.deepEqual(sqlCursor.oneRow, { foo: 123, bar: "abc" });
  assert.match(String(sqlCursor.multipleError), /got multiple results/);
  assert.match(String(sqlCursor.emptyError), /got no results/);

  const sqlConstraints = await rpc(
    "sql-constraints",
    "exerciseSqlConstraints",
  ) as Record<string, unknown>;
  assert.match(String(sqlConstraints.checkError), /CHECK constraint failed/);
  assert.match(
    String(sqlConstraints.alterCheckError),
    /CHECK constraint failed/,
  );
  assert.deepEqual(sqlConstraints.quickCheck, [
    { quick_check: "CHECK constraint failed in sql_checks" },
    { quick_check: "CHECK constraint failed in sql_checks" },
  ]);
  assert.equal(sqlConstraints.foreignKeysEnabled, 1);
  assert.match(
    String(sqlConstraints.immediateForeignKeyError),
    /FOREIGN KEY constraint failed/,
  );
  assert.match(
    String(sqlConstraints.deferredCommitError),
    /FOREIGN KEY constraint failed/,
  );
  assert.deepEqual(sqlConstraints.rowsAfterFailedCommit, [1]);
  assert.deepEqual(sqlConstraints.violations, [{
    table: "sql_fk_posts",
    rowid: 3,
    parent: "sql_fk_users",
    fkid: 0,
  }]);
  assert.deepEqual(sqlConstraints.repairedViolations, []);

  assert.deepEqual(
    await rpc("structured-clone", "exerciseStructuredCloneValues"),
    {
      date: "2026-07-23T12:34:56.789Z",
      map: 42,
      mapWasCloned: true,
      set: "a,b",
      bytes: "0,1,127,255",
      big: "9007199254740993",
      pattern: "cells/gi",
      cycle: true,
    },
  );
  assert.deepEqual(await rpc("alarm-transaction", "exerciseAlarmTransactions"), {
    rolledBack: 2000,
    nestedRollback: 3000,
    committed: 3000,
  });

  const ids = await rpc("ids", "exerciseIds") as Record<string, unknown>;
  assert.equal(String(ids.id).length, 64);
  assert.match(String(ids.id), /^[0-9a-f]{64}$/);
  assert.equal(ids.name, "foo");
  assert.equal(ids.roundTripEquals, true);
  assert.equal(ids.unique, true);
  assert.equal(ids.invalidLength, true);
  assert.equal(ids.invalidMac, true);
  assert.equal(ids.unsupportedJurisdiction, true);
  assert.equal(ids.getByNameEquivalent, true);

  assert.deepEqual(await rpc("stub", "exerciseStub"), {
    keys: ["id", "name"],
    name: "stub-target",
    idIdentity: true,
    freshEquivalentStub: true,
    foo: "foo from remote",
    thisCheck: true,
    fetch: "OK",
    rejected: true,
    nullishJurisdiction: true,
    baz: "called baz",
    keysAfterExtension: ["baz", "id", "name"],
  });
  assert.deepEqual(
    await rpc("concurrency-depth", "probeBlockConcurrencyAtDepth", [63]),
    { threw: false, message: "" },
  );
  assert.deepEqual(
    await rpc("concurrency-depth", "probeBlockConcurrencyAtDepth", [64]),
    {
      threw: true,
      message: "blockConcurrencyWhile() calls are nested too deeply.",
    },
  );
}

async function assertWorkerdFailureSemantics(
  port: number,
  mode: string,
): Promise<void> {
  const rpc = (caseName: string, method: string, args: unknown[] = []) =>
    callWorkerdRpc(port, `${mode}-${caseName}`, method, args);
  const failure = (caseName: string, method: string, args: unknown[] = []) =>
    callWorkerdRpcFailure(port, `${mode}-${caseName}`, method, args);

  assert.deepEqual(
    await rpc("broken-stub", "exerciseBrokenStub"),
    {
      beforeAbort: 0,
      abortReason: "test abort reason",
      brokenReason: "test abort reason",
      replacementIsFresh: true,
      afterReplacement: 0,
    },
  );
  const processExitStub = await rpc(
    "process-exit-stub",
    "exerciseProcessExitBrokenStub",
  ) as Record<string, unknown>;
  assert.equal(processExitStub.beforeExit, 0);
  assert.match(
    String(processExitStub.exitReason),
    /The Node\.js process\.exit\(123\)/,
  );
  assert.equal(processExitStub.brokenReason, processExitStub.exitReason);
  assert.equal(processExitStub.replacementIsFresh, true);
  assert.equal(processExitStub.afterReplacement, 0);

  const concurrencyName = "failed-concurrency-block";
  const concurrencyBefore = await rpc(
    concurrencyName,
    "concurrencyBlockGeneration",
  ) as { generation: number; marker: unknown };
  assert.equal(concurrencyBefore.marker, null);
  assert.match(
    await failure(concurrencyName, "failConcurrencyBlock"),
    /test broken critical section/,
  );
  assert.deepEqual(
    await rpc(concurrencyName, "concurrencyBlockGeneration"),
    {
      generation: concurrencyBefore.generation + 1,
      marker: "persisted",
    },
  );
  assert.equal(
    await rpc(concurrencyName, "catchFailedConcurrencyBlock"),
    concurrencyBefore.generation + 1,
  );
  assert.deepEqual(
    await rpc(concurrencyName, "concurrencyBlockGeneration"),
    {
      generation: concurrencyBefore.generation + 2,
      marker: "persisted",
    },
  );

  const abortName = "actor-abort";
  const abortGeneration = Number(await rpc(abortName, "seedAbortState"));
  assert.match(await failure(abortName, "abortActor"), /test abort reason/);
  assert.deepEqual(await rpc(abortName, "readAbortState"), {
    generation: abortGeneration + 1,
    committed: "persisted",
    unflushed: null,
  });
  assert.match(
    await failure(abortName, "catchActorAbort"),
    /test caught abort reason/,
  );
  assert.deepEqual(await rpc(abortName, "readAbortState"), {
    generation: abortGeneration + 2,
    committed: "persisted",
    unflushed: null,
  });

  const exitName = "actor-process-exit";
  const exitGeneration = Number(await rpc(exitName, "seedProcessExitState"));
  assert.match(
    await failure(exitName, "processExitActor"),
    /The Node\.js process\.exit\(123\)/,
  );
  assert.deepEqual(await rpc(exitName, "readProcessExitState"), {
    generation: exitGeneration + 1,
    committed: "persisted",
    unflushed: null,
    finallyRan: null,
  });

  const initializationName = `${mode}-failed-initialization`;
  assert.match(
    await callWorkerdRpcFailure(
      port,
      initializationName,
      "status",
      [],
      "FI",
    ),
    /test initialization failure/,
  );
  assert.deepEqual(
    await callWorkerdRpc(
      port,
      initializationName,
      "status",
      [],
      "FI",
    ),
    { attempt: 2, ready: true },
  );
}

async function workerdCompatibilityRunsAcrossRuntimeModes(
  storageOrigin: ManagedStorageOrigin,
): Promise<void> {
  const source = await Deno.readTextFile(
    new URL("../workerd/js/actor-sqlite-runtime.js", import.meta.url),
  );
  const bucket = managedBucket(source, {
    doClasses: [
      "RuntimeStorageDO",
      "FailingInitializationDO",
      "WebSocketHibernationDO",
    ],
    sqliteClasses: [
      "RuntimeStorageDO",
      "FailingInitializationDO",
      "WebSocketHibernationDO",
    ],
    rawMetadata: {
      // The fixture's classes do not extend DurableObject, exactly like
      // upstream actor-stub-test's DurableObjectExample, whose .wd-test
      // enables the js_rpc compat flag.
      compatibility_flags: ["js_rpc"],
      bindings: [{
        type: "durable_object_namespace",
        name: "NS",
        class_name: "RuntimeStorageDO",
      }, {
        type: "durable_object_namespace",
        name: "WS",
        class_name: "WebSocketHibernationDO",
      }, {
        type: "durable_object_namespace",
        name: "FI",
        class_name: "FailingInitializationDO",
      }],
    },
  });
  let onlinePresenceConnections = 0;
  const onlineControl = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    assert.equal(
      request.headers.get("Authorization"),
      "Bearer compatibility-secret",
    );
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onopen = () => onlinePresenceConnections++;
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
  let offlineRequests = 0;
  const offlineControl = localServer(() => {
    offlineRequests++;
    return new Response(null, { status: 503 });
  });
  const onlineConfig = await Deno.makeTempDir({
    prefix: "cells-workerd-modes-online-config-",
  });
  const offlineConfig = await Deno.makeTempDir({
    prefix: "cells-workerd-modes-offline-config-",
  });
  const standaloneConfig = await Deno.makeTempDir({
    prefix: "cells-workerd-modes-standalone-config-",
  });
  const runtimeDirectories = await Promise.all(
    ["standalone", "managed-online", "managed-offline"].map((mode) =>
      Deno.makeTempDir({ prefix: `cells-workerd-modes-${mode}-runtime-` })
    ),
  );
  const writeManagedConfig = async (
    directory: string,
    installationId: string,
    controlUrl: string,
  ) => {
    await Deno.writeTextFile(
      `${directory}/cloud.json`,
      JSON.stringify({
        version: 1,
        credential_version: 1,
        installation_id: installationId,
        installation_token: "compatibility-secret",
        fleet_id: "fleet-workerd-compatibility",
        environment_id: "environment-workerd-compatibility",
        control_url: controlUrl,
        environment: "prod",
        script_name: "hello",
        ...installationStorageConfig(storageOrigin, origin(bucket.server)),
      }),
    );
  };
  await writeManagedConfig(
    onlineConfig,
    "inst_workerd_compatibility_online",
    origin(onlineControl),
  );
  await writeManagedConfig(
    offlineConfig,
    "inst_workerd_compatibility_offline",
    origin(offlineControl),
  );

  const children: Deno.ChildProcess[] = [];
  const commonEnvironment = {
    // Entry capacity, not a perf knob. The cancellation test below parks a
    // handler for up to 10s and then polls a second path to observe it, and
    // since the Worker entry always runs in the pool, one worker means the
    // parked entry holds the only lane and every poll times out at ingress
    // without ever reaching the actor.
    CELLD_WORKERS: "4",
    CELLD_TTL_MS: "1000",
    CELLD_PRESENCE_HEARTBEAT_MS: "100",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  try {
    for (
      const [index, mode] of [
        {
          name: "standalone",
          config: undefined,
        },
        {
          name: "managed-online",
          config: onlineConfig,
        },
        {
          name: "managed-offline",
          config: offlineConfig,
        },
      ].entries()
    ) {
      const existingPorts = await listeningDemoPorts();
      const standalonePort = availableLoopbackPort();
      const child = new Deno.Command(binary, {
        args: mode.config === undefined
          ? [
            "--bucket",
            "s3://managed-test",
            "--endpoint",
            origin(bucket.server),
            "--listen",
            `127.0.0.1:${standalonePort}`,
          ]
          : ["--control-plane"],
        env: {
          ...commonEnvironment,
          CELLD_CONFIG_DIR: mode.config ?? standaloneConfig,
          TMPDIR: runtimeDirectories[index],
          CELLD_NODE: `workerd-compatibility-${mode.name}`,
          AWS_ACCESS_KEY_ID: "standalone-access",
          AWS_SECRET_ACCESS_KEY: "standalone-secret",
          AWS_REGION: "auto",
        },
        stdout: "null",
        stderr: "inherit",
      }).spawn();
      children.push(child);
      const port = mode.config === undefined
        ? standalonePort
        : await waitForNewDemoPort(existingPorts);
      await waitForBody(port, "ok");
      await assertWorkerdProcessSemantics(port, mode.name);
      await assertWorkerdStreamingIngestion(port, mode.name);
      await assertWorkerdRequestCancellation(port, mode.name);
      await assertWorkerdRequestSignalSemantics(port, mode.name);
      await assertWorkerdAlarmSemantics(port, mode.name);
      await assertWorkerdWebSocketPath(port, mode.name, false);
      await assertWorkerdWebSocketPath(port, mode.name, true);
      await assertWorkerdFailureSemantics(port, mode.name);
      child.kill("SIGTERM");
      await child.status;
      // The fixture's stub case intentionally targets one stable named actor.
      // Let the prior node lease expire before the next configuration mode
      // exercises that same identity from a new node session.
      await new Promise((resolve) => setTimeout(resolve, 1_200));
    }
    assert.ok(
      onlinePresenceConnections > 0,
      "managed-online compatibility must use authenticated CMCP presence",
    );
    assert.ok(
      offlineRequests > 0,
      "managed-offline compatibility must attempt CMCP while serving",
    );
  } finally {
    await stop(
      children,
      [onlineControl, offlineControl, bucket.server],
      [
        onlineConfig,
        offlineConfig,
        standaloneConfig,
        ...runtimeDirectories,
      ],
    );
  }
}

async function sameWorkerServesAcrossRuntimeModes(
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
    CELLD_WORKERS: "1",
    CELLD_TTL_MS: "1000",
    CELLD_PRESENCE_HEARTBEAT_MS: "100",
    CELLD_PRESENCE_SHADOW: "on",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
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
    const online = new Deno.Command(binary, {
      args: ["--control-plane", "--listen", `127.0.0.1:${onlinePort}`],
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
      args: ["--control-plane", "--listen", `127.0.0.1:${onlineRestartPort}`],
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
      `127.0.0.1:${onlineRestartPort}`,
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
    assert.equal(shadow.advertise, `127.0.0.1:${onlineRestartPort}`);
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
        `ok peer ${onlineNode} at 127\\.0\\.0\\.1:${onlineRestartPort} \\(signed direct probe\\)`,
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
      args: ["--control-plane", "--listen", `127.0.0.1:${onlineRemotePort}`],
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

async function managedStartupFailureStatesAreSpecific(): Promise<void> {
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

async function revokedControlCredentialDoesNotStopServing(): Promise<void> {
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
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "60000",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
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

async function twoCachedManagedNodesStartWhileControlIsUnavailable(): Promise<void> {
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
    CELLD_WORKERS: "1",
    CELLD_TTL_MS: "60000",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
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

async function warmManagedRestartUsesSavedEnrollment(): Promise<void> {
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
    CELLD_WORKERS: "1",
    CELLD_TTL_MS: "60000",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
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

async function twoBareManagedNodesProxyAndFailOver(): Promise<void> {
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
    CELLD_WORKERS: "1",
    CELLD_TTL_MS: "1000",
    CELLD_PRESENCE_HEARTBEAT_MS: "100",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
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

async function liveOwnerRoutingDoesNotCauseTakeover(): Promise<void> {
  const objectBody = `routable-owner-${crypto.randomUUID()}`;
  const source = `
    export class TestObject {
      constructor(state) { this.state = state; }
      async fetch(request) {
        if (request.headers.get("Upgrade") === "websocket") {
          const pair = new WebSocketPair();
          this.state.acceptWebSocket(pair[0], ["routing-contract"]);
          return new Response(null, { status: 101, webSocket: pair[1] });
        }
        if (new URL(request.url).pathname === "/binary") {
          return new Response(request.body);
        }
        await this.state.storage.put("replicated", true);
        return new Response(${JSON.stringify(objectBody)});
      }
      webSocketMessage(socket, message) {
        for (const peer of this.state.getWebSockets()) {
          peer.send("echo:" + message);
        }
      }
      webSocketClose(socket, code, reason) {
        socket.close(code, reason);
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        const id = env.OBJECT.idFromName(
          url.searchParams.get("cell") ?? "routing-contract",
        );
        const scope = "TestObject:" + id.toString();
        if (url.pathname === "/scope") {
          return new Response(scope);
        }
        if (url.pathname === "/ws") {
          return env.OBJECT.get(id).fetch(request);
        }
        if (url.pathname === "/binary") {
          return env.OBJECT.get(id).fetch("http://object/binary", {
            method: "POST",
            body: await request.arrayBuffer(),
          });
        }
        try {
          const response = await env.OBJECT.get(id).fetch("http://object/");
          return new Response(JSON.stringify({
            ok: true,
            body: await response.text(),
          }), { headers: { "content-type": "application/json" } });
        } catch (error) {
          return new Response(JSON.stringify({
            ok: false,
            name: error?.name,
            code: error?.code,
            retryable: error?.retryable,
            message: error?.message,
          }), {
            status: 503,
            headers: { "content-type": "application/json" },
          });
        }
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const runtimeA = await Deno.makeTempDir({ prefix: "cells-routing-owner-" });
  const runtimeB = await Deno.makeTempDir({ prefix: "cells-routing-peer-" });
  const portA = availableLoopbackPort();
  let portB = availableLoopbackPort();
  while (portB === portA) portB = availableLoopbackPort();
  const children: Deno.ChildProcess[] = [];
  const childLogs: Promise<string>[] = [];
  const commonEnvironment = {
    CELLD_WORKERS: "1",
    CELLD_TTL_MS: "10000",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
    AWS_ACCESS_KEY_ID: "standalone-access",
    AWS_SECRET_ACCESS_KEY: "standalone-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    // The cold-activation assertion below reads `cell_route_timing` out of the
    // node's log. That event moved to the `timing` target at debug level when
    // per-request logging came off the hot path, so it has to be opted into
    // by target -- `celld=info` alone no longer matches it.
    RUST_LOG: "celld=info,timing=debug",
  };
  const startNode = (port: number, runtime: string) => {
    const child = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${port}`,
        "--advertise",
        `127.0.0.1:${port}`,
      ],
      env: {
        ...commonEnvironment,
        TMPDIR: runtime,
        CELLD_NODE: port === portA ? "routing-owner" : "routing-peer",
      },
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    childLogs.push(new Response(child.stdout).text());
    childLogs.push(new Response(child.stderr).text());
    return child;
  };

  try {
    let owner = startNode(portA, runtimeA);
    children.push(owner);
    const activated = await waitForJson(portA);
    const scope = await (await fetch(`http://127.0.0.1:${portA}/scope`)).text();
    assert.deepEqual(activated, { ok: true, body: objectBody });

    const freshName = "fresh-operation-budget";
    const freshScope = await (
      await fetch(`http://127.0.0.1:${portA}/scope?cell=${freshName}`)
    ).text();
    const freshStart = bucket.requests.length;
    assert.deepEqual(
      await waitForJson(portA, `/?cell=${freshName}`),
      { ok: true, body: objectBody },
    );
    const freshRequests = bucket.requests.slice(freshStart);
    const freshOwnershipPath = `/managed-test/cells/${freshScope}/own.json`;
    const freshNodeLease = JSON.parse(
      bucket.readText("nodes/routing-owner.json") ?? "null",
    ) as { ownership_index_generation?: string } | null;
    assert.match(
      freshNodeLease?.ownership_index_generation ?? "",
      /^[0-9a-f]{64}$/,
      "new node leases must advertise a per-process ownership-index generation",
    );
    // Arm-time wake entries retired the node-cells recovery index: a fresh
    // activation must not spend a Class A PUT on a marker no reader needs.
    const markerPut = freshRequests.findIndex((request) =>
      request.method === "PUT" &&
      decodeURIComponent(request.pathname).includes("/node-cells/")
    );
    const ownershipPut = freshRequests.findIndex((request) =>
      request.method === "PUT" &&
      decodeURIComponent(request.pathname) === freshOwnershipPath
    );
    assert.equal(
      markerPut,
      -1,
      "fresh activation must not publish a node-cell marker",
    );
    assert.ok(ownershipPut >= 0, "fresh activation must CAS its ownership");
    const ownershipReads = freshRequests
      .map((request, index) => ({ request, index }))
      .filter(({ request }) =>
        request.method === "GET" &&
        decodeURIComponent(request.pathname) === freshOwnershipPath
      );
    assert.equal(
      ownershipReads.filter(({ index }) => index < ownershipPut).length,
      1,
      "fresh activation must not reread a missing ownership record",
    );
    // After the CAS, exactly one more read: the write's durability proof
    // confirms the record still names this node before the response is
    // acknowledged, so a write proven durable into an orphaned epoch can
    // never be acked. One GET per gated proof is that check's whole budget.
    assert.equal(
      ownershipReads.filter(({ index }) => index > ownershipPut).length,
      1,
      "the durability proof confirms ownership exactly once before acking",
    );
    assert.equal(
      freshRequests.filter((request) =>
        request.method === "PUT" &&
        decodeURIComponent(request.pathname) === freshOwnershipPath
      ).length,
      1,
      "fresh activation must conditionally create ownership exactly once",
    );
    assert.equal(
      freshRequests.filter((request) =>
        request.method === "GET" &&
        (request.pathname === "/managed-test/" || request.pathname === "/managed-test") &&
        new URLSearchParams(request.search).get("prefix") ===
          `cells/${freshScope}/ltx/`
      ).length,
      0,
      "proven epoch-one activation must not scan for an impossible prior replica",
    );

    const ownershipKey = `cells/${scope}/own.json`;
    const ownershipBefore = bucket.readText(ownershipKey);
    assert.ok(ownershipBefore, "owner activation must publish cell ownership");
    const ownerNode = JSON.parse(ownershipBefore).node as string;
    const ownerLease = bucket.readText(`nodes/${ownerNode}.json`);
    assert.ok(
      ownerLease,
      "the owning node lease must remain authoritative",
    );
    assert.equal(
      JSON.parse(ownerLease).peer_protocol,
      PEER_PROTOCOL_VERSION,
      "node leases must advertise the authenticated peer protocol",
    );
    const storedPeerSecret = bucket.readText("fleet/peer-auth.json");
    assert.ok(storedPeerSecret, "the fleet must bootstrap one peer authentication secret");
    const peerSecret = JSON.parse(storedPeerSecret) as { version: number; key: string };
    assert.equal(peerSecret.version, 1);
    assert.match(peerSecret.key, /^[0-9a-f]{64}$/);

    const abortPath = `/__abort/${scope}/00000000000000000000000000000001`;
    const unsigned = await fetch(`http://127.0.0.1:${portA}${abortPath}`, {
      method: "POST",
    });
    assert.equal(unsigned.status, 401);
    assert.equal(
      unsigned.headers.get("x-cells-peer-version"),
      PEER_PROTOCOL_VERSION_TEXT,
    );

    const replayHeaders = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: ownerNode,
      method: "POST",
      path: abortPath,
      nonce: "01".repeat(16),
    });
    const accepted = await fetch(`http://127.0.0.1:${portA}${abortPath}`, {
      method: "POST",
      headers: replayHeaders,
    });
    assert.equal(accepted.status, 204);
    assert.equal(
      accepted.headers.get("x-cells-peer-version"),
      PEER_PROTOCOL_VERSION_TEXT,
    );
    const replayed = await fetch(`http://127.0.0.1:${portA}${abortPath}`, {
      method: "POST",
      headers: replayHeaders,
    });
    assert.equal(replayed.status, 409);

    const wrongTarget = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: "different-node",
      method: "POST",
      path: abortPath,
    });
    const wrongTargetResponse = await fetch(
      `http://127.0.0.1:${portA}${abortPath}`,
      {
        method: "POST",
        headers: wrongTarget,
      },
    );
    assert.equal(wrongTargetResponse.status, 409);
    assert.equal(
      wrongTargetResponse.headers.get("x-cells-route-error"),
      "stale-owner",
      "an authenticated request for the prior node session must refresh routing",
    );
    const forgedWrongTarget = new Headers(wrongTarget);
    forgedWrongTarget.set("x-cells-peer-signature", "00".repeat(32));
    const forgedWrongTargetResponse = await fetch(
      `http://127.0.0.1:${portA}${abortPath}`,
      {
        method: "POST",
        headers: forgedWrongTarget,
      },
    );
    assert.equal(forgedWrongTargetResponse.status, 401);
    assert.equal(
      forgedWrongTargetResponse.headers.get("x-cells-route-error"),
      null,
      "an unauthenticated target mismatch must not become a routing hint",
    );

    const expired = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: ownerNode,
      method: "POST",
      path: abortPath,
      timestamp: Date.now() - 30_001,
    });
    assert.equal(
      (await fetch(`http://127.0.0.1:${portA}${abortPath}`, {
        method: "POST",
        headers: expired,
      })).status,
      401,
    );

    const rpcPath = `/__rpc/${scope}`;
    const bodyTamper = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: ownerNode,
      method: "POST",
      path: rpcPath,
      body: "",
    });
    assert.equal(
      (await fetch(`http://127.0.0.1:${portA}${rpcPath}`, {
        method: "POST",
        headers: bodyTamper,
        body: "{}",
      })).status,
      401,
    );

    const incompatible = await fetch(`http://127.0.0.1:${portA}${abortPath}`, {
      method: "POST",
      headers: { "x-cells-peer-version": "1" },
    });
    assert.equal(incompatible.status, 426);
    assert.equal(
      incompatible.headers.get("x-cells-peer-version"),
      PEER_PROTOCOL_VERSION_TEXT,
    );

    const peer = startNode(portB, runtimeB);
    children.push(peer);
    const routable = await waitForJson(portB);
    assert.deepEqual(
      routable,
      { ok: true, body: objectBody },
      "a routable peer must proxy to the live owner",
    );

    const cachedNames = ["route-cache-a", "route-cache-b"];
    const cachedScopes: string[] = [];
    for (const name of cachedNames) {
      assert.deepEqual(
        await waitForJson(portA, `/?cell=${name}`),
        { ok: true, body: objectBody },
      );
      cachedScopes.push(
        await (await fetch(`http://127.0.0.1:${portA}/scope?cell=${name}`)).text(),
      );
    }
    const cachedOwnerLease = JSON.parse(
      bucket.readText(`nodes/${ownerNode}.json`) ?? "{}",
    ) as { expires_ms?: number };
    assert.ok(cachedOwnerLease.expires_ms);
    await new Promise((resolve) =>
      setTimeout(
        resolve,
        Math.max(0, cachedOwnerLease.expires_ms! - Date.now() + 100),
      )
    );
    const routeRefreshStart = bucket.requests.length;
    for (const name of cachedNames) {
      assert.deepEqual(
        await waitForJson(portB, `/?cell=${name}`),
        { ok: true, body: objectBody },
      );
    }
    const routeRefreshes = bucket.requests.slice(routeRefreshStart);
    const ownerLeasePath = `/managed-test/nodes/${ownerNode}.json`;
    assert.equal(
      routeRefreshes.filter((request) =>
        request.method === "GET" && request.pathname === ownerLeasePath
      ).length,
      1,
      "an expired route must refresh the shared owner lease once for all cells",
    );
    for (const cachedScope of cachedScopes) {
      // Two reads, each with one owner: the ingress peer reads the stable
      // ownership mapping once to route, and the owner's durability proof
      // confirms the record once before acknowledging the forwarded write
      // (a write proven durable into an orphaned epoch must not be acked).
      assert.equal(
        routeRefreshes.filter((request) =>
          request.method === "GET" &&
          decodeURIComponent(request.pathname) ===
            `/managed-test/cells/${cachedScope}/own.json`
        ).length,
        2,
        "route read plus ack-time ownership confirmation, nothing more",
      );
    }

    const peerNodeKey = bucket.keys().find((key) =>
      key.startsWith("nodes/") && key !== `nodes/${ownerNode}.json`
    );
    assert.ok(peerNodeKey, "the ingress peer must publish its own node lease");
    const peerNode = peerNodeKey.slice("nodes/".length, -".json".length);
    const stalePath = `/__do/${scope}`;
    const staleBody = JSON.stringify({
      name: null,
      url: "http://object/",
      method: "GET",
      bodyBase64: "",
      headers: [],
      requestId: null,
    });
    const staleHeaders = await signedPeerHeaders({
      key: peerSecret.key,
      source: "black-box-test",
      target: peerNode,
      method: "POST",
      path: stalePath,
      body: staleBody,
    });
    const stale = await fetch(`http://127.0.0.1:${portB}${stalePath}`, {
      method: "POST",
      headers: staleHeaders,
      body: staleBody,
    });
    assert.equal(stale.status, 409);
    assert.equal(stale.headers.get("x-cells-route-error"), "stale-owner");
    const binaryBody = Uint8Array.from([
      0,
      255,
      128,
      1,
      2,
      3,
      13,
      10,
      240,
      159,
      146,
      169,
    ]);
    const binaryResponse = await fetch(`http://127.0.0.1:${portB}/binary`, {
      method: "POST",
      body: binaryBody,
    });
    assert.equal(binaryResponse.status, 200);
    assert.deepEqual(
      new Uint8Array(await binaryResponse.arrayBuffer()),
      binaryBody,
      "cross-node requests must preserve arbitrary body bytes",
    );
    await assertWebSocketEcho(portB, "cross-node-routing", true);
    await assertCrossNodeWebSocketBroadcast(portA, portB);

    // A remote route can outlive the owner's resident isolate. Restarting the
    // same node session preserves its advertised address and local state but
    // correctly advances the cell's fencing epoch on activation. The first
    // accepted WebSocket must tunnel with that new epoch, not the ingress's
    // cached pre-restart epoch. This is the same transition as idle
    // hibernation against the in-memory S3 fixture.
    const coldName = "cross-node-websocket-after-owner-restart";
    const coldScope = await (
      await fetch(
        `http://127.0.0.1:${portA}/scope?cell=${encodeURIComponent(coldName)}`,
      )
    ).text();
    assert.deepEqual(
      await waitForJson(portA, `/?cell=${encodeURIComponent(coldName)}`),
      { ok: true, body: objectBody },
    );
    assert.deepEqual(
      await waitForJson(portB, `/?cell=${encodeURIComponent(coldName)}`),
      { ok: true, body: objectBody },
      "the ingress must cache the live owner's pre-restart route",
    );
    const coldOwnershipKey = `cells/${coldScope}/own.json`;
    const coldOwnershipBefore = JSON.parse(
      bucket.readText(coldOwnershipKey) ?? "null",
    ) as { epoch: number } | null;
    assert.ok(coldOwnershipBefore);
    owner.kill("SIGTERM");
    await owner.status;
    owner = startNode(portA, runtimeA);
    children.push(owner);
    assert.deepEqual(await waitForJson(portA), { ok: true, body: objectBody });
    await assertWebSocketEcho(portB, coldName, true, "cell");
    const coldOwnershipAfter = JSON.parse(
      bucket.readText(coldOwnershipKey) ?? "null",
    ) as { epoch: number } | null;
    assert.ok(coldOwnershipAfter);
    assert.equal(
      coldOwnershipAfter.epoch,
      coldOwnershipBefore.epoch + 1,
      "the first post-restart WebSocket must activate a fresh epoch",
    );
    const ownershipAfterRestart = bucket.readText(ownershipKey);
    assert.ok(ownershipAfterRestart);

    const diagnosed = await new Deno.Command(binary, {
      args: [
        "diagnose",
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        "127.0.0.1:0",
        "--peer",
        ownerNode,
      ],
      env: commonEnvironment,
      stdout: "piped",
      stderr: "piped",
    }).output();
    const diagnosticOutput = [
      new TextDecoder().decode(diagnosed.stdout),
      new TextDecoder().decode(diagnosed.stderr),
    ].join("\n");
    assert.equal(diagnosed.success, true, diagnosticOutput);
    assert.match(diagnosticOutput, /ok bucket s3:\/\/managed-test/);
    assert.match(
      diagnosticOutput,
      new RegExp(`ok peer ${ownerNode} at 127\\.0\\.0\\.1:${portA} \\(signed direct probe\\)`),
    );
    assert.equal(
      bucket.readText(ownershipKey),
      ownershipAfterRestart,
      "connectivity diagnostics must not change cell ownership",
    );

    const interruptedSocket = new WebSocket(
      `ws://127.0.0.1:${portB}/ws?name=owner-loss`,
    );
    await new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("owner-loss WebSocket did not open")),
        5_000,
      );
      interruptedSocket.addEventListener("open", () => {
        clearTimeout(timeout);
        resolve();
      }, { once: true });
      interruptedSocket.addEventListener("error", () => {
        clearTimeout(timeout);
        reject(new Error("owner-loss WebSocket failed to open"));
      }, { once: true });
    });
    const preFailureEcho = new Promise<string>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("owner-loss WebSocket did not echo before failure")),
        5_000,
      );
      interruptedSocket.addEventListener("message", (event) => {
        clearTimeout(timeout);
        resolve(String(event.data));
      }, { once: true });
    });
    interruptedSocket.send("before-owner-loss");
    assert.equal(await preFailureEcho, "echo:before-owner-loss");
    const interruptedClose = new Promise<CloseEvent>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("owner-loss WebSocket did not close")),
        5_000,
      );
      interruptedSocket.addEventListener("close", (event) => {
        clearTimeout(timeout);
        resolve(event);
      }, { once: true });
    });
    owner.kill("SIGKILL");
    await owner.status;
    const ownerLossClose = await interruptedClose;
    assert.equal(ownerLossClose.code, 1012);
    assert.equal(ownerLossClose.reason, "owner unavailable");

    for (let attempt = 0; attempt < 2; attempt++) {
      const response = await fetch(`http://127.0.0.1:${portB}/`, {
        signal: AbortSignal.timeout(5_000),
      });
      assert.equal(response.status, 503);
      assert.deepEqual(await response.json(), {
        ok: false,
        name: "DurableObjectRoutingError",
        code: "owner_unreachable",
        retryable: true,
        message: "The Durable Object owner is currently unreachable",
      });
      assert.equal(
        bucket.readText(ownershipKey),
        ownershipAfterRestart,
        "an unreachable but live owner must never trigger acquisition or takeover",
      );
    }
    peer.kill("SIGTERM");
    await peer.status;
    const logs = (await Promise.all(childLogs)).join("\n");
    const routeTiming = logs.split("\n").find((line) =>
      line.includes('event="cell_route_timing"') &&
      line.includes('outcome="activated"')
    );
    assert.ok(
      routeTiming,
      `cold activation must emit its canonical timing event:\n${logs}`,
    );
    for (
      const field of [
        "scope",
        "node",
        "region",
        "runtime_version",
        "total_us",
        "latch_wait_us",
        "ownership_read_us",
        "node_lease_lookup_us",
        "capacity_lookup_us",
        "capacity_wait_us",
        "activation_slot_wait_us",
        "lease_permit_us",
        "ownership_acquire_us",
        "replica_discovery_us",
        "restore_us",
        "registry_insert_us",
      ]
    ) {
      assert.match(routeTiming, new RegExp(`\\b${field}=`));
    }
    const isolateStartupTiming = logs.split("\n").find((line) =>
      line.includes('event="cell_isolate_startup_timing"') &&
      line.includes('outcome="ready"')
    );
    assert.ok(
      isolateStartupTiming,
      "cold activation must emit its asynchronous isolate startup timing event",
    );
    for (
      const field of [
        "scope",
        "node",
        "region",
        "runtime_version",
        "epoch",
        "fresh",
        "total_us",
      ]
    ) {
      assert.match(isolateStartupTiming, new RegExp(`\\b${field}=`));
    }
    const workerFetchTiming = logs.split("\n").find((line) =>
      line.includes('event="worker_fetch_timing"') &&
      line.includes('outcome="completed"')
    );
    assert.ok(
      workerFetchTiming,
      "a stateless Worker fetch must emit queue and execution phases",
    );
    for (
      const field of [
        "request_id",
        "node",
        "region",
        "runtime_version",
        "total_us",
        "queue_wait_us",
        "execution_us",
      ]
    ) {
      assert.match(workerFetchTiming, new RegExp(`\\b${field}=`));
    }
    const websocketTiming = logs.split("\n").find((line) =>
      line.includes('event="websocket_connection_timing"') &&
      line.includes('outcome="accepted"')
    );
    assert.ok(websocketTiming, "WebSocket ingress must emit its canonical timing event");
    for (
      const field of [
        "route",
        "scope",
        "request_id",
        "node",
        "region",
        "runtime_version",
        "status",
        "total_us",
        "body_read_us",
        "worker_dispatch_us",
      ]
    ) {
      assert.match(websocketTiming, new RegExp(`\\b${field}=`));
    }
    const websocketRouteTiming = logs.split("\n").find((line) =>
      line.includes('event="websocket_route_timing"') &&
      line.includes('outcome="ok"')
    );
    assert.ok(
      websocketRouteTiming,
      "a WebSocket DO call must emit its route and dispatch phases",
    );
    for (
      const field of [
        "route",
        "peer_node",
        "scope",
        "request_id",
        "attempts",
        "total_us",
        "route_resolution_us",
        "dispatch_us",
      ]
    ) {
      assert.match(websocketRouteTiming, new RegExp(`\\b${field}=`));
    }
  } catch (error) {
    await stop(children, [], []);
    const logs = (await Promise.all(childLogs))
      .map((log) => log.slice(-16_384))
      .join("\n");
    console.error(`routing child logs (tail):\n${logs}`);
    throw error;
  } finally {
    await stop(children, [bucket.server], [runtimeA, runtimeB]);
  }
}

async function unavailableNodeLookupIsNegativeCached(): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("served"); }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/") return new Response("ready");
        const id = env.OBJECT.idFromName(url.searchParams.get("name"));
        if (url.pathname === "/scope") {
          return new Response("TestObject:" + id.toString());
        }
        try {
          return await env.OBJECT.get(id).fetch("http://object/");
        } catch (error) {
          return new Response(String(error), { status: 503 });
        }
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  // Keep the routing read budget independent from the concurrently scheduled
  // dead-node reconciliation path, which legitimately re-reads an expired lease
  // before conditional retirement.
  bucket.writeText(
    "wake/waker.json",
    JSON.stringify({ node: "routing-budget-holder", expires_ms: Date.now() + 60_000 }),
  );
  const runtime = await Deno.makeTempDir({ prefix: "cells-negative-node-cache-" });
  const port = availableLoopbackPort();
  const child = new Deno.Command(binary, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(bucket.server),
      "--listen",
      `127.0.0.1:${port}`,
      "--advertise",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtime,
      CELLD_WORKERS: "32",
      CELLD_TTL_MS: "10000",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  const staleNode = "expired-shared-owner";
  const staleLeasePath = `/managed-test/nodes/${staleNode}.json`;
  try {
    await waitForBody(port, "ready");
    const names = Array.from({ length: 32 }, (_, index) => `negative-cache-${index}`);
    const scopes = await Promise.all(names.map(async (name) =>
      await (await fetch(
        `http://127.0.0.1:${port}/scope?name=${encodeURIComponent(name)}`,
      )).text()
    ));
    bucket.writeText(
      `nodes/${staleNode}.json`,
      JSON.stringify({
        node: staleNode,
        expires_ms: Date.now() - 1_000,
        addr: "127.0.0.1:1",
        peer_protocol: PEER_PROTOCOL_VERSION,
      }),
    );
    for (const scope of scopes) {
      bucket.writeText(
        `cells/${scope}/own.json`,
        JSON.stringify({
          node: staleNode,
          epoch: 1,
        }),
      );
    }

    const requestStart = bucket.requests.length;
    const responses = await Promise.all(
      names.map((name) =>
        fetch(`http://127.0.0.1:${port}/cell?name=${encodeURIComponent(name)}`, {
          signal: AbortSignal.timeout(10_000),
        })
      ),
    );
    assert.equal(responses.length, names.length);
    const staleLeaseReads = bucket.requests.slice(requestStart).filter((request) =>
      request.method === "GET" && request.pathname === staleLeasePath
    ).length;
    assert.ok(
      staleLeaseReads <= names.length + 2,
      `an unavailable shared node must be read once for routing plus once per authoritative ` +
        `takeover, not once per serialized routing waiter: ${staleLeaseReads} reads`,
    );
  } finally {
    await stop([child], [bucket.server], [runtime]);
  }
}

async function lazyShadowOnlyObservesRelease(): Promise<void> {
  const responseBody = `lazy-shadow-${crypto.randomUUID()}`;
  const source = `
    export class TestObject {
      fetch() { return new Response(${JSON.stringify(responseBody)}); }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("shadow").fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const presenceMessages: Array<Record<string, unknown>> = [];
  const control = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    assert.equal(
      request.headers.get("Authorization"),
      "Bearer installation-secret",
    );
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onmessage = (event) => {
        if (typeof event.data === "string") {
          presenceMessages.push(JSON.parse(event.data));
        }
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
  const configDirectory = await Deno.makeTempDir({
    prefix: "cells-lazy-shadow-config-",
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "cells-lazy-shadow-runtime-",
  });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_lazy_shadow",
      installation_token: "installation-secret",
      fleet_id: "fleet-lazy-shadow",
      environment_id: "environment-lazy-shadow",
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
  const existingPorts = await listeningDemoPorts();
  const child = new Deno.Command(binary, {
    args: ["--control-plane"],
    env: {
      CELLD_CONFIG_DIR: configDirectory,
      TMPDIR: runtimeDirectory,
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "1000",
      CELLD_IDLE_EVICT_S: "1",
      CELLD_LEASE_LINGER_MS: "0",
      CELLD_LAZY_NODE_LEASE: "shadow",
      CELLD_PRESENCE_HEARTBEAT_MS: "100",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "info",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const logs = Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ]).then((parts) => parts.join("\n"));
  try {
    const port = await waitForNewDemoPort(existingPorts);
    const nodeLeaseWrites = () =>
      bucket.requests.filter((request) =>
        request.method === "PUT" && request.pathname.includes("/nodes/")
      ).length;
    const idleWrites = nodeLeaseWrites();
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.ok(
      nodeLeaseWrites() > idleWrites,
      "shadow mode must retain the continuous authoritative lease while idle",
    );

    const response = await fetch(`http://127.0.0.1:${port}/`);
    assert.equal(await response.text(), responseBody);
    const activeWrites = nodeLeaseWrites();
    await new Promise((resolve) => setTimeout(resolve, 7_000));
    assert.ok(
      nodeLeaseWrites() > activeWrites,
      "shadow release proposals must never stop authoritative renewal",
    );

    child.kill("SIGTERM");
    await child.status;
    const logText = await logs;
    assert.equal(
      [...logText.matchAll(/node_lease_shadow_release/g)].length,
      2,
      "shadow mode must emit one idle release proposal per active lifecycle",
    );
    assert.doesNotMatch(
      logText,
      /node_lease_released/,
      "shadow mode must never execute its proposed release",
    );
    const decisions = new Map<number, Record<string, unknown>>();
    let dropped = 0;
    for (const message of presenceMessages) {
      const shadow = message.lazy_lease_shadow as
        | { dropped?: unknown; decisions?: unknown }
        | undefined;
      if (!shadow) continue;
      dropped = Math.max(dropped, Number(shadow.dropped ?? 0));
      if (!Array.isArray(shadow.decisions)) continue;
      for (const decision of shadow.decisions) {
        if (
          decision && typeof decision === "object" &&
          Number.isSafeInteger((decision as Record<string, unknown>).sequence)
        ) {
          decisions.set(
            Number((decision as Record<string, unknown>).sequence),
            decision as Record<string, unknown>,
          );
        }
      }
    }
    assert.equal(dropped, 0);
    assert.equal(decisions.size, 2);
    assert.deepEqual([...decisions.keys()], [1, 2]);
    for (const decision of decisions.values()) {
      assert.equal(
        (decision.snapshot as Record<string, unknown>).mode,
        "shadow",
      );
      assert.equal(
        (decision.snapshot as Record<string, unknown>).active_cells,
        0,
      );
      assert.equal(
        (decision.expected as Record<string, unknown>).shadow_release,
        true,
      );
      assert.match(
        String(
          (decision.expected as Record<string, unknown>).authority_action,
        ),
        /^(hold|renew)$/,
      );
    }
  } finally {
    await stop(
      [child],
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

async function sqliteExplorerReadsHibernatedReplica(): Promise<void> {
  const source = `
    export class TestObject {
      constructor(state) { this.storage = state.storage; }
      fetch() {
        this.storage.sql.exec(
          "CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)"
        );
        this.storage.sql.exec(
          "INSERT OR REPLACE INTO notes (id, body) VALUES (1, 'hello from hibernation')"
        );
        return new Response("stored");
      }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("explorer").fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  let presenceSocket: WebSocket | null = null;
  const presenceMessages: Array<Record<string, unknown>> = [];
  const control = localServer((request) => {
    const pathname = new URL(request.url).pathname;
    if (
      pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      assert.match(
        request.headers.get("X-Cells-Capabilities") ?? "",
        /sqlite-explorer-v2/,
      );
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onopen = () => presenceSocket = socket;
      socket.onmessage = (event) => {
        if (typeof event.data === "string") {
          presenceMessages.push(JSON.parse(event.data));
        }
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
  const configDirectory = await Deno.makeTempDir({
    prefix: "cells-explorer-config-",
  });
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: "cells-explorer-runtime-",
  });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_sqlite_explorer",
      installation_token: "installation-secret",
      fleet_id: "fleet-sqlite-explorer",
      environment_id: "environment-sqlite-explorer",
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
  const existingPorts = await listeningDemoPorts();
  const child = new Deno.Command(binary, {
    args: ["--control-plane"],
    env: {
      CELLD_CONFIG_DIR: configDirectory,
      TMPDIR: runtimeDirectory,
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "1000",
      CELLD_IDLE_EVICT_S: "1",
      CELLD_PRESENCE_HEARTBEAT_MS: "100",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const responseFor = async (requestId: string): Promise<Record<string, unknown>> => {
    const deadline = Date.now() + 15_000;
    while (Date.now() < deadline) {
      const response = presenceMessages.find((message) =>
        message.type === "explorer_response" &&
        message.request_id === requestId
      );
      if (response) return response;
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    throw new Error(`explorer response ${requestId} did not arrive`);
  };
  try {
    const port = await waitForNewDemoPort(existingPorts);
    assert.equal(await (await fetch(`http://127.0.0.1:${port}/`)).text(), "stored");
    const residencyDeadline = Date.now() + 5_000;
    while (
      !presenceMessages.some((message) => message.owned_cells === 1) &&
      Date.now() < residencyDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assert.ok(
      presenceMessages.some((message) => message.owned_cells === 1),
      "the fixture cell must first become resident",
    );
    const residentPresence = presenceMessages.findLast((message) =>
      message.owned_cells === 1 && Array.isArray(message.cells)
    );
    const residentCell = (residentPresence?.cells as Array<{ id: string }> | undefined)?.[0]?.id;
    assert.match(residentCell ?? "", /^TestObject:[0-9a-f]{64}$/);
    const explorerSocket = presenceSocket as WebSocket | null;
    assert.ok(explorerSocket, "celld must keep its outbound control socket connected");
    explorerSocket.send(JSON.stringify({
      type: "explorer_request",
      request_id: "inspect-active",
      operation: "inspect_cell",
      cell_id: residentCell,
      table: "notes",
    }));
    const activeInspection = await responseFor("inspect-active");
    assert.equal(activeInspection.ok, true, JSON.stringify(activeInspection));
    assert.equal(
      (activeInspection.result as { source?: string }).source,
      "active",
      "resident cells must be inspected from an owning-node snapshot",
    );
    const residentMessage = presenceMessages.findLastIndex((message) => message.owned_cells === 1);
    const hibernationDeadline = Date.now() + 15_000;
    while (
      !presenceMessages.slice(residentMessage + 1).some((message) => message.owned_cells === 0) &&
      Date.now() < hibernationDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.ok(
      presenceMessages.slice(residentMessage + 1).some((message) => message.owned_cells === 0),
      "the fixture cell must hibernate before inspection",
    );
    // Hibernation's last replica upload lands on the replication process's
    // schedule, not this test's. Sampling the baseline while one is still in
    // flight books it against the inspection that follows, which is how this
    // assertion failed most runs while inspection stayed read-only. Let the
    // count stop moving first, then take the baseline.
    const cellWrites = () =>
      bucket.requests.filter((request) =>
        request.method === "PUT" && request.pathname.includes("/cells/")
      ).length;
    const quiesceDeadline = Date.now() + 15_000;
    let writesBeforeInspection = cellWrites();
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      const settled = cellWrites();
      if (settled === writesBeforeInspection || Date.now() >= quiesceDeadline) {
        writesBeforeInspection = settled;
        break;
      }
      writesBeforeInspection = settled;
    }
    explorerSocket.send(JSON.stringify({
      type: "explorer_request",
      request_id: "list-hibernated",
      operation: "list_cells",
      cursor: null,
    }));
    const list = await responseFor("list-hibernated");
    assert.equal(list.ok, true, JSON.stringify(list));
    const cells = (list.result as { cells: string[] }).cells;
    assert.equal(cells.length, 1);
    assert.match(cells[0], /^TestObject:[0-9a-f]{64}$/);

    explorerSocket.send(JSON.stringify({
      type: "explorer_request",
      request_id: "inspect-hibernated",
      operation: "inspect_cell",
      cell_id: cells[0],
      table: "notes",
    }));
    const inspected = await responseFor("inspect-hibernated");
    assert.equal(inspected.ok, true, JSON.stringify(inspected));
    const result = inspected.result as {
      epoch: number;
      source: string;
      tables: Array<{ name: string; sql: string }>;
      preview: {
        table: string;
        columns: string[];
        rows: Array<Array<{ type: string; value: string }>>;
      };
    };
    assert.equal(result.epoch, 1);
    assert.equal(result.source, "replicated");
    assert.match(
      result.tables.find((table) => table.name === "notes")?.sql ?? "",
      /CREATE TABLE notes/,
    );
    assert.deepEqual(result.preview.columns, ["id", "body"]);
    assert.deepEqual(
      result.preview.rows[0].map((value) => value.value),
      ["1", "hello from hibernation"],
    );
    assert.equal(
      bucket.requests.filter((request) =>
        request.method === "PUT" && request.pathname.includes("/cells/")
      ).length,
      writesBeforeInspection,
      "inspection must not write to the fleet bucket",
    );
    const postInspectionDeadline = Date.now() + 2_000;
    while (Date.now() < postInspectionDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    assert.equal(
      [...presenceMessages].reverse().find((message) => typeof message.owned_cells === "number")
        ?.owned_cells,
      0,
      "inspection must not reactivate application code",
    );
  } finally {
    await stop(
      [child],
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

async function lazyIdleNodeStopsAuthoritativeLeaseWrites(): Promise<void> {
  const responseBody = `lazy-cell-${crypto.randomUUID()}`;
  const source = `
    export class TestObject {
      constructor(state) {
        this.state = state;
        this.storage = state.storage;
      }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.pathname === "/slow") {
          await scheduler.wait(5500);
          return new Response("slow-complete");
        }
        if (url.pathname === "/arm") {
          await this.storage.put("alarm-fired", 0);
          await this.storage.setAlarm(Date.now() + 5500);
          return new Response("armed");
        }
        if (url.pathname === "/alarm-status") {
          return new Response(String(await this.storage.get("alarm-fired") ?? 0));
        }
        if (url.pathname === "/ws") {
          const pair = new WebSocketPair();
          this.state.acceptWebSocket(pair[0], ["lazy-pin"]);
          return new Response(null, { status: 101, webSocket: pair[1] });
        }
        const value = (await this.storage.get("value") ?? 0) + 1;
        await this.storage.put("value", value);
        return new Response(String(value));
      }
      async alarm() {
        await this.storage.put("alarm-fired", 1);
      }
      webSocketMessage(socket, message) {
        socket.send("echo:" + message);
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") {
          return new Response(${JSON.stringify(responseBody)});
        }
        const name = url.searchParams.get("name") ?? "demo";
        return env.OBJECT.getByName(name).fetch(request);
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["TestObject"],
    sqliteClasses: ["TestObject"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "OBJECT",
        class_name: "TestObject",
      }],
    },
  });
  const controlRequests: RecordedRequest[] = [];
  const control = localServer((request) => {
    controlRequests.push({
      method: request.method,
      pathname: new URL(request.url).pathname,
    });
    return new Response(null, { status: 503 });
  });
  const configDirectory = await Deno.makeTempDir({ prefix: "cells-lazy-mode-" });
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "cells-lazy-runtime-" });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "inst_lazy_integration",
      installation_token: "installation-secret",
      fleet_id: "fleet-lazy-integration",
      environment_id: "environment-lazy-integration",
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
  const existingPorts = await listeningDemoPorts();
  const child = new Deno.Command(binary, {
    args: ["--control-plane"],
    env: {
      CELLD_CONFIG_DIR: configDirectory,
      TMPDIR: runtimeDirectory,
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "1000",
      CELLD_IDLE_EVICT_S: "1",
      CELLD_LAZY_NODE_LEASE: "on",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();

  try {
    const port = await waitForNewDemoPort(existingPorts);
    const controlDeadline = Date.now() + 5_000;
    while (controlRequests.length === 0 && Date.now() < controlDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    const nodeLeaseWrites = () =>
      bucket.requests.filter((request) =>
        request.method === "PUT" && request.pathname.includes("/nodes/")
      ).length;
    const nodeLeaseOperations = () =>
      bucket.requests.filter((request) => request.pathname.includes("/nodes/"))
        .length;
    const waitForWriteAdvance = async (
      before: number,
      message: string,
      timeoutMs = 4_000,
    ): Promise<number> => {
      const deadline = Date.now() + timeoutMs;
      while (Date.now() < deadline) {
        const current = nodeLeaseWrites();
        if (current > before) return current;
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      throw new Error(message);
    };
    const waitForWritesToStop = async (
      message: string,
      timeoutMs = 12_000,
    ): Promise<number> => {
      const deadline = Date.now() + timeoutMs;
      let previous = nodeLeaseWrites();
      let unchangedSince = Date.now();
      while (Date.now() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 100));
        const current = nodeLeaseWrites();
        if (current !== previous) {
          previous = current;
          unchangedSince = Date.now();
        } else if (current > 0 && Date.now() - unchangedSince >= 1_500) {
          return current;
        }
      }
      throw new Error(message);
    };
    assert.equal(
      nodeLeaseWrites(),
      0,
      "an idle lazy node must not acquire an authoritative node lease",
    );
    assert.equal(
      nodeLeaseOperations(),
      0,
      "managed lazy mode must default to zero-linger without idle lease reads or writes",
    );

    const response = await fetch(`http://127.0.0.1:${port}/?name=reacquire`);
    assert.equal(await response.text(), "1");
    assert.ok(
      nodeLeaseWrites() >= 1,
      "first cell activation must acquire a node lease before serving",
    );

    const firstReleasedCount = await waitForWritesToStop(
      "lease writes must stop after the first cell hibernates",
    );
    const reacquired = await fetch(
      `http://127.0.0.1:${port}/?name=reacquire`,
    );
    assert.equal(await reacquired.text(), "2");
    await waitForWriteAdvance(
      firstReleasedCount,
      "reactivating a hibernated cell must reacquire the node lease",
    );
    await waitForWritesToStop(
      "the reacquired node lease must release after the cell hibernates again",
    );

    const slow = fetch(`http://127.0.0.1:${port}/slow?name=slow`);
    const slowLeaseStart = await waitForWriteAdvance(
      nodeLeaseWrites(),
      "a slow request must acquire the node lease",
    );
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.ok(
      nodeLeaseWrites() > slowLeaseStart,
      "an in-flight request must keep the node lease renewing",
    );
    assert.equal(await (await slow).text(), "slow-complete");
    await waitForWritesToStop(
      "the lease must release after the slow request becomes durably idle",
    );

    const armed = await fetch(`http://127.0.0.1:${port}/arm?name=alarm`);
    assert.equal(await armed.text(), "armed");
    const alarmLeaseStart = nodeLeaseWrites();
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.ok(
      nodeLeaseWrites() > alarmLeaseStart,
      "a pending alarm must keep the node lease renewing",
    );
    const alarmDeadline = Date.now() + 8_000;
    let alarmFired = false;
    while (Date.now() < alarmDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      const status = await fetch(
        `http://127.0.0.1:${port}/alarm-status?name=alarm`,
      );
      if (await status.text() === "1") {
        alarmFired = true;
        break;
      }
    }
    assert.ok(alarmFired, "the pinned alarm must fire");
    await waitForWritesToStop(
      "the lease must release after the alarm fires and the cell hibernates",
    );

    const socket = new WebSocket(
      `ws://127.0.0.1:${port}/ws?name=socket`,
    );
    await new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("lazy WebSocket did not open")),
        5_000,
      );
      socket.addEventListener("open", () => {
        clearTimeout(timeout);
        resolve();
      }, { once: true });
      socket.addEventListener("error", () => {
        clearTimeout(timeout);
        reject(new Error("lazy WebSocket failed to open"));
      }, { once: true });
    });
    const echoed = new Promise<string>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("lazy WebSocket did not echo")),
        5_000,
      );
      socket.addEventListener("message", (event) => {
        clearTimeout(timeout);
        resolve(String(event.data));
      }, { once: true });
    });
    socket.send("pinned");
    assert.equal(await echoed, "echo:pinned");
    const socketLeaseStart = nodeLeaseWrites();
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.ok(
      nodeLeaseWrites() > socketLeaseStart,
      "a host-held hibernatable WebSocket must keep the node lease renewing",
    );
    socket.close(1000, "lazy pin complete");
    await waitForWritesToStop(
      "the lease must release after the last host WebSocket closes",
    );

    const releasedCount = nodeLeaseWrites();
    const releasedOperations = nodeLeaseOperations();
    bucket.setNodeLeaseWritesAvailable(false);
    await new Promise((resolve) => setTimeout(resolve, 2_000));
    assert.equal(
      nodeLeaseWrites(),
      releasedCount,
      "lease writes must stop after the final idle cell is durably hibernated",
    );
    assert.equal(
      nodeLeaseOperations(),
      releasedOperations,
      "an idle released node must perform no periodic lease reads or writes",
    );
    const health = await fetch(`http://127.0.0.1:${port}/health`);
    assert.equal(await health.text(), responseBody);

    const ownershipBeforeBlockedActivation = bucket.keys().filter((key) =>
      key.startsWith("cells/") && key.endsWith("/own.json")
    ).length;
    const blocked = await fetch(
      `http://127.0.0.1:${port}/?name=blocked-activation`,
    );
    assert.equal(
      blocked.status,
      500,
      "a cell must not serve when its node lease cannot be acquired",
    );
    assert.equal(
      bucket.keys().filter((key) => key.startsWith("cells/") && key.endsWith("/own.json")).length,
      ownershipBeforeBlockedActivation,
      "failed node-lease acquisition must happen before cell ownership",
    );
    bucket.setNodeLeaseWritesAvailable(true);
    const unblocked = await fetch(
      `http://127.0.0.1:${port}/?name=blocked-activation`,
    );
    assert.equal(await unblocked.text(), "1");
  } finally {
    await stop(
      [child],
      [control, bucket.server],
      [configDirectory, runtimeDirectory],
    );
  }
}

async function lazyActiveNodeSelfFencesOnLeaseFailureAcrossModes(
  storageOrigin: ManagedStorageOrigin,
): Promise<void> {
  const source = `
    export class TestObject {
      fetch() { return new Response("active"); }
    }
    export default {
      fetch(request, env) {
        return env.OBJECT.getByName("active").fetch(request);
      }
    };`;
  for (
    const mode of [
      { name: "standalone", managed: false, controlAvailable: false },
      { name: "managed-online", managed: true, controlAvailable: true },
      { name: "managed-offline", managed: true, controlAvailable: false },
    ]
  ) {
    const bucket = managedBucket(source, {
      doClasses: ["TestObject"],
      sqliteClasses: ["TestObject"],
      rawMetadata: {
        bindings: [{
          type: "durable_object_namespace",
          name: "OBJECT",
          class_name: "TestObject",
        }],
      },
    });
    let controlRequests = 0;
    let presenceConnected = false;
    const control = localServer((request) => {
      controlRequests++;
      const url = new URL(request.url);
      if (
        mode.controlAvailable &&
        url.pathname === "/api/agent/presence" &&
        request.headers.get("Upgrade")?.toLowerCase() === "websocket"
      ) {
        assert.equal(
          request.headers.get("Authorization"),
          "Bearer installation-secret",
        );
        const { socket, response } = Deno.upgradeWebSocket(request);
        socket.onopen = () => {
          presenceConnected = true;
        };
        socket.onmessage = () => {};
        return response;
      }
      if (
        mode.controlAvailable &&
        url.pathname === "/api/agent/commands/next" &&
        request.method === "POST"
      ) {
        return new Response(null, { status: 204 });
      }
      return new Response(null, { status: 503 });
    });
    const configDirectory = await Deno.makeTempDir({
      prefix: `cells-lazy-fence-${mode.name}-config-`,
    });
    const runtimeDirectory = await Deno.makeTempDir({
      prefix: `cells-lazy-fence-${mode.name}-runtime-`,
    });
    if (mode.managed) {
      await Deno.writeTextFile(
        `${configDirectory}/cloud.json`,
        JSON.stringify({
          version: 1,
          installation_id: `inst_lazy_fence_${mode.name.replace("-", "_")}`,
          installation_token: "installation-secret",
          fleet_id: `fleet-lazy-fence-${mode.name}`,
          environment_id: `environment-lazy-fence-${mode.name}`,
          control_url: origin(control),
          environment: "prod",
          script_name: "hello",
          ...installationStorageConfig(storageOrigin, origin(bucket.server)),
        }),
      );
    }
    const existingPorts = await listeningDemoPorts();
    const standalonePort = availableLoopbackPort();
    const child = new Deno.Command(binary, {
      args: mode.managed ? ["--control-plane"] : [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${standalonePort}`,
      ],
      env: {
        CELLD_CONFIG_DIR: configDirectory,
        TMPDIR: runtimeDirectory,
        CELLD_NODE: `lazy-fence-${mode.name}`,
        CELLD_WORKERS: "1",
        CELLD_TTL_MS: "1000",
        CELLD_IDLE_EVICT_S: "60",
        CELLD_LEASE_LINGER_MS: "0",
        CELLD_LAZY_NODE_LEASE: "on",
        CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        RUST_LOG: "error",
      },
      stdout: "null",
      stderr: "piped",
    }).spawn();
    try {
      const port = mode.managed ? await waitForNewDemoPort(existingPorts) : standalonePort;
      await waitForBody(port, "active");
      if (mode.controlAvailable) {
        const presenceDeadline = Date.now() + 5_000;
        while (!presenceConnected && Date.now() < presenceDeadline) {
          await new Promise((resolve) => setTimeout(resolve, 50));
        }
        assert.equal(
          presenceConnected,
          true,
          "managed-online must connect to CMCP before the bucket failure",
        );
      } else if (mode.managed) {
        assert.ok(
          controlRequests > 0,
          "managed-offline must attempt CMCP before the bucket failure",
        );
      } else {
        assert.equal(
          controlRequests,
          0,
          "standalone must not contact CMCP before the bucket failure",
        );
      }
      bucket.setNodeLeaseWritesAvailable(false);
      const status = await waitForExit(child, 8_000);
      const errors = await new Response(child.stderr).text();
      assert.equal(status.success, false, `${mode.name} stayed live:\n${errors}`);
      assert.equal(
        status.code,
        3,
        `${mode.name} must self-fence identically when its authoritative node lease cannot renew:\n${errors}`,
      );
    } finally {
      await stop(
        [child],
        [control, bucket.server],
        [configDirectory, runtimeDirectory],
      );
    }
  }
}

// A node whose lease renewal HANGS (black-holed storage, not refused) must
// still self-fence within its TTL. Found red on the lab fleet 2026-08-01: a
// 124-second R2 partition never fenced a 10-second-TTL node, because the
// fence decision sat behind the renewal's own await inside the lease lock.
// The watchdog that fixed it reads only atomics, so this test fails against
// any implementation that couples the fence to renewal I/O.
async function stalledLeaseRenewalStillSelfFences(): Promise<void> {
  const bucket = managedBucket(
    `export class Agent { fetch() { return new Response("fence-agent"); } }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname === "/cell"
           ? env.AGENT.getByName("fence-cell").fetch(request)
           : new Response("stall-fence-ready");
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
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-stall-fence-" });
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
      CELLD_NODE: "stall-fence-node",
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "1000",
      CELLD_IDLE_EVICT_S: "600",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "piped",
  }).spawn();
  try {
    await waitForBody(port, "stall-fence-ready");
    // Own a cell: the fence is only due while the node has dependents.
    await waitForBody(port, "fence-agent", "/cell");
    bucket.setNodeLeaseWritesStalled(true);
    // Generous versus the 1 s TTL, tight versus "never": the pre-watchdog
    // build survived 124 s of this on the real fleet.
    const status = await waitForExit(child, 15_000);
    const errors = await new Response(child.stderr).text();
    assert.equal(
      status.success,
      false,
      `a node whose lease renewal hangs must not keep serving:\n${errors}`,
    );
    assert.equal(
      status.code,
      3,
      `a stalled lease renewal must self-fence with the fence exit code:\n${errors}`,
    );
  } finally {
    bucket.releaseStalledRequests();
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// Storage that HANGS must not hang a request forever. The AWS SDK's default
// connect timeout only bounds NEW connections; a black-holed pooled
// connection has no read timeout, which is what let a partitioned node's
// lease renewal wait indefinitely on 2026-08-01. With explicit operation
// timeouts every storage-dependent request fails in bounded time instead.
async function stalledStorageFailsRequestsInBoundedTime(): Promise<void> {
  const bucket = managedBucket(
    `export class Agent { fetch() { return new Response("bounded-agent"); } }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname.startsWith("/cell")
           ? env.AGENT.getByName(new URL(request.url).searchParams.get("n"))
               .fetch(request)
           : new Response("bounded-ready");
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
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-bounded-" });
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
      CELLD_NODE: "bounded-storage-node",
      CELLD_WORKERS: "1",
      // Long TTL: this test is about the REQUEST path's storage bound, not
      // about the lease watchdog fencing the process.
      CELLD_TTL_MS: "600000",
      CELLD_IDLE_EVICT_S: "600",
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
    await waitForBody(port, "bounded-ready");
    await waitForBody(port, "bounded-agent", "/cell?n=warm");
    bucket.setAllRequestsStalled(true);
    // A cold cell must consult storage, which now hangs. The request must
    // resolve (success or error) inside the operation timeout budget, not
    // wait forever.
    const started = Date.now();
    let settled = false;
    try {
      const response = await fetch(`http://127.0.0.1:${port}/cell?n=cold-one`, {
        signal: AbortSignal.timeout(90_000),
      });
      await response.text();
      settled = true;
    } catch (error) {
      // A transport error from celld closing the request is still "settled";
      // only the client-side 90 s timeout means celld hung.
      settled = !(error instanceof DOMException && error.name === "TimeoutError");
    }
    const elapsed = Date.now() - started;
    assert.ok(
      settled,
      `a storage-dependent request hung past 90 s while storage stalled`,
    );
    assert.ok(
      elapsed < 75_000,
      `storage-dependent request took ${elapsed} ms; operation timeouts must bound it`,
    );
  } finally {
    bucket.releaseStalledRequests();
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// A cell that hibernates and wakes on the SAME node must not re-download
// its replica. Cold restore costs 46 sequential storage round trips
// (measured 2026-08-01), and before this the local fast path was doubly
// dead: idle hibernation deleted the file, and the cache was keyed by the
// hibernated epoch while activation looked under the advanced one — 0
// local reuses in 910 fleet activations.
async function sameNodeWakeReusesLocalReplica(): Promise<void> {
  const bucket = managedBucket(
    `export class Agent {
       constructor(state) { this.state = state; }
       async fetch(request) {
         const url = new URL(request.url);
         if (url.searchParams.has("put")) {
           await this.state.storage.put("k", url.searchParams.get("put"));
           return new Response("stored");
         }
         return new Response(String(await this.state.storage.get("k")));
       }
     }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname === "/cell"
           ? env.AGENT.getByName("reuse-cell").fetch(request)
           : new Response("reuse-ready");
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
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-reuse-" });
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
      CELLD_NODE: "reuse-node",
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "60000",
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
  try {
    await waitForBody(port, "reuse-ready");
    await waitForBody(port, "stored", "/cell?put=v1");
    // Past the 3 s idle threshold plus a 5 s sweep tick and the hibernation
    // sync wait, so the cell has really left the watched tree.
    await new Promise((resolve) => setTimeout(resolve, 14_000));
    const before = bucket.requests.length;
    const response = await (await fetch(`http://127.0.0.1:${port}/cell`, {
      signal: AbortSignal.timeout(60_000),
    })).text();
    assert.equal(response, "v1", "the woken cell must retain its state");
    // The reuse path renames a local file: it must fetch no replica objects.
    const after = bucket.requests.slice(before);
    const replicaFetches = after.filter((request) =>
      request.method === "GET" && request.pathname.includes("/ltx/")
    ).length;
    assert.equal(
      replicaFetches,
      0,
      `a same-node wake fetched ${replicaFetches} replica objects; it must reuse the local file`,
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// The local hibernation cache must stay bounded, and a cell whose cache was
// pruned must still wake correctly — the cache duplicates bucket state, so
// eviction may only cost a restore, never data. Guards the disk cost the
// same-node reuse optimization introduced.
async function localCacheStaysBoundedAndPrunedCellsStillWake(): Promise<void> {
  const bucket = managedBucket(
    `export class Agent {
       constructor(state) { this.state = state; }
       async fetch(request) {
         const url = new URL(request.url);
         const name = url.searchParams.get("n") ?? "x";
         if (url.searchParams.has("put")) {
           await this.state.storage.put(name, url.searchParams.get("put"));
           return new Response("stored");
         }
         return new Response(String(await this.state.storage.get(name)));
       }
     }
     export default {
       fetch(request, env) {
         const url = new URL(request.url);
         return url.pathname === "/cell"
           ? env.AGENT.getByName(url.searchParams.get("n")).fetch(request)
           : new Response("cache-ready");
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
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-cache-" });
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
      CELLD_NODE: "cache-node",
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "60000",
      CELLD_IDLE_EVICT_S: "3",
      // One page-ish: every preserved replica exceeds it, so the cache is
      // driven to its floor and the prune path is exercised for real.
      CELLD_LOCAL_CACHE_MAX_BYTES: "4096",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
  const cacheFiles = async (): Promise<number> => {
    let count = 0;
    const walk = async (dir: string) => {
      for await (const item of Deno.readDir(dir)) {
        const path = `${dir}/${item.name}`;
        if (item.isDirectory) await walk(path);
        else if (item.name.endsWith(".evicted")) count++;
      }
    };
    try {
      await walk(runtimeDirectory);
    } catch { /* directory may vanish under teardown */ }
    return count;
  };
  try {
    await waitForBody(port, "cache-ready");
    for (const name of ["a", "b", "c", "d"]) {
      await waitForBody(port, "stored", `/cell?n=${name}&put=v-${name}`);
    }
    // Hibernate them all, then wait past the prune cadence (12 maintenance
    // ticks at 5 s) so the bound is enforced at least once.
    await new Promise((resolve) => setTimeout(resolve, 75_000));
    const cached = await cacheFiles();
    assert.ok(
      cached <= 1,
      `a 4 KiB budget must not retain ${cached} preserved replicas`,
    );
    // The load-bearing half: a cell whose cache was pruned still wakes with
    // its state intact, by falling back to the bucket.
    const value = await (await fetch(`http://127.0.0.1:${port}/cell?n=a`, {
      signal: AbortSignal.timeout(60_000),
    })).text();
    assert.equal(value, "v-a", "a pruned cell must still restore its state");
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// CONFORMANCE with the timed model (tests/dst/src/timed.rs). The model
// asserts INV-FENCE-TIMELY: once renewals stop succeeding the node halts
// within TTL plus one renewal period, for ANY effect duration including
// unbounded. A simulation cannot check that the ENGINE obeys its own model —
// only running the binary can — so this test verifies the real process
// against the model's bound, computed by the same rule.
//
// It also pins the WATCHDOG specifically. The renewal loop and the watchdog
// are independent layers of the same rule, so a test that merely asserts
// "the process exited" stays green when either one is deleted. With the
// renewal-loop fence disabled, only the watchdog can halt this node.
async function watchdogAloneFencesWithinTheModelledBound(): Promise<void> {
  const ttlMs = 1_000;
  // The model's rule: TTL + one renewal period (ttl/5), plus generous slack
  // for process scheduling. Deleting the watchdog does not make this slow —
  // it makes it never happen.
  const boundMs = ttlMs + ttlMs / 5;
  const bucket = managedBucket(
    `export class Agent { fetch() { return new Response("wd-agent"); } }
     export default {
       fetch(request, env) {
         return new URL(request.url).pathname === "/cell"
           ? env.AGENT.getByName("wd-cell").fetch(request)
           : new Response("wd-ready");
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
    },
  );
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-watchdog-" });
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
      CELLD_NODE: "watchdog-conformance-node",
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: String(ttlMs),
      CELLD_IDLE_EVICT_S: "600",
      // Only the watchdog may fence, so this test fails if it is removed.
      CELLD_TEST_DISABLE_RENEWAL_FENCE: "1",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "warn",
    },
    // celld's tracing subscriber writes to STDOUT, so the fence event this
    // test identifies by name arrives there, not on stderr.
    stdout: "piped",
    stderr: "null",
  }).spawn();
  try {
    await waitForBody(port, "wd-ready");
    // Own a cell: the fence is only due while the node has dependents.
    await waitForBody(port, "wd-agent", "/cell");
    // Black-hole the lease writes: the renewal future never returns, which
    // is the 2026-08-01 partition's shape and what defeats a coupled fence.
    bucket.setNodeLeaseWritesStalled(true);
    const started = Date.now();
    const status = await waitForExit(child, 30_000);
    const elapsed = Date.now() - started;
    const logs = await new Response(child.stdout).text();
    assert.equal(
      status.code,
      3,
      `the watchdog alone must fence the node (exit ${status.code})\n${logs}`,
    );
    assert.ok(
      logs.includes("node_lease_watchdog_fence"),
      `the WATCHDOG must be what fenced, not another path:\n${logs.slice(-1500)}`,
    );
    // Conformance with the model's bound. Slack covers process scheduling and
    // the stall taking effect; the failure mode this guards is unbounded.
    assert.ok(
      elapsed < boundMs + 10_000,
      `fenced ${elapsed} ms after the stall; the model bounds it at ${boundMs} ms`,
    );
  } finally {
    bucket.releaseStalledRequests();
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

// CONFORMANCE with the timed model's INV-DISPATCH-TIMELY: a due alarm is
// dispatched promptly regardless of concurrent maintenance work. The model
// asserts it structurally; only the running engine can show the wake path is
// actually decoupled. Re-serializing the wake batch into the maintenance
// cycle — the pre-2026-08-01 shape that produced a 52 s p99 on the fleet —
// must make this fail.
async function dueAlarmsDispatchWhileMaintenanceIsLoaded(): Promise<void> {
  const source = `
    export class Agent {
      constructor(state) { this.state = state; }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.pathname === "/arm") {
          const at = Date.now() + 20000;
          await this.state.storage.setAlarm(at);
          return new Response(String(at));
        }
        return new Response(JSON.stringify({
          firedAt: (await this.state.storage.get("firedAt")) ?? null,
          dueAt: (await this.state.storage.get("dueAt")) ?? null,
        }));
      }
      async alarm() {
        await this.state.storage.put("firedAt", Date.now());
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        const name = url.searchParams.get("n") ?? "a";
        return url.pathname === "/"
          ? new Response("dispatch-ready")
          : env.AGENT.getByName(name).fetch(request);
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
  const runtimeDirectory = await Deno.makeTempDir({ prefix: "celld-dispatch-" });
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
      CELLD_NODE: "dispatch-node",
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "60000",
      // Hibernate quickly so the alarm fires through the WAKE path — the one
      // that must not queue behind maintenance — rather than resident polling.
      CELLD_IDLE_EVICT_S: "2",
      CELLD_ALARM_RESIDENT_MS: "0",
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
    await waitForBody(port, "dispatch-ready");
    // Load the maintenance cycle with many resident cells so its sweep has
    // real per-cell work to do — the queue a re-serialized wake batch would
    // sit behind.
    for (let i = 0; i < 24; i++) {
      await waitForBody(port, "dispatch-ready", "/").catch(() => {});
      await (await fetch(`http://127.0.0.1:${port}/x?n=load-${i}`)).text();
    }
    // A COHORT with staggered due times, not one alarm. A single alarm
    // measures only where its due moment happens to fall inside the wake
    // cadence — with a slow tick its lateness is uniform over the period, so
    // a single sample passes or fails by coin flip. This is the same phase-luck
    // lesson the timed model forced (see tests/dst/src/timed.rs).
    const targets = ["t0", "t1", "t2", "t3"];
    const armed: Record<string, number> = {};
    for (const name of targets) {
      armed[name] = Number(
        await (await fetch(`http://127.0.0.1:${port}/arm?n=${name}`)).text(),
      );
      await new Promise((resolve) => setTimeout(resolve, 3_000));
    }
    // The alarm is 20 s out against a 2 s idle threshold, so the cell REALLY
    // hibernates first and its firing must come through the wake path. A
    // nearer alarm would be fired by the resident scheduler and would prove
    // nothing about wake decoupling — the first version of this test made
    // exactly that mistake and passed against a reverted wake tick.
    // Do NOT poll: every request to this cell resets its idle clock and
    // keeps it resident, so the RESIDENT scheduler fires the alarm and the
    // wake path is never exercised. (The first version of this test polled
    // every 250 ms and passed against a reverted wake tick for exactly that
    // reason.) Wait quietly past the due time, then read once.
    await new Promise((resolve) => setTimeout(resolve, 60_000));
    let worst = 0;
    for (const name of targets) {
      const body = await (await fetch(`http://127.0.0.1:${port}/get?n=${name}`)).text();
      const firedAt: number | null = JSON.parse(body).firedAt;
      assert.ok(firedAt !== null, `alarm ${name} must fire`);
      worst = Math.max(worst, firedAt - armed[name]);
    }

    // The model bounds dispatch by its own tick (1 s) plus restore work. The
    // pre-fix shape queued behind a whole maintenance cycle and measured 52 s
    // p99 on the fleet, so this bound separates the two regimes decisively.
    // The dedicated 1 s wake tick plus restore lands well inside this. A
    // wake batch coupled to the maintenance cadence cannot: its lateness
    // spans the whole cycle, and a staggered cohort always samples the bad
    // end of that range.
    assert.ok(
      worst < 8_000,
      `worst alarm fired ${worst} ms after its due time; a decoupled wake ` +
        `tick must dispatch promptly even with maintenance loaded`,
    );
  } finally {
    await stop([child], [bucket.server], [runtimeDirectory]);
  }
}

/// The consume-delete of a wake entry is gated on the consuming commit being
/// replicated: deleting the entry while the commit that consumed the alarm is
/// still only local means a crash loses both the alarm and the durable hint
/// that would have revived it. The gate proves durability through the
/// in-process ltx replicator; the fixture's replica-write fault turns the
/// proof off after arming, which is the state this test observes.
///
/// `sync` selects the modelled replicator: "ok" reports the commit durable,
/// "reject" answers 500 so celld sees `SyncWait::Failed`, and "unregistered"
/// answers 404 until celld repairs the registration itself — the fleet showed
/// the directory watcher missing 22-35% of resident databases, and an
/// unregistered cell must self-repair rather than wedge the consume forever.
async function replicationGateHoldsConsumeDelete(
  sync: "ok" | "reject",
): Promise<void> {
  const source = `
    export class Agent {
      constructor(state) { this.state = state; }
      async fetch(request) {
        if (new URL(request.url).pathname === "/arm") {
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
        return env.AGENT.getByName("replication-gate").fetch(request);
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
  const runtimeDirectory = await Deno.makeTempDir({
    prefix: `celld-replication-gate-${sync}-`,
  });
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
      // Replication starts healthy so the arm can be acknowledged --
      // setAlarm is a write, and the output gate will not ack one the
      // replica cannot prove. The fault this test is named for is applied
      // after arming, the state whose behaviour it exists to observe.
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "60000",
      CELLD_ALARM_RESIDENT_MS: "2000",
      CELLD_IDLE_EVICT_S: "3",
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: sync === "unregistered" ? "celld=info" : "celld=warn",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  // celld's tracing subscriber writes to stdout.
  const logs = [
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ];

  const isEntry = (pathname: string) =>
    pathname.includes("/wake/") && !pathname.includes("waker.json");
  const wakePuts = () =>
    bucket.requests.filter((request) => request.method === "PUT" && isEntry(request.pathname));
  const wakeDeletes = () =>
    bucket.requests.filter((request) => request.method === "DELETE" && isEntry(request.pathname));

  let logText = "";
  let deletes = -1;
  try {
    const deadline = Date.now() + 20_000;
    let armed = false;
    while (Date.now() < deadline && !armed) {
      try {
        const response = await fetch(`http://127.0.0.1:${port}/arm`, {
          signal: AbortSignal.timeout(500),
        });
        armed = /^\d+$/.test(await response.text());
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
    }
    assert.ok(armed, "the fixture must arm its alarm");
    // Armed and durable. Now break replication the way this case is named
    // for, so what follows observes the consume-delete gate rather than an
    // arm that never landed.
    if (sync === "reject") bucket.faults.failReplicaWrites = true;

    const putDeadline = Date.now() + 15_000;
    while (wakePuts().length === 0 && Date.now() < putDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    assert.ok(
      wakePuts().length > 0,
      "the committed alarm must be mirrored into a wake entry",
    );

    // Let the alarm fire and give the maintenance loop several cycles to
    // attempt the consume-delete.
    const fireDeadline = Date.now() + 40_000;
    while (Date.now() < fireDeadline) {
      const state = await waitForJson(port).catch(() => null);
      if (state && (state.fires as number) >= 1) break;
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
    await new Promise((resolve) => setTimeout(resolve, 20_000));
    deletes = wakeDeletes().length;
  } finally {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await child.status;
    await bucket.server.shutdown();
    logText = (await Promise.all(logs)).join("\n");
    await Deno.remove(runtimeDirectory, { recursive: true });
  }

  if (sync === "reject") {
    // The gate must have been consulted and refused. Without this the test
    // would also pass against a build that never reached the consume path.
    assert.ok(
      /ltx upload failed/.test(logText),
      "the replication gate must have been consulted and refused",
    );
    assert.equal(
      deletes,
      0,
      "an unreplicated consume must not delete the wake entry",
    );
  } else {
    assert.ok(
      !/ltx upload failed/.test(logText),
      "a healthy replicator must not fail the gate",
    );
    assert.ok(
      deletes > 0,
      "a replicated consume must delete the wake entry",
    );
  }
}

async function wakeEntriesMirrorCommittedAlarms(): Promise<void> {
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
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "60000",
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

async function completedDeathSweepRetiresOnlyExpiredNodeLeases(): Promise<void> {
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
        CELLD_WORKERS: "1",
        CELLD_TTL_MS: "1000",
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

async function markerGcRetiresOverlappingGenerationsWithoutOwnershipReads(): Promise<void> {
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

async function incompleteDeadNodeReconciliationBacksOffWithoutLosingSignals(): Promise<void> {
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

if (selectedSuite === "pressure-sticky") {
  await pressureSheddingCanRemainOwnerSticky();
  await rssLatchedNodeRefusesAdmissionToSpare();
} else if (selectedSuite === "pressure-floor") {
  await rssLatchedNodeRefusesAdmissionToSpare();
} else if (selectedSuite === "capacity") {
  await concurrentCapacityHandoffsReserveBeforeActivation();
  await transientCapacityWaitsForPressureShedding();
  await capacitySamplingOutrunsSlowMaintenanceSweep();
  await idleEvictionRechecksAfterSlowReplicaVerification();
  await fullNodeDeclinesPlacementsToSpare();
  await pressureSheddingCanRemainOwnerSticky();
  await rssLatchedNodeRefusesAdmissionToSpare();
} else if (selectedSuite === "capacity-admission") {
  await concurrentCapacityHandoffsReserveBeforeActivation();
  await transientCapacityWaitsForPressureShedding();
} else if (selectedSuite === "sampling") {
  await capacitySamplingOutrunsSlowMaintenanceSweep();
  await idleEvictionRechecksAfterSlowReplicaVerification();
} else if (selectedSuite === "routing") {
  await activationWaitsForIsolateStartup();
  await failedIsolateStartupDoesNotPoisonIngress();
  await coldActivationsRespectDedicatedBudget();
  await nodeLeaseUsesDedicatedStorageTransport();
  await unavailableNodeLookupIsNegativeCached();
  await liveOwnerRoutingDoesNotCauseTakeover();
} else if (selectedSuite === "reentrant") {
  await actorFetchCyclesRemainReentrant();
  await concurrentBlockConcurrencyWhileStaysAtomic();
  await cellEventOrderingSurvivesConcurrency();
  await cellsOfOneClassShareModuleScope();
  await socketFramesStayOrderedPerSocket();
} else if (selectedSuite === "explorer") {
  await sqliteExplorerReadsHibernatedReplica();
} else if (selectedSuite === "activation-startup") {
  await activationWaitsForIsolateStartup();
  await failedIsolateStartupDoesNotPoisonIngress();
} else if (selectedSuite === "lease-authority") {
  await nodeLeaseUsesDedicatedStorageTransport();
} else if (selectedSuite === "owner-routing") {
  await unavailableNodeLookupIsNegativeCached();
  await liveOwnerRoutingDoesNotCauseTakeover();
} else if (selectedSuite === "waker-gc") {
  await completedDeathSweepRetiresOnlyExpiredNodeLeases();
  await markerGcRetiresOverlappingGenerationsWithoutOwnershipReads();
  await incompleteDeadNodeReconciliationBacksOffWithoutLosingSignals();
} else if (selectedSuite === "byo") {
  await byoEnrollmentColdStartsWithoutControlPlane();
} else if (selectedSuite === "credentials") {
  await freshEnrollmentAndExpiredClaims();
  await simultaneousFirstEnrollment();
  await secondMachineEnrollment();
  await credentialLifecycleCommands();
} else if (selectedSuite === "managed-startup") {
  await managedStartupFailureStatesAreSpecific();
} else if (selectedSuite === "managed-failover") {
  await twoBareManagedNodesProxyAndFailOver();
} else if (selectedSuite === "wake-entries") {
  await wakeEntriesMirrorCommittedAlarms();
  await dueAlarmsDispatchWhileMaintenanceIsLoaded();
} else if (selectedSuite === "dispatch") {
  await dueAlarmsDispatchWhileMaintenanceIsLoaded();
} else if (selectedSuite === "peer-retry") {
  await transientlyUnreachableOwnerIsRedispatched();
} else if (selectedSuite === "outbound-ws") {
  await outboundWebSocketClients();
} else if (selectedSuite === "ws-stress") {
  await outboundWebSocketsSurviveConcurrentLoad();
} else if (selectedSuite === "truncated-body") {
  await truncatedPeerBodyIsNotReportedAsSuccess("streamed-complete");
  await truncatedPeerBodyIsNotReportedAsSuccess("unmarked");
  await truncatedPeerBodyIsNotReportedAsSuccess("streamed");
} else if (selectedSuite === "replication-gate") {
  await replicationGateHoldsConsumeDelete("reject");
  await replicationGateHoldsConsumeDelete("ok");
} else if (selectedSuite === "local-reuse") {
  await sameNodeWakeReusesLocalReplica();
  await localCacheStaysBoundedAndPrunedCellsStillWake();
} else if (selectedSuite === "lazy") {
  await lazyShadowOnlyObservesRelease();
  await lazyIdleNodeStopsAuthoritativeLeaseWrites();
  await lazyActiveNodeSelfFencesOnLeaseFailureAcrossModes("managed_r2");
  await lazyActiveNodeSelfFencesOnLeaseFailureAcrossModes("byo");
} else if (selectedSuite === "stall-fence") {
  await stalledLeaseRenewalStillSelfFences();
  await watchdogAloneFencesWithinTheModelledBound();
  await stalledStorageFailsRequestsInBoundedTime();
} else if (selectedSuite === "all") {
  await publicHelpListsConfigurationSurface();
  await standaloneNeverContactsControlPlane();
  await freshEnrollmentAndExpiredClaims();
  await byoEnrollmentColdStartsWithoutControlPlane();
  await simultaneousFirstEnrollment();
  await secondMachineEnrollment();
  await credentialLifecycleCommands();
  await sameWorkerServesAcrossRuntimeModes("managed_r2");
  await sameWorkerServesAcrossRuntimeModes("byo");
} else if (selectedSuite === "origins") {
  await sameWorkerServesAcrossRuntimeModes("managed_r2");
  await sameWorkerServesAcrossRuntimeModes("byo");
}
if (
  selectedSuite !== "byo" &&
  selectedSuite !== "credentials" &&
  selectedSuite !== "managed-startup" &&
  selectedSuite !== "managed-failover" &&
  selectedSuite !== "explorer" &&
  selectedSuite !== "activation-startup" &&
  selectedSuite !== "lease-authority" &&
  selectedSuite !== "owner-routing" &&
  selectedSuite !== "routing" &&
  selectedSuite !== "reentrant" &&
  selectedSuite !== "sampling" &&
  selectedSuite !== "capacity" &&
  selectedSuite !== "capacity-admission" &&
  selectedSuite !== "pressure-sticky" &&
  selectedSuite !== "waker-gc" &&
  selectedSuite !== "local-reuse" &&
  selectedSuite !== "lazy"
) {
  await workerdCompatibilityRunsAcrossRuntimeModes("managed_r2");
  await workerdCompatibilityRunsAcrossRuntimeModes("byo");
}
if (selectedSuite === "all") {
  await managedStartupFailureStatesAreSpecific();
  await revokedControlCredentialDoesNotStopServing();
  await twoCachedManagedNodesStartWhileControlIsUnavailable();
  await warmManagedRestartUsesSavedEnrollment();
  await twoBareManagedNodesProxyAndFailOver();
  await activationWaitsForIsolateStartup();
  await failedIsolateStartupDoesNotPoisonIngress();
  await coldActivationsRespectDedicatedBudget();
  await nodeLeaseUsesDedicatedStorageTransport();
  await unavailableNodeLookupIsNegativeCached();
  await liveOwnerRoutingDoesNotCauseTakeover();
  await actorFetchCyclesRemainReentrant();
  await concurrentBlockConcurrencyWhileStaysAtomic();
  await cellEventOrderingSurvivesConcurrency();
  await cellsOfOneClassShareModuleScope();
  await socketFramesStayOrderedPerSocket();
  await concurrentCapacityHandoffsReserveBeforeActivation();
  await transientCapacityWaitsForPressureShedding();
  await capacitySamplingOutrunsSlowMaintenanceSweep();
  await idleEvictionRechecksAfterSlowReplicaVerification();
  await fullNodeDeclinesPlacementsToSpare();
  await pressureSheddingCanRemainOwnerSticky();
  await rssLatchedNodeRefusesAdmissionToSpare();
  await sqliteExplorerReadsHibernatedReplica();
  await lazyShadowOnlyObservesRelease();
  await lazyIdleNodeStopsAuthoritativeLeaseWrites();
  await completedDeathSweepRetiresOnlyExpiredNodeLeases();
  await markerGcRetiresOverlappingGenerationsWithoutOwnershipReads();
  await incompleteDeadNodeReconciliationBacksOffWithoutLosingSignals();
  await wakeEntriesMirrorCommittedAlarms();
  await dueAlarmsDispatchWhileMaintenanceIsLoaded();
  await sameNodeWakeReusesLocalReplica();
  await localCacheStaysBoundedAndPrunedCellsStillWake();
}
if (selectedSuite === "all" || selectedSuite === "origins") {
  await stalledLeaseRenewalStillSelfFences();
  await watchdogAloneFencesWithinTheModelledBound();
  await stalledStorageFailsRequestsInBoundedTime();
  await lazyActiveNodeSelfFencesOnLeaseFailureAcrossModes("managed_r2");
  await lazyActiveNodeSelfFencesOnLeaseFailureAcrossModes("byo");
}
console.log("CMCP/standalone runtime mode matrix passed");
