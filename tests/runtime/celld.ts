import { assert, assertEquals, assertRejects } from "jsr:@std/assert@1.0.19";
import {
  nodeLeaseTraceCoversWindow,
  type NodeLeaseWriteObservation,
  S3Fixture,
} from "./s3_fixture.ts";

const binary = Deno.args[0];
if (!binary) {
  throw new Error("usage: celld.ts /path/to/celld");
}

const childStderr = new WeakMap<Deno.ChildProcess, Promise<string>>();
const childStdout = new WeakMap<Deno.ChildProcess, Promise<string>>();
const childInternalOrigin = new WeakMap<Deno.ChildProcess, string>();
const internalOrigins = new Map<string, string>();

function watchInternalOrigin(
  stream: ReadableStream<Uint8Array>,
  update: (origin: string) => void,
): Promise<string> {
  let resolveFirst = (_origin: string) => {};
  let rejectFirst = (_error: Error) => {};
  let found = false;
  const first = new Promise<string>((resolve, reject) => {
    resolveFirst = resolve;
    rejectFirst = reject;
  });
  void (async () => {
    const reader = stream.pipeThrough(new TextDecoderStream()).getReader();
    let pending = "";
    while (true) {
      const { value, done } = await reader.read();
      pending += value ?? "";
      for (;;) {
        const newline = pending.indexOf("\n");
        if (newline < 0) break;
        const line = pending.slice(0, newline);
        pending = pending.slice(newline + 1);
        const match = /^celld internal listening on (\S+) /.exec(line);
        if (match) {
          const origin = `http://${match[1]}`;
          update(origin);
          if (!found) {
            found = true;
            resolveFirst(origin);
          }
        }
      }
      if (done) {
        if (!found) rejectFirst(new Error("celld did not report its internal listener"));
        return;
      }
    }
  })().catch((error) => {
    if (!found) {
      rejectFirst(error instanceof Error ? error : new Error(String(error)));
    }
  });
  return first;
}

function freePort(): number {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = (listener.addr as Deno.NetAddr).port;
  listener.close();
  return port;
}

async function rawRequestBody(
  origin: string,
  target: string,
  headers: Record<string, string>,
): Promise<string> {
  const { hostname, port } = new URL(origin);
  const connection = await Deno.connect({ hostname, port: Number(port) });
  try {
    const fields = Object.entries(headers)
      .map(([name, value]) => `${name}: ${value}\r\n`)
      .join("");
    await connection.write(
      new TextEncoder().encode(
        `GET ${target} HTTP/1.1\r\n${fields}Connection: close\r\n\r\n`,
      ),
    );
    const chunks: Uint8Array[] = [];
    const buffer = new Uint8Array(4096);
    for (;;) {
      const read = await connection.read(buffer);
      if (read === null) break;
      chunks.push(buffer.slice(0, read));
    }
    const length = chunks.reduce((sum, chunk) => sum + chunk.length, 0);
    const reply = new Uint8Array(length);
    let offset = 0;
    for (const chunk of chunks) {
      reply.set(chunk, offset);
      offset += chunk.length;
    }
    const decoded = new TextDecoder().decode(reply);
    const separator = decoded.indexOf("\r\n\r\n");
    assert(separator >= 0, decoded);
    return decoded.slice(separator + 4);
  } finally {
    connection.close();
  }
}

async function start(
  extraEnv: Record<string, string> = {},
  args: string[] = [],
) {
  const port = freePort();
  const child = new Deno.Command(binary, {
    args,
    env: {
      ...Deno.env.toObject(),
      CELLD_ADDR: `127.0.0.1:${port}`,
      CELLD_MAX_RESIDENT_CELLS: "1",
      // Bucket posture pinned (overridable via extraEnv): these
      // conformance tests assert bucket-proof semantics, and fleet
      // became the engine default 2026-08-14.
      CELLD_DURABILITY: "bucket",

      // These are Litestream-backend conformance tests (the fake speaks the
      // control socket); the engine now defaults to the in-process ltx backend,
      // so select Litestream explicitly.
      ...extraEnv,
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  // Drain immediately. A child that repeatedly reports an injected storage
  // failure can fill the OS pipe before stop() waits for its exit.
  const stderr = new Response(child.stderr).text();
  const [capturedStdout, startupStdout] = child.stdout.tee();
  const stdout = new Response(capturedStdout).text();
  const origin = `http://127.0.0.1:${port}`;
  const discoveredInternalOrigin = watchInternalOrigin(startupStdout, (internalOrigin) => {
    childInternalOrigin.set(child, internalOrigin);
    internalOrigins.set(origin, internalOrigin);
  });
  // Expected startup failures can close stdout before the listen line. Mark
  // that rejection as observed now; the ready path still awaits the original
  // promise and reports a missing line as its own startup failure.
  void discoveredInternalOrigin.catch(() => {});
  childStderr.set(child, stderr);
  childStdout.set(child, stdout);
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    try {
      if ((await fetch(`${origin}/__celld/health`)).ok) {
        const internalOrigin = await discoveredInternalOrigin;
        return { child, origin, internalOrigin };
      }
    } catch {
      // Still starting.
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  try {
    child.kill("SIGKILL");
  } catch (error) {
    if (!(error instanceof TypeError)) throw error;
  }
  const status = await child.status;
  throw new Error(`celld did not become ready (exit ${status.code}): ${await stderr}`);
}

async function stop(child: Deno.ChildProcess, origin: string) {
  const internalOrigin = childInternalOrigin.get(child);
  if (internalOrigin) {
    await fetch(`${internalOrigin}/shutdown`, { method: "POST" }).catch(() => {});
  }
  const status = await child.status;
  internalOrigins.delete(origin);
  if (!status.success) {
    const stderr = await childStderr.get(child) ?? "stderr unavailable";
    throw new Error(`celld exited ${status.code}: ${stderr}`);
  }
}

async function runCli(
  args: string[],
  env: Record<string, string> = {},
): Promise<{ success: boolean; stdout: string; stderr: string }> {
  const output = await new Deno.Command(binary, {
    args,
    env: {
      ...Deno.env.toObject(),
      CELLD_ADDR: "127.0.0.1:0",
      ...env,
    },
    stdout: "piped",
    stderr: "piped",
  }).output();
  return {
    success: output.success,
    stdout: new TextDecoder().decode(output.stdout),
    stderr: new TextDecoder().decode(output.stderr),
  };
}

// Response bodies are asserted structurally by the tests themselves.
// deno-lint-ignore no-explicit-any
type Json = any;

async function json(origin: string, path: string) {
  const response = await fetch(`${origin}${path}`, { redirect: "manual" });
  return { response, body: await response.json() as Json };
}

function internal(origin: string): string {
  const internalOrigin = internalOrigins.get(origin);
  if (!internalOrigin) throw new Error(`no internal listener for ${origin}`);
  return internalOrigin;
}

async function internalJson(origin: string, path: string) {
  return await json(internal(origin), path);
}

async function freshHttp(
  origin: string,
  path: string,
  method: "GET" | "POST" = "GET",
): Promise<{ status: number; headers: Map<string, string>; body: string }> {
  const url = new URL(path, `${origin}/`);
  const connection = await Deno.connect({
    hostname: url.hostname,
    port: Number(url.port || "80"),
  });
  const timeout = setTimeout(() => {
    try {
      connection.close();
    } catch {
      // The response already closed the connection.
    }
  }, 2_000);
  try {
    const request = new TextEncoder().encode(
      `${method} ${url.pathname}${url.search} HTTP/1.1\r\n` +
        `Host: ${url.host}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n`,
    );
    let written = 0;
    while (written < request.length) {
      written += await connection.write(request.subarray(written));
    }
    const raw = await new Response(connection.readable).text();
    const separator = raw.indexOf("\r\n\r\n");
    assert(separator >= 0, `invalid HTTP response: ${raw}`);
    const head = raw.slice(0, separator);
    const lines = head.split("\r\n");
    const status = Number(lines.shift()?.split(" ")[1]);
    const headers = new Map<string, string>();
    for (const line of lines) {
      const colon = line.indexOf(":");
      if (colon >= 0) {
        headers.set(line.slice(0, colon).toLowerCase(), line.slice(colon + 1).trim());
      }
    }
    return { status, headers, body: raw.slice(separator + 4) };
  } finally {
    clearTimeout(timeout);
    try {
      connection.close();
    } catch {
      // The response already closed the connection.
    }
  }
}

/// /state once transient resident-cell shedding has cleared. The harness
/// caps residents at 1, so any activation latches the shed indicator until
/// the async pressure sampler ticks; strict snapshots must not race it.
async function settledState(origin: string): Promise<Json> {
  const deadline = Date.now() + 5_000;
  while (Date.now() < deadline) {
    const { body } = await internalJson(origin, "/state");
    if ((body as { shedding: unknown }).shedding === null) {
      return withoutMemory(body);
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  return withoutMemory((await internalJson(origin, "/state")).body);
}

/// /state without its two memory numbers, so the rest can be compared exactly.
///
/// `rss_bytes` and `in_use_bytes` vary from run to run, so a strict snapshot
/// cannot name them. The one relation that must always hold is checked here
/// instead: in-use bytes are RSS less the pages the allocator kept, so they can
/// never exceed RSS. The gap between the two is what keeps a node that has shed
/// its working set from latching forever.
function withoutMemory(body: Json): Json {
  const {
    rss_bytes,
    in_use_bytes,
    activating,
    activation_waiting,
    capacity_waiting,
    phases,
    ...rest
  } = body as Record<string, number> & { phases: Record<string, number> };
  assert(
    typeof rss_bytes === "number" && typeof in_use_bytes === "number",
    "/state must report both memory numbers",
  );
  assert(
    in_use_bytes <= rss_bytes,
    `in-use bytes ${in_use_bytes} exceed RSS ${rss_bytes}`,
  );
  // `restoring` is the sum the diagnostic breaks apart. If they disagree, the
  // breakdown is describing a different node than the total does, and the
  // number an operator would act on is the wrong one.
  const restoring = (rest as unknown as { restoring: number }).restoring;
  assert(
    activating + activation_waiting === restoring,
    `restoring ${restoring} is not activating ${activating} plus activation_waiting ${activation_waiting}`,
  );
  assert(
    typeof capacity_waiting === "number" && capacity_waiting >= 0,
    "/state must report the capacity waiters",
  );
  // Every cell the node knows about is in exactly one phase, so the census
  // must account for every resident.
  const residents = (rest as unknown as { residents?: unknown[] }).residents ?? [];
  assert(
    (phases.resident ?? 0) === residents.length,
    `the census reports ${
      phases.resident ?? 0
    } resident cells and the list has ${residents.length}`,
  );
  return rest as Json;
}

/// The /state body with the memory and diagnostic fields checked and removed.
async function strictState(origin: string): Promise<Json> {
  return withoutMemory((await internalJson(origin, "/state")).body);
}

function socketEvent(
  socket: WebSocket,
  name: "open" | "message" | "close",
  timeoutMs = 5_000,
): Promise<Event> {
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(
      () => reject(new Error(`WebSocket did not emit ${name}`)),
      timeoutMs,
    );
    const cleanup = () => {
      clearTimeout(timeout);
      socket.removeEventListener("error", onError);
    };
    const onError = () => {
      cleanup();
      reject(new Error(`WebSocket failed before ${name}`));
    };
    socket.addEventListener(name, (event) => {
      cleanup();
      resolve(event);
    }, { once: true });
    socket.addEventListener("error", onError, { once: true });
  });
}

Deno.test("celld reserves and validates the production listener boundary", async () => {
  const help = await runCli(["--help"]);
  assertEquals(help.success, true);
  assert(help.stdout.includes("Permit a literal public IP in --advertise"));
  assert(help.stdout.includes("not resolve hostnames or restrict --internal-listen"));
  assert(help.stdout.includes("permit unauthenticated work"));
  assert(help.stdout.includes("eviction, state inspection"));
  assert(help.stdout.includes("and shutdown"));

  const internalEnvironmentOnly = await runCli([], {
    CELLD_ADDR: "",
    CELLD_INTERNAL_ADDR: "not-an-address",
  });
  assertEquals(internalEnvironmentOnly.success, false);
  assert(!internalEnvironmentOnly.stdout.includes("USAGE:"));
  assert(internalEnvironmentOnly.stderr.includes("--internal-listen"));

  const advertiseEnvironmentOnly = await runCli([], {
    CELLD_ADDR: "",
    CELLD_ADVERTISE: "100.64.0.1:8081",
  });
  assertEquals(advertiseEnvironmentOnly.success, false);
  assert(advertiseEnvironmentOnly.stderr.includes("requires an explicit --internal-listen"));

  const advertisedDefault = await runCli([
    "--advertise",
    "100.64.0.1:8081",
  ]);
  assertEquals(advertisedDefault.success, false);
  assert(advertisedDefault.stderr.includes("requires an explicit --internal-listen"));

  const legacyConcreteListener = await runCli([
    "--listen",
    "10.0.0.12:8080",
  ]);
  assertEquals(legacyConcreteListener.success, false);
  assert(legacyConcreteListener.stderr.includes("non-loopback --listen"));
  assert(legacyConcreteListener.stderr.includes("explicit --internal-listen"));

  const legacyConcreteEnvironment = await runCli([], {
    CELLD_ADDR: "10.0.0.12:8080",
  });
  assertEquals(legacyConcreteEnvironment.success, false);
  assert(legacyConcreteEnvironment.stderr.includes("non-loopback --listen"));

  const unspecified = await runCli(["--internal-listen", "0.0.0.0:0"]);
  assertEquals(unspecified.success, false);
  assert(unspecified.stderr.includes("--advertise is required"));

  const invalidAdvertise = await runCli([
    "--internal-listen",
    "127.0.0.1:0",
    "--advertise",
    "bad_name:8080",
  ]);
  assertEquals(invalidAdvertise.success, false);
  assert(invalidAdvertise.stderr.includes("not a valid hostname"));

  const unsafePublic = await runCli([
    "--internal-listen",
    "127.0.0.1:0",
    "--advertise",
    "203.0.113.1:8080",
  ]);
  assertEquals(unsafePublic.success, false);
  assert(unsafePublic.stderr.includes("--unsafe-public-advertise"));

  const tailscaleOverlay = await start({}, [
    "--internal-listen",
    "127.0.0.1:0",
    "--advertise",
    "100.127.255.255:8080",
  ]);
  await stop(tailscaleOverlay.child, tailscaleOverlay.origin);

  const outsideSharedSpace = await runCli([
    "--internal-listen",
    "127.0.0.1:0",
    "--advertise",
    "100.128.0.1:8080",
  ]);
  assertEquals(outsideSharedSpace.success, false);
  assert(outsideSharedSpace.stderr.includes("--unsafe-public-advertise"));

  const occupied = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  try {
    const address = occupied.addr as Deno.NetAddr;
    const conflict = await runCli([
      "--internal-listen",
      `${address.hostname}:${address.port}`,
    ]);
    assertEquals(conflict.success, false);
    assert(conflict.stderr.includes("bind --internal-listen"));
  } finally {
    occupied.close();
  }

  const hostname = await start({}, [
    "--internal-listen",
    "127.0.0.1:0",
    "--advertise",
    "node1.example.com:8080",
  ]);
  await stop(hostname.child, hostname.origin);

  if (Deno.build.os === "linux") {
    const taskCount = async (workers: number): Promise<number> => {
      const process = await start({ CELLD_TOKIO_THREADS: String(workers) });
      try {
        let count = 0;
        for await (const entry of Deno.readDir(`/proc/${process.child.pid}/task`)) {
          if (entry.isDirectory) count++;
        }
        return count;
      } finally {
        await stop(process.child, process.origin);
      }
    };
    const oneWorker = await taskCount(1);
    const threeWorkers = await taskCount(3);
    assert(
      threeWorkers >= oneWorker + 2,
      `CELLD_TOKIO_THREADS is not reflected in the process: one=${oneWorker}, three=${threeWorkers}`,
    );
  }
});

Deno.test("celld rejects malformed environment values before startup", async () => {
  for (
    const [name, value, message] of [
      ["CELLD_CLOUD", "on", "must be 0 or 1"],
      ["CELLD_OTEL", "true", "must be 0 or 1"],
      ["CELLD_TRUST_FORWARDED_HEADERS", "on", "must be 0 or 1"],
      ["CELLD_TTL_MS", "ten", "invalid value"],
    ] as const
  ) {
    const result = await runCli(["--help"], { [name]: value });
    assertEquals(result.success, false, `${name} accepted ${value}`);
    assert(result.stderr.includes(name), result.stderr);
    assert(result.stderr.includes(message), result.stderr);
  }
});

class ControlPlaneFixture {
  readonly requests: Array<{
    path: string;
    authorization: string | null;
    body: unknown;
  }> = [];
  readonly server: Deno.HttpServer;
  readonly presenceMessages: Array<Record<string, unknown>> = [];
  readonly presenceRequests: Array<{
    url: URL;
    authorization: string | null;
    capabilities: string | null;
    hostname: string | null;
  }> = [];
  #deploymentSent = false;
  #presenceSocket: WebSocket | null = null;
  #nextExplorerRequest = 1;
  #credentialRotationPending = false;

  constructor(
    private readonly s3: S3Fixture,
    private readonly deploymentSource: string | null = null,
    private readonly mutateDeployment:
      | ((deployment: Record<string, unknown>) => void)
      | null = null,
  ) {
    this.server = Deno.serve(
      { hostname: "127.0.0.1", port: 0, onListen() {} },
      (request) => this.fetch(request),
    );
  }

  origin(): string {
    const address = this.server.addr as Deno.NetAddr;
    return `http://${address.hostname}:${address.port}`;
  }

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    if (
      url.pathname === "/api/agent/presence" &&
      request.headers.get("upgrade")?.toLowerCase() === "websocket"
    ) {
      const authorization = request.headers.get("authorization");
      this.requests.push({ path: url.pathname, authorization, body: null });
      this.presenceRequests.push({
        url,
        authorization,
        capabilities: request.headers.get("x-cells-capabilities"),
        hostname: request.headers.get("x-cells-hostname"),
      });
      if (
        authorization !== "Bearer managed-installation-token" &&
        authorization !== "Bearer managed-installation-token-v2"
      ) {
        return new Response(null, { status: 401 });
      }
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onopen = () => this.#presenceSocket = socket;
      socket.onmessage = (event) => {
        if (typeof event.data === "string") {
          this.presenceMessages.push(JSON.parse(event.data));
        }
      };
      return response;
    }
    const text = await request.text();
    this.requests.push({
      path: url.pathname,
      authorization: request.headers.get("authorization"),
      body: text ? JSON.parse(text) : null,
    });
    const json = (value: unknown) => Response.json(value);
    if (url.pathname === "/api/instances/claims") {
      return json({
        device_code: "managed-device",
        verification_uri_complete: `${this.origin()}/approve/managed-device`,
        expires_in: 30,
        interval: 1,
      });
    }
    if (url.pathname === "/api/instances/claims/token") {
      return json({
        status: "connected",
        storage_origin: "managed_r2",
        credential_handoff_id: "managed-handoff",
        credential_version: 1,
        instance_token: "managed-installation-token",
        fleet_id: "fleet-managed",
        environment_id: "environment-managed",
        bucket: "managed-test",
        endpoint: this.s3.origin(),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
        session_token: "managed-session",
      });
    }
    if (url.pathname === "/api/agent/credentials/next") {
      if (request.headers.get("authorization") !== "Bearer managed-installation-token") {
        return new Response(null, { status: 401 });
      }
      if (!this.#credentialRotationPending) {
        return new Response(null, { status: 204 });
      }
      return json({
        status: "rotation_pending",
        credential_handoff_id: "managed-rotation-v2",
        credential_version: 2,
        instance_token: "managed-installation-token-v2",
        bucket: "managed-test",
        endpoint: this.s3.origin(),
        region: "auto",
        access_key_id: "managed-access-v2",
        secret_access_key: "managed-secret-v2",
        session_token: "managed-session-v2",
      });
    }
    if (url.pathname.startsWith("/api/agent/")) {
      const authorization = request.headers.get("authorization");
      if (
        authorization !== "Bearer managed-installation-token" &&
        authorization !== "Bearer managed-installation-token-v2"
      ) {
        return new Response(null, { status: 401 });
      }
    }
    if (url.pathname === "/api/agent/credentials/ack") {
      if (
        (JSON.parse(text || "{}") as { handoff_id?: string }).handoff_id === "managed-rotation-v2"
      ) {
        this.#credentialRotationPending = false;
      }
      return json({ ok: true });
    }
    if (url.pathname === "/api/agent/commands/next") {
      if (!this.deploymentSource || this.#deploymentSent) {
        return new Response(null, { status: 204 });
      }
      this.#deploymentSent = true;
      const module = new TextEncoder().encode(this.deploymentSource);
      const sha256 = [...new Uint8Array(await crypto.subtle.digest("SHA-256", module))]
        .map((byte) => byte.toString(16).padStart(2, "0"))
        .join("");
      const version = "managed-v1";
      const pointer = {
        script_name: "counter",
        version,
        prefix: `deploy/counter/${version}`,
        rollout: { percent: 100 },
      };
      const manifest = {
        schema_version: 1,
        version,
        script_name: "counter",
        main_module: "index.js",
        do_classes: ["Counter"],
        sqlite_classes: ["Counter"],
        modules: [{ name: "index.js", bytes: module.length, sha256: sha256.slice(0, 16) }],
        raw_metadata: {
          bindings: [{
            type: "durable_object_namespace",
            name: "COUNTER",
            class_name: "Counter",
          }],
          migrations: {
            old_tag: null,
            new_tag: "v1",
            steps: [{ new_sqlite_classes: ["Counter"] }],
          },
        },
      };
      const deployment: Record<string, unknown> = {
        script_name: "counter",
        version,
        manifest,
        pointer,
        modules: [{
          name: "index.js",
          sha256,
          download_url: `${this.origin()}/modules/index.js`,
        }],
      };
      this.mutateDeployment?.(deployment);
      return json({
        command: {
          id: "managed-command",
          type: "deploy",
          deployment,
        },
      });
    }
    if (url.pathname === "/modules/index.js" && this.deploymentSource) {
      return new Response(this.deploymentSource);
    }
    if (url.pathname === "/api/agent/commands/managed-command/complete") {
      return json({ ok: true });
    }
    return new Response(null, { status: 404 });
  }

  async explorer(request: Record<string, unknown>): Promise<Record<string, unknown>> {
    const socket = this.#presenceSocket;
    if (!socket || socket.readyState !== WebSocket.OPEN) {
      throw new Error("managed presence socket is not connected");
    }
    const requestId = `explorer-${this.#nextExplorerRequest++}`;
    socket.send(JSON.stringify({
      type: "explorer_request",
      request_id: requestId,
      ...request,
    }));
    const deadline = Date.now() + 8_000;
    while (Date.now() < deadline) {
      const response = this.presenceMessages.find((message) =>
        message.type === "explorer_response" && message.request_id === requestId
      );
      if (response) return response;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    throw new Error(`managed explorer request ${requestId} timed out`);
  }

  notifyDeploymentCurrent(deploymentId: string): void {
    const socket = this.#presenceSocket;
    if (!socket || socket.readyState !== WebSocket.OPEN) {
      throw new Error("managed presence socket is not connected");
    }
    socket.send(JSON.stringify({
      type: "deployment_current",
      deployment_id: deploymentId,
      environment_id: "environment-managed",
    }));
  }

  stageCredentialRotation(): void {
    this.#credentialRotationPending = true;
  }
}

async function waitForManagedCommandCompletion(
  control: ControlPlaneFixture,
): Promise<Record<string, unknown>> {
  const deadline = Date.now() + 5_000;
  while (Date.now() < deadline) {
    const request = control.requests.find((candidate) =>
      candidate.path === "/api/agent/commands/managed-command/complete"
    );
    if (request) return request.body as Record<string, unknown>;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  throw new Error("celld did not report managed command completion");
}

function s3Environment(s3: S3Fixture, node: string): Record<string, string> {
  return {
    CELLD_TEST_BUCKET: "managed-test",
    CELLD_NODE: node,
    // Bucket posture pinned: this harness asserts bucket-proof
    // semantics (ack-time C1 reads, reset-on-unprovable); fleet became
    // the engine default 2026-08-14 and proves durability differently.
    // Fleet-posture coverage lives in the log-tier batteries.
    CELLD_DURABILITY: "bucket",
    S3_ENDPOINT: s3.origin(),
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
}

async function seedWorkerDeployment(
  s3: S3Fixture,
  source: string,
  version: string,
): Promise<void> {
  const sha256 = [
    ...new Uint8Array(
      await crypto.subtle.digest("SHA-256", new TextEncoder().encode(source)),
    ),
  ].map((byte) => byte.toString(16).padStart(2, "0")).join("");
  s3.seed("deploy/current.json", {
    script_name: "counter",
    version,
    prefix: `deploy/counter/${version}`,
    rollout: { percent: 100 },
  });
  s3.seed(`deploy/counter/${version}/manifest.json`, {
    schema_version: 1,
    version,
    script_name: "counter",
    main_module: "index.js",
    do_classes: ["Counter"],
    sqlite_classes: ["Counter"],
    modules: [{ name: "index.js", bytes: source.length, sha256 }],
    raw_metadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "COUNTER",
        class_name: "Counter",
      }],
    },
  });
  s3.putText(`deploy/counter/${version}/index.js`, source);
}

async function seedCounterDeployment(s3: S3Fixture): Promise<void> {
  const source = await Deno.readTextFile(
    decodeURIComponent(new URL("../fixtures/celld/counter.js", import.meta.url).pathname),
  );
  await seedWorkerDeployment(s3, source, "v1");
}

// (module (func (export "add") (param i32 i32) (result i32)
//   local.get 0 local.get 1 i32.add)) — hand-assembled, 41 bytes.
const ADD_WASM = Uint8Array.from([
  0,
  97,
  115,
  109,
  1,
  0,
  0,
  0,
  1,
  7,
  1,
  96,
  2,
  127,
  127,
  1,
  127,
  3,
  2,
  1,
  0,
  7,
  7,
  1,
  3,
  97,
  100,
  100,
  0,
  0,
  10,
  9,
  1,
  7,
  0,
  32,
  0,
  32,
  1,
  106,
  11,
]);

async function sha16(bytes: Uint8Array): Promise<string> {
  return [
    ...new Uint8Array(await crypto.subtle.digest("SHA-256", new Uint8Array(bytes))),
  ]
    .map((byte) => byte.toString(16).padStart(2, "0")).join("").slice(0, 16);
}

/// A deployment whose bundle imports a sibling wasm module, as `celld
/// deploy` publishes one: a `kind: wasm` module row and a `wasm-v1`
/// required feature.
async function seedWasmDeployment(
  s3: S3Fixture,
  source: string,
  features: string[],
): Promise<void> {
  const encoded = new TextEncoder().encode(source);
  s3.seed("deploy/current.json", {
    script_name: "wasm-demo",
    version: "wasm-demo-v1",
    prefix: "deploy/wasm-demo/wasm-demo-v1",
    rollout: { percent: 100 },
  });
  s3.seed("deploy/wasm-demo/wasm-demo-v1/manifest.json", {
    schema_version: 1,
    version: "wasm-demo-v1",
    script_name: "wasm-demo",
    main_module: "index.js",
    do_classes: [],
    sqlite_classes: [],
    modules: [
      { name: "index.js", bytes: encoded.length, sha256: await sha16(encoded) },
      {
        name: "add.wasm",
        bytes: ADD_WASM.length,
        sha256: await sha16(ADD_WASM),
        kind: "wasm",
      },
    ],
    required_features: features,
    raw_metadata: { bindings: [] },
  });
  s3.putText("deploy/wasm-demo/wasm-demo-v1/index.js", source);
  s3.putBytes("deploy/wasm-demo/wasm-demo-v1/add.wasm", ADD_WASM);
}

const bucketBootCredentials = {
  AWS_ACCESS_KEY_ID: "fixture-access",
  AWS_SECRET_ACCESS_KEY: "fixture-secret",
  AWS_REGION: "auto",
  AWS_EC2_METADATA_DISABLED: "true",
};

Deno.test("celld serves a deployed wasm module as a compiled import", async () => {
  const s3 = new S3Fixture();
  await seedWasmDeployment(
    s3,
    `import addModule from "./add.wasm";
     const { exports } = new WebAssembly.Instance(addModule);
     export default {
       fetch() {
         // The import is the compiled module (Wrangler's CompiledWasm rule),
         // and the host's handoff table must not be visible to a bundle
         // enumerating globalThis.
         const enumerable = Object.prototype.propertyIsEnumerable
           .call(globalThis, "__wasmModules");
         return new Response(
           "sum:" + exports.add(2, 3) +
             ":" + (addModule instanceof WebAssembly.Module) +
             ":" + enumerable,
         );
       },
     };`,
    ["wasm-v1"],
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-wasm-deploy-" });
  const { child, origin } = await start(
    { ...bucketBootCredentials, CELLD_NODE: "node-wasm", CELLD_TEST_DATA_DIR: dataDir },
    ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"],
  );
  try {
    assertEquals(await (await fetch(`${origin}/`)).text(), "sum:5:true:false");
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld refuses a deployment requiring an unknown feature", async () => {
  const s3 = new S3Fixture();
  await seedWasmDeployment(
    s3,
    `export default { fetch() { return new Response("unreachable"); } };`,
    ["wasm-v9"],
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-wasm-gate-" });
  // The gate rejects at load, before any worker exists: startup fails and
  // names the feature, instead of partially deserializing the manifest and
  // dying somewhere inside worker load.
  await assertRejects(
    () =>
      start(
        { ...bucketBootCredentials, CELLD_NODE: "node-gate", CELLD_TEST_DATA_DIR: dataDir },
        ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"],
      ),
    Error,
    "wasm-v9",
  );
  await s3.server.shutdown();
  await Deno.remove(dataDir, { recursive: true });
});

Deno.test("celld loads wasm-bindgen-shaped SDK exports", async () => {
  const s3 = new S3Fixture();
  // What workers-rs actually emits: the entrypoint class arrives wrapped in
  // a Proxy (so the prototype walk must go through Reflect), fetch lives on
  // the prototype rather than as an own property, and the SDK sniffs
  // bindings by constructor.name.
  await seedWorkerDeployment(
    s3,
    `import { WorkerEntrypoint } from "cloudflare:workers";
     export class Counter {
       constructor(ctx) { this.ctx = ctx; }
       fetch() { return new Response("counter"); }
     }
     class Main extends WorkerEntrypoint {
       async fetch(request) {
         return new Response("proxied:" + this.env.COUNTER.constructor.name);
       }
     }
     export default new Proxy(Main, {});`,
    "sdk-v1",
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-sdk-shapes-" });
  const { child, origin } = await start(
    { ...bucketBootCredentials, CELLD_NODE: "node-sdk", CELLD_TEST_DATA_DIR: dataDir },
    ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"],
  );
  try {
    assertEquals(
      await (await fetch(`${origin}/`)).text(),
      "proxied:DurableObjectNamespace",
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

async function waitForReplica(s3: S3Fixture): Promise<void> {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    if ([...s3.objects.keys()].some((key) => key.includes("/ltx/"))) {
      await new Promise((resolve) => setTimeout(resolve, 300));
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  throw new Error("the replicator did not publish a replica");
}

/** How many times the replica lane has fetched an LTX object. */
function ltxObjectReads(s3: S3Fixture): number {
  return s3.requests.filter(
    (request) => request.method === "GET" && request.key.includes("/ltx/"),
  ).length;
}

Deno.test("celld enrolls and serves with managed storage credentials", async () => {
  const s3 = new S3Fixture();
  s3.requiredSignedAccessKey = "managed-access";
  s3.requiredSignedSessionToken = "managed-session";
  const source = `
    export class Counter {
      constructor(state) { this.storage = state.storage; }
      async fetch() {
        const count = (await this.storage.get("count")) ?? 0;
        await this.storage.put("count", count + 1);
        this.storage.sql.exec(
          "CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)"
        );
        this.storage.sql.exec(
          "INSERT OR REPLACE INTO notes (id, body) VALUES (?, ?)",
          1,
          "managed-" + (count + 1),
        );
        return new Response(String(count + 1));
      }
    }
    export default {
      fetch(request, env) {
        if (new URL(request.url).pathname === "/health") {
          return new Response("managed-worker-health");
        }
        const id = env.COUNTER.idFromName("managed");
        return env.COUNTER.get(id).fetch(request);
      }
    };`;
  const control = new ControlPlaneFixture(s3, source);
  const configDir = await Deno.makeTempDir({ prefix: "celld-managed-config-" });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-managed-data-" });
  const managed = await start({
    CELLD_CONTROL_URL: control.origin(),
    CELLD_CONFIG_DIR: configDir,
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_NODE: "node-managed",
    CELLD_PRESENCE_HEARTBEAT_MS: "50",
    AWS_ACCESS_KEY_ID: "poisoned-ambient-access",
    AWS_SECRET_ACCESS_KEY: "poisoned-ambient-secret",
    AWS_SESSION_TOKEN: "poisoned-ambient-session",
    AWS_REGION: "poisoned-region",
    AWS_EC2_METADATA_DISABLED: "true",
  }, ["--control-plane"]);
  try {
    const servingDeadline = Date.now() + 5_000;
    while (
      !control.presenceMessages.some((message) => message.serving === true) &&
      Date.now() < servingDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(
      control.presenceMessages.some((message) => message.serving === true),
      "managed presence must report the core's established node authority",
    );
    assertEquals(await (await fetch(`${managed.origin}/health`)).text(), "managed-worker-health");
    assertEquals(
      await (await fetch(`${managed.origin}/counter?name=managed`)).text(),
      "1",
    );
    const residentDeadline = Date.now() + 5_000;
    while (
      !control.presenceMessages.some((message) =>
        message.owned_cells === 1 &&
        Array.isArray(message.cells) &&
        (message.cells as Array<{ id?: string; epoch?: number }>).some((cell) =>
          /^Counter:[0-9a-f]{64}$/.test(cell.id ?? "") && cell.epoch === 1
        )
      ) && Date.now() < residentDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(
      control.presenceMessages.some((message) =>
        message.owned_cells === 1 &&
        Array.isArray(message.cells) &&
        (message.cells as Array<{ id?: string; epoch?: number }>).some((cell) =>
          /^Counter:[0-9a-f]{64}$/.test(cell.id ?? "") && cell.epoch === 1
        )
      ),
      "managed presence must expose the exact published cell epoch",
    );
    const resident = (control.presenceMessages.findLast((message) =>
      message.owned_cells === 1 && Array.isArray(message.cells)
    )?.cells as Array<{ id: string; epoch: number }>)[0];
    const presence = control.presenceRequests[0];
    assertEquals(presence.authorization, "Bearer managed-installation-token");
    assertEquals(presence.url.searchParams.get("node_session_id"), "node-managed");
    assertEquals(presence.url.searchParams.get("advertise"), managed.internalOrigin.slice(7));
    assertEquals(presence.url.searchParams.get("listen"), managed.origin.slice(7));
    // The deployment features come from the shared list beside the gate that
    // enforces them, so this string moves whenever a feature lands.
    assertEquals(
      presence.capabilities,
      "assets-v1,cron-v1,d1-v1,sqlite-vec-v1,wasm-v1,sqlite-explorer-v1,sqlite-explorer-v2",
    );
    assert(presence.hostname);

    const activeInspection = await control.explorer({
      operation: "inspect_cell",
      cell_id: resident.id,
      table: "notes",
      target_node_session_id: "node-managed",
    });
    assertEquals(activeInspection.ok, true);
    const activeResult = activeInspection.result as {
      cell_id: string;
      epoch: number;
      source: string;
      preview: {
        table: string;
        columns: string[];
        rows: Array<Array<{ type: string; value: string }>>;
      };
    };
    assertEquals(activeResult.cell_id, resident.id);
    assertEquals(activeResult.epoch, resident.epoch);
    assertEquals(activeResult.source, "active");
    assertEquals(activeResult.preview.table, "notes");
    assertEquals(activeResult.preview.columns, ["id", "body"]);
    assertEquals(activeResult.preview.rows[0], [
      { type: "integer", value: "1" },
      { type: "text", value: "managed-1", bytes: 9, truncated: false },
    ]);

    await waitForReplica(s3);
    const presenceBeforeEviction = control.presenceMessages.length;
    assert((await fetch(`${internal(managed.origin)}/evict/${resident.id}`)).ok);
    const hibernationDeadline = Date.now() + 5_000;
    while (
      !control.presenceMessages.slice(presenceBeforeEviction).some((message) =>
        message.owned_cells === 0
      ) && Date.now() < hibernationDeadline
    ) {
      await new Promise((resolve) =>
        setTimeout(resolve, 20)
      );
    }
    assert(
      control.presenceMessages.slice(presenceBeforeEviction).some((message) =>
        message.owned_cells === 0
      ),
      "managed presence must withdraw the cell before replicated inspection",
    );
    const list = await control.explorer({ operation: "list_cells", cursor: null });
    assertEquals(list.ok, true);
    assert((list.result as { cells: string[] }).cells.includes(resident.id));
    const replicatedInspection = await control.explorer({
      operation: "inspect_cell",
      cell_id: resident.id,
      table: "notes",
    });
    assertEquals(replicatedInspection.ok, true);
    assertEquals(
      (replicatedInspection.result as { source: string }).source,
      "replicated",
    );
    assertEquals(
      (replicatedInspection.result as { preview: { rows: unknown[] } }).preview.rows[0],
      activeResult.preview.rows[0],
    );
    s3.failReplicaReads = true;
    // Count the attempts, not the elapsed time. The retry policy is what
    // bounds this path, and a count is exact where a stopwatch is a race:
    // the store answers at once, so every extra attempt is pure backoff the
    // caller waits through. The default policy sent eleven.
    const ltxReadsBefore = ltxObjectReads(s3);
    const hungInspection = control.explorer({
      operation: "inspect_cell",
      cell_id: resident.id,
      table: "notes",
    });
    try {
      await new Promise((resolve) => setTimeout(resolve, 100));
      const health = await fetch(`${managed.origin}/health`, {
        signal: AbortSignal.timeout(1_000),
      });
      assert(health.ok, "a failing explorer restore must not block ordinary ingress");
      assertEquals(await health.text(), "managed-worker-health");
      const failedInspection = await hungInspection;
      assertEquals(failedInspection.ok, false);
      assertEquals(failedInspection.error, "inspection_failed");
      const attempts = ltxObjectReads(s3) - ltxReadsBefore;
      assert(
        attempts <= 6,
        `a definite replica read must stop retrying; it made ${attempts} attempts`,
      );
    } finally {
      s3.failReplicaReads = false;
    }

    // A store that answers with an error is bounded by the replica retry
    // policy. A store that stops answering is not, so the exploration carries
    // a deadline of its own. Without it this request never completes, and the
    // presence loop runs the handler inline, so every later message waits
    // behind it.
    s3.stallReplicaReads = true;
    const stalledInspection = control.explorer({
      operation: "inspect_cell",
      cell_id: resident.id,
      table: "notes",
    });
    try {
      const startedAtMs = Date.now();
      const timedOut = await stalledInspection;
      const elapsedMs = Date.now() - startedAtMs;
      assertEquals(timedOut.ok, false);
      assertEquals(
        timedOut.error,
        "inspection_timed_out",
        "a stalled store must end the exploration with a deadline, not silence",
      );
      assert(
        elapsedMs < 7_000,
        `the deadline must land before the caller gives up; took ${elapsedMs}ms`,
      );
    } finally {
      s3.stallReplicaReads = false;
      s3.releaseStalledReplicaReads();
    }

    assertEquals(
      await (await fetch(`${managed.origin}/counter?name=managed`)).text(),
      "2",
      "read-only exploration must not mutate or claim the cell",
    );
    // Every accepted request was sigv4-signed with the managed key -- the
    // fixture 403s anything else -- so serving writes at all proves the
    // replicator inherited the managed credentials, not the poisoned
    // ambient ones.
    assert(s3.signedAccessKeys.has("managed-access"));
    assert(!s3.signedAccessKeys.has("poisoned-ambient-access"));
    const installation = JSON.parse(
      await Deno.readTextFile(`${configDir}/cloud.json`),
    );
    if (Deno.build.os !== "windows") {
      const mode = (await Deno.stat(`${configDir}/cloud.json`)).mode;
      assertEquals((mode ?? 0) & 0o777, 0o600);
    }
    assertEquals(installation.installation_token, "managed-installation-token");
    assertEquals(installation.credential_handoff_id, null);
    assertEquals(installation.storage.access_key_id, "managed-access");
    assert(s3.objects.has("deploy/current.json"));
    assertEquals(
      control.requests.find((request) =>
        request.path === "/api/agent/commands/managed-command/complete"
      )?.body,
      { success: true, error: null },
    );
    assertEquals(
      control.requests.map((request) => request.path).slice(0, 3),
      [
        "/api/instances/claims",
        "/api/instances/claims/token",
        "/api/agent/credentials/ack",
      ],
    );
    const diagnosed = await runCli([
      "diagnose",
      "--control-plane",
      "--listen",
      "127.0.0.1:0",
    ], {
      CELLD_CONFIG_DIR: configDir,
      AWS_ACCESS_KEY_ID: "poisoned-ambient-access",
      AWS_SECRET_ACCESS_KEY: "poisoned-ambient-secret",
      AWS_SESSION_TOKEN: "poisoned-ambient-session",
      AWS_REGION: "poisoned-region",
      AWS_EC2_METADATA_DISABLED: "true",
    });
    assert(diagnosed.success, diagnosed.stderr);
    assert(diagnosed.stdout.includes("ok peer node-managed"));
  } finally {
    await stop(managed.child, managed.origin);
    await control.server.shutdown();
    await s3.server.shutdown();
    await Deno.remove(configDir, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld accepts a supported managed SQLite migration", async () => {
  if (Deno.build.os === "windows") return;
  const s3 = new S3Fixture();
  s3.requiredSignedAccessKey = "managed-access";
  s3.requiredSignedSessionToken = "managed-session";
  await seedWorkerDeployment(
    s3,
    `export default { fetch() { return new Response("existing-deployment"); } };`,
    "managed-existing-v1",
  );
  const control = new ControlPlaneFixture(
    s3,
    `export class Counter { fetch() { return new Response("supported-migration"); } }
     export default { fetch(request, env) { return env.COUNTER.get(env.COUNTER.idFromName("x")).fetch(request); } };`,
  );
  const configDir = await Deno.makeTempDir({ prefix: "celld-managed-accept-config-" });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-managed-accept-data-" });
  const managed = await start({
    CELLD_CONTROL_URL: control.origin(),
    CELLD_CONFIG_DIR: configDir,
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_NODE: "node-managed-accept",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
    AWS_ACCESS_KEY_ID: "poisoned-ambient-access",
    AWS_SECRET_ACCESS_KEY: "poisoned-ambient-secret",
    AWS_SESSION_TOKEN: "poisoned-ambient-session",
    AWS_REGION: "poisoned-region",
    AWS_EC2_METADATA_DISABLED: "true",
  }, ["--control-plane"]);
  try {
    const completion = await waitForManagedCommandCompletion(control);
    assertEquals(completion, { success: true, error: null });
    assertEquals(
      control.requests.filter((request) => request.path === "/modules/index.js").length,
      1,
    );
    assertEquals(s3.read("deploy/current.json").version, "managed-v1");
    assert(s3.objects.has("deploy/counter/managed-v1/index.js"));
    assert(s3.objects.has("deploy/counter/managed-v1/manifest.json"));
  } finally {
    await stop(managed.child, managed.origin);
    await control.server.shutdown();
    await s3.server.shutdown();
    await Deno.remove(configDir, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
});

async function assertManagedDeploymentRefused(
  suffix: string,
  expectedError: string,
  mutateDeployment: (deployment: Record<string, unknown>) => void,
  expectedModuleDownloads = 0,
): Promise<void> {
  if (Deno.build.os === "windows") return;
  const s3 = new S3Fixture();
  s3.requiredSignedAccessKey = "managed-access";
  s3.requiredSignedSessionToken = "managed-session";
  await seedWorkerDeployment(
    s3,
    `export default { fetch() { return new Response("existing-deployment"); } };`,
    "managed-existing-v1",
  );
  const control = new ControlPlaneFixture(
    s3,
    `export class Counter { fetch() { return new Response("refused-deployment"); } }
     export default { fetch(request, env) { return env.COUNTER.get(env.COUNTER.idFromName("x")).fetch(request); } };`,
    mutateDeployment,
  );
  const configDir = await Deno.makeTempDir({ prefix: `celld-managed-${suffix}-config-` });
  const dataDir = await Deno.makeTempDir({ prefix: `celld-managed-${suffix}-data-` });
  const managed = await start({
    CELLD_CONTROL_URL: control.origin(),
    CELLD_CONFIG_DIR: configDir,
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_NODE: `node-managed-${suffix}`,
    AWS_ACCESS_KEY_ID: "poisoned-ambient-access",
    AWS_SECRET_ACCESS_KEY: "poisoned-ambient-secret",
    AWS_SESSION_TOKEN: "poisoned-ambient-session",
    AWS_REGION: "poisoned-region",
    AWS_EC2_METADATA_DISABLED: "true",
  }, ["--control-plane"]);
  try {
    assertEquals(await (await fetch(`${managed.origin}/`)).text(), "existing-deployment");
    const completion = await waitForManagedCommandCompletion(control);
    assertEquals(completion.success, false);
    assert(
      String(completion.error).includes(expectedError),
      `unexpected managed deployment error: ${JSON.stringify(completion)}`,
    );
    assertEquals(
      control.requests.filter((request) => request.path === "/modules/index.js").length,
      expectedModuleDownloads,
      "the receiver crossed the wrong artifact-download boundary",
    );
    assertEquals(
      s3.requests.filter((request) => request.method === "PUT" && request.key.startsWith("deploy/"))
        .length,
      0,
      "a refused command must not write an immutable manifest, module, or pointer",
    );
    assertEquals(s3.read("deploy/current.json").version, "managed-existing-v1");
  } finally {
    await stop(managed.child, managed.origin);
    await control.server.shutdown();
    await s3.server.shutdown();
    await Deno.remove(configDir, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
}

Deno.test("celld refuses unsupported managed class migrations before publication", async () => {
  await assertManagedDeploymentRefused("migration-refusal", "renamed_classes", (deployment) => {
    const manifest = deployment.manifest as Record<string, unknown>;
    const rawMetadata = manifest.raw_metadata as Record<string, unknown>;
    rawMetadata.migrations = {
      old_tag: "v1",
      new_tag: "v2",
      steps: [
        { new_sqlite_classes: ["Counter"] },
        { renamed_classes: [{ from: "Counter", to: "RenamedCounter" }] },
      ],
    };
  });
});

Deno.test("celld refuses a managed module transport mismatch before publication", async () => {
  await assertManagedDeploymentRefused("module-refusal", "transport modules", (deployment) => {
    const modules = deployment.modules as Array<Record<string, unknown>>;
    modules[0].name = "different.js";
  });
});

Deno.test("celld refuses a downloaded managed module with the wrong size", async () => {
  await assertManagedDeploymentRefused(
    "module-size-refusal",
    "size mismatch",
    (deployment) => {
      const manifest = deployment.manifest as Record<string, unknown>;
      const modules = manifest.modules as Array<Record<string, unknown>>;
      modules[0].bytes = Number(modules[0].bytes) + 1;
    },
    1,
  );
});

Deno.test("celld reloads a live managed deployment notification", async () => {
  if (Deno.build.os === "windows") return;
  const s3 = new S3Fixture();
  s3.requiredSignedAccessKey = "managed-access";
  s3.requiredSignedSessionToken = "managed-session";
  const source = (version: string) => `
    export class Counter {
      constructor(state) { this.storage = state.storage; }
      async fetch() {
        const count = (await this.storage.get("count")) ?? 0;
        const createdBy = (await this.storage.get("created_by")) ?? ${JSON.stringify(version)};
        await this.storage.put({ count: count + 1, created_by: createdBy });
        return Response.json({
          version: ${JSON.stringify(version)},
          created_by: createdBy,
          count: count + 1,
        });
      }
    }
    export default {
      fetch(request, env) {
        const id = env.COUNTER.idFromName("managed-live-state");
        return env.COUNTER.get(id).fetch(request);
      }
    };`;
  const control = new ControlPlaneFixture(s3, source("managed-live-v1"));
  const configDir = await Deno.makeTempDir({ prefix: "celld-managed-reload-config-" });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-managed-reload-data-" });
  const managed = await start({
    CELLD_CONTROL_URL: control.origin(),
    CELLD_CONFIG_DIR: configDir,
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_NODE: "node-managed-reload",
    CELLD_TTL_MS: "500",
    CELLD_PRESENCE_HEARTBEAT_MS: "50",
    AWS_ACCESS_KEY_ID: "poisoned-ambient-access",
    AWS_SECRET_ACCESS_KEY: "poisoned-ambient-secret",
    AWS_SESSION_TOKEN: "poisoned-ambient-session",
    AWS_REGION: "poisoned-region",
    AWS_EC2_METADATA_DISABLED: "true",
  }, ["--control-plane"]);
  try {
    const initial = await (await fetch(`${managed.origin}/`)).json() as Record<string, unknown>;
    assertEquals(initial.version, "managed-live-v1");
    assertEquals(initial.created_by, "managed-live-v1");
    assert(
      Number.isSafeInteger(initial.count) && (initial.count as number) >= 1,
      `v1 did not create a counter: ${JSON.stringify(initial)}`,
    );
    const initialLease = s3.read("nodes/node-managed-reload.json");
    const presenceConnections = control.presenceRequests.length;
    await seedWorkerDeployment(s3, source("managed-live-v2"), "managed-v2");
    control.notifyDeploymentCurrent("managed-v2");

    const deadline = Date.now() + 15_000;
    let observed: Record<string, unknown> | undefined;
    while (Date.now() < deadline) {
      try {
        const candidate = await (await fetch(`${managed.origin}/`, {
          signal: AbortSignal.timeout(500),
        })).json() as Record<string, unknown>;
        if (candidate.version === "managed-live-v2") {
          observed = candidate;
          break;
        }
      } catch {
        // The listener is briefly unavailable while the process image is
        // replaced. The same child PID and installation must come back.
      }
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assert(observed, "the replacement image never served managed-live-v2");
    assertEquals(observed.version, "managed-live-v2");
    assertEquals(
      observed.created_by,
      "managed-live-v1",
      "deployment exec must retain Durable Object storage created by v1",
    );
    assert(
      Number.isSafeInteger(observed.count) &&
        (observed.count as number) > (initial.count as number),
      `deployment exec reset the counter: ${JSON.stringify(observed)}`,
    );
    const continued = await (await fetch(`${managed.origin}/`)).json() as Record<string, unknown>;
    assertEquals(continued, {
      version: "managed-live-v2",
      created_by: "managed-live-v1",
      count: (observed.count as number) + 1,
    });
    const presenceDeadline = Date.now() + 5_000;
    while (
      control.presenceRequests.length <= presenceConnections &&
      Date.now() < presenceDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(
      control.presenceRequests.length > presenceConnections,
      "the re-exec must reconnect managed presence",
    );
    const reloadedLease = s3.read("nodes/node-managed-reload.json");
    assertEquals(
      reloadedLease.ownership_index_generation,
      initialLease.ownership_index_generation,
      "deployment exec must retain the live node-lease generation",
    );
    assertEquals(
      reloadedLease.probe_public_key,
      initialLease.probe_public_key,
      "deployment exec must retain the advertised diagnostic signer",
    );
    assertEquals(s3.read("deploy/current.json").version, "managed-v2");
  } finally {
    await stop(managed.child, managed.origin);
    await control.server.shutdown();
    await s3.server.shutdown();
    await Deno.remove(configDir, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld rebuilds every managed adapter after a live credential rotation", async () => {
  if (Deno.build.os === "windows") return;
  const s3 = new S3Fixture();
  s3.requiredSignedAccessKey = "managed-access";
  s3.requiredSignedSessionToken = "managed-session";
  const expectedBody = `managed-rotation-${crypto.randomUUID()}`;
  await seedWorkerDeployment(
    s3,
    `export default { fetch() { return new Response(${JSON.stringify(expectedBody)}); } };`,
    "managed-rotation-v1",
  );
  const control = new ControlPlaneFixture(s3);
  const configDir = await Deno.makeTempDir({ prefix: "celld-managed-rotation-config-" });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-managed-rotation-data-" });
  await Deno.writeTextFile(
    `${configDir}/cloud.json`,
    JSON.stringify({
      version: 1,
      credential_version: 1,
      installation_id: "inst_managed_rotation",
      installation_token: "managed-installation-token",
      fleet_id: "fleet-managed",
      environment_id: "environment-managed",
      control_url: control.origin(),
      environment: "prod",
      script_name: "counter",
      storage: {
        bucket: "managed-test",
        endpoint: s3.origin(),
        region: "auto",
        access_key_id: "managed-access",
        secret_access_key: "managed-secret",
        session_token: "managed-session",
      },
    }),
  );
  const managed = await start({
    CELLD_CONFIG_DIR: configDir,
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_NODE: "node-managed-rotation",
    CELLD_TTL_MS: "5000",
    CELLD_PRESENCE_HEARTBEAT_MS: "50",
    AWS_ACCESS_KEY_ID: "poisoned-ambient-access",
    AWS_SECRET_ACCESS_KEY: "poisoned-ambient-secret",
    AWS_SESSION_TOKEN: "poisoned-ambient-session",
    AWS_REGION: "poisoned-region",
    AWS_EC2_METADATA_DISABLED: "true",
  }, ["--control-plane"]);
  try {
    assertEquals(await (await fetch(`${managed.origin}/`)).text(), expectedBody);
    const initialLease = s3.read("nodes/node-managed-rotation.json");
    assert(
      control.presenceRequests.some((request) =>
        request.authorization === "Bearer managed-installation-token"
      ),
      "the running process must begin on credential version one",
    );
    assert(s3.signedAccessKeys.has("managed-access"));

    control.stageCredentialRotation();
    const refreshed = await runCli(["credentials", "refresh"], {
      CELLD_CONFIG_DIR: configDir,
      RUST_LOG: "error",
    });
    assert(refreshed.success, refreshed.stderr);
    assert(refreshed.stdout.includes("version 2"));

    // Acknowledgement revokes version one. From this edge onward, every
    // credentialed adapter must use the replacement; ordinary ingress should
    // return after the process image rebuilds.
    s3.requiredSignedAccessKey = "managed-access-v2";
    s3.requiredSignedSessionToken = "managed-session-v2";
    const deadline = Date.now() + 15_000;
    let observedBody = "";
    while (Date.now() < deadline) {
      try {
        observedBody = await (await fetch(`${managed.origin}/`, {
          signal: AbortSignal.timeout(500),
        })).text();
      } catch {
        // Re-exec briefly releases the listener before rebinding the same
        // address; the original child PID remains the supervised process.
      }
      if (
        observedBody === expectedBody &&
        control.presenceRequests.some((request) =>
          request.authorization === "Bearer managed-installation-token-v2"
        ) &&
        s3.signedAccessKeys.has("managed-access-v2")
      ) {
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assertEquals(observedBody, expectedBody);
    assert(
      control.presenceRequests.some((request) =>
        request.authorization === "Bearer managed-installation-token-v2"
      ),
      "presence must reconnect with the replacement installation token",
    );
    assert(
      s3.signedAccessKeys.has("managed-access-v2"),
      "ordinary and lease S3 clients must be rebuilt with the replacement access key",
    );
    // observedBody is a counter write acked under v2-only signing (the
    // fixture 403s everything else), so the replicator was rebuilt too.
    const rotatedLease = s3.read("nodes/node-managed-rotation.json");
    assertEquals(
      rotatedLease.ownership_index_generation,
      initialLease.ownership_index_generation,
      "exec must retain the exact live node-lease generation",
    );
    assertEquals(
      rotatedLease.probe_public_key,
      initialLease.probe_public_key,
      "exec must retain the diagnostic signing identity advertised by the lease",
    );
    const rotatedPresence = control.presenceRequests.find((request) =>
      request.authorization === "Bearer managed-installation-token-v2"
    );
    assertEquals(rotatedPresence?.url.searchParams.get("node_session_id"), "node-managed-rotation");
    const config = JSON.parse(await Deno.readTextFile(`${configDir}/cloud.json`));
    assertEquals(config.credential_version, 2);
    assertEquals(config.credential_handoff_id, null);
    assertEquals(config.previous_credential, null);
  } finally {
    await stop(managed.child, managed.origin);
    await control.server.shutdown();
    await s3.server.shutdown();
    await Deno.remove(configDir, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld restores a taken-over cell through the production replicator", async () => {
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const firstData = await Deno.makeTempDir({ prefix: "celld-repl-first-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-repl-second-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  const first = await start(
    { ...credentials, CELLD_NODE: "node-a", CELLD_TEST_DATA_DIR: firstData },
    args,
  );
  try {
    assertEquals(await (await fetch(`${first.origin}/counter?name=replicated`)).text(), "1");
    assertEquals(await (await fetch(`${first.origin}/counter?name=replicated`)).text(), "2");
    await waitForReplica(s3);
  } finally {
    await stop(first.child, first.origin);
  }

  const lease = s3.read("nodes/node-a.json");
  s3.seed("nodes/node-a.json", { ...lease, expires_ms: Date.now() - 1 });
  const second = await start(
    { ...credentials, CELLD_NODE: "node-b", CELLD_TEST_DATA_DIR: secondData },
    args,
  );
  try {
    assertEquals(await (await fetch(`${second.origin}/counter?name=replicated`)).text(), "3");
  } finally {
    await stop(second.child, second.origin);
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

Deno.test("celld redispatches around a dead owner without running a request twice", async () => {
  // The redispatch policy is proven pure in the deterministic suite: an
  // ambiguous attempt is never retried, and a retry of any other class runs at
  // most once. This covers the one class a live process can demonstrate
  // end to end -- an owner that is gone, so the connection never lands and the
  // redispatch is provably safe.
  //
  // It does not cover a live peer answering "not mine", which is the sharper
  // question: whether that peer resolved ownership before running the handler
  // or after. Evicting a cell invalidates the routers' cached routes, so the
  // stale-route case cannot be constructed this way -- an attempt to test it
  // here passed with redispatch disabled entirely, proving nothing. Left
  // uncovered rather than covered badly.
  //
  // A counter is the right subject: it reports its own count, so a request
  // that ran twice is not a timing artefact to be argued about, it is a
  // number that is too big.
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const ownerData = await Deno.makeTempDir({ prefix: "celld-amo-owner-" });
  const routerData = await Deno.makeTempDir({ prefix: "celld-amo-router-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];

  const owner = await start(
    { ...credentials, CELLD_NODE: "amo-owner", CELLD_TEST_DATA_DIR: ownerData },
    args,
  );
  const router = await start(
    { ...credentials, CELLD_NODE: "amo-router", CELLD_TEST_DATA_DIR: routerData },
    args,
  );

  const seen: string[] = [];
  try {
    // The owner takes the cell, and the router learns the route by using it,
    // so what follows is a genuinely stale cached route rather than a cold
    // lookup that would never have been wrong.
    seen.push(await (await fetch(`${owner.origin}/counter?name=amo`)).text());
    seen.push(await (await fetch(`${router.origin}/counter?name=amo`)).text());

    // The owner goes away with its route still cached on the router, and its
    // lease is expired so the cell may legitimately move. Every request from
    // here fails against a node that is gone and has to be redispatched.
    await stop(owner.child, owner.origin);
    const lease = s3.read("nodes/amo-owner.json");
    s3.seed("nodes/amo-owner.json", { ...lease, expires_ms: Date.now() - 1 });

    for (let i = 0; i < 8; i++) {
      seen.push(await (await fetch(`${router.origin}/counter?name=amo`)).text());
    }
  } finally {
    await stop(router.child, router.origin);
    await s3.server.shutdown();
    await Deno.remove(ownerData, { recursive: true });
    await Deno.remove(routerData, { recursive: true });
  }

  // Ten requests, so the counter must read exactly one through ten. A repeat
  // means a redispatch ran a request the first attempt had already run; a gap
  // means one ran and its answer was thrown away, which is the same bug seen
  // from the other side.
  assertEquals(
    seen,
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"],
    `counter observed ${JSON.stringify(seen)}; a repeat is a double run`,
  );
});

// The node-lease TTL both regression tests below give the observed node.
const routerLeaseTtlMs = 1_000;
// Watch two complete TTLs. One TTL can be spanned by a single lease, so a
// shorter window cannot tell a running renewal timer from a stalled one.
const routerObservationMs = routerLeaseTtlMs * 2;
// How many renewals must commit inside that window. The ttl/3 cadence produces
// five or six, and this leaves room for the scheduler without accepting a
// window that only one stale lease covers.
const routerRenewalsRequired = 4;

// Forwarded requests driven before the observed window opens. Measured on this
// corpus: an unread stdout pipe carries about 800 bytes of `info` records per
// request, it passes the 60 KiB assertion at about 76 requests, and it stops
// accumulating at its 63594-byte capacity at about 90. Driving 300 is a
// deliberate overshoot, and it costs nothing because a full pipe accumulates
// nothing more. The overshoot buys the property that matters: the window this
// test judges opens well inside the period when the sink is certainly blocked.
const logDriveRequests = 300;

/** The lease writes one node published, in the order the fixture received them. */
function nodeLeaseTrace(s3: S3Fixture, node: string): NodeLeaseWriteObservation[] {
  return s3.nodeLeaseWrites
    .filter((write) => write.key === `nodes/${node}.json`)
    .map((write) => ({ ...write }));
}

function committedNodeLeaseTrace(
  writes: readonly NodeLeaseWriteObservation[],
): NodeLeaseWriteObservation[] {
  return writes.filter((write) =>
    write.responseStatus === 200 && write.committedAtMs !== null && write.expiresMs !== null
  );
}

// Harness drift allowed before a lease write counts as late. The fixture
// stamps `attemptedAtMs` inside its own request handler, which shares one
// event loop with the flood, so the stamp can trail the true arrival.
const leaseLatenessMarginMs = routerLeaseTtlMs / 3;

/**
 * The first committed lease write the fixture received after the prior
 * committed record's `expires_ms`, if the trace holds one.
 *
 * The fixture stamps `attemptedAtMs` before it answers, so the engine observed
 * the write complete at an equal or later instant. A write that late extended
 * nothing: every peer was already entitled to read the prior record, find it
 * dead, and seize this node's cells. That much needs no epsilon, and it holds
 * in one direction only, which is the direction this suite asserts.
 *
 * `assertNoLeaseResurrection` then demands a halt, and a halt follows from the
 * engine's clock rather than from the harness's, so the predicate carries
 * `leaseLatenessMarginMs` of slack. A stall in the test process therefore
 * cannot fabricate a late write and fail a healthy engine.
 */
function lateNodeLeaseWrite(
  writes: readonly NodeLeaseWriteObservation[],
): { index: number; committed: NodeLeaseWriteObservation[] } | null {
  const committed = committedNodeLeaseTrace(writes);
  for (let index = 1; index < committed.length; index++) {
    if (
      committed[index].attemptedAtMs >=
        committed[index - 1].expiresMs! + leaseLatenessMarginMs
    ) {
      return { index, committed };
    }
  }
  return null;
}

/**
 * The anti-resurrection property, asserted from the bucket's own request log.
 * A late write must be the last thing this node ever published, and the node
 * must halt on it. Rewriting `nodes/<node>.json` does not retract a takeover
 * already in flight, so resurrecting the lease here is precisely how two nodes
 * end up serving one cell (see `complete_node_lease_write` in
 * `celld/crates/logic/lib.rs`).
 */
function assertNoLeaseResurrection(
  writes: readonly NodeLeaseWriteObservation[],
  exit: Deno.CommandStatus | null,
  diagnostic: string,
): void {
  const late = lateNodeLeaseWrite(writes);
  if (!late) return;
  assertEquals(
    late.committed.length - 1,
    late.index,
    `a node-lease write landed after the prior record's expiry, so the node must publish no further lease\n${diagnostic}`,
  );
  assertEquals(
    exit?.code ?? null,
    3,
    `a node-lease write landed after the prior record's expiry, so the node must self-fence\n${diagnostic}`,
  );
}

/**
 * Wait, with a bound, for a halt that a late lease write has already made
 * mandatory. Without this the trace can be read in the gap between the write
 * completing and the halt landing, which reads a fence in flight as a
 * resurrection.
 */
async function settleLeaseFence(
  writes: () => NodeLeaseWriteObservation[],
  exit: () => Deno.CommandStatus | null,
): Promise<void> {
  if (!lateNodeLeaseWrite(writes())) return;
  const deadline = Date.now() + 5_000;
  while (Date.now() < deadline && exit() === null) {
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}

/** The committed lease writes that landed inside a window two TTLs long. */
function renewalsInWindow(
  committed: readonly NodeLeaseWriteObservation[],
  startedAtMs: number,
): NodeLeaseWriteObservation[] {
  return committed.filter((write) =>
    write.committedAtMs! >= startedAtMs &&
    write.committedAtMs! <= startedAtMs + routerObservationMs
  );
}

function leaseDiagnostic(
  writes: readonly NodeLeaseWriteObservation[],
  originMs: number,
  extra: Record<string, unknown>,
): string {
  return JSON.stringify(
    {
      ...extra,
      lease_writes: writes.map((write) => ({
        attempted_offset_ms: write.attemptedAtMs - originMs,
        committed_offset_ms: write.committedAtMs === null ? null : write.committedAtMs - originMs,
        expires_offset_ms: write.expiresMs === null ? null : write.expiresMs - originMs,
        status: write.responseStatus,
        error: write.error,
      })),
    },
    null,
    2,
  );
}

Deno.test("celld renews its node lease while the diagnostic sink is blocked", async () => {
  // The release fleet reproduced this with Docker attached to journald: a
  // peer outage emitted enough synchronous warnings to stop every Tokio
  // worker, including the actor that polls the node-lease timer. Leave this
  // child's stdout pipe unread so the kernel supplies the same backpressure,
  // and drive only the traffic that fault needs to fill the pipe. A request
  // flood belongs in the next test instead: it starves the single worker of
  // CPU, which fences the node for a different and legitimate reason, and it
  // therefore hides whether the blocked sink stalled anything at all.
  //
  // The judged window opens when the drive count is complete, which is well
  // after the pipe is full, and it runs for two TTLs from there. Judging from
  // the acquisition instead would let a stall that begins when the pipe fills
  // pass, because the lease committed just before the stall stays unexpired
  // for a further TTL and would cover the rest of a window anchored that early.
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const ownerData = await Deno.makeTempDir({ prefix: "celld-log-owner-" });
  const routerData = await Deno.makeTempDir({ prefix: "celld-log-router-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  const owner = await start({
    ...credentials,
    CELLD_NODE: "log-owner",
    CELLD_TEST_DATA_DIR: ownerData,
    CELLD_TTL_MS: "10000",
  }, args);
  const routerPort = freePort();
  let router: Deno.ChildProcess | undefined;
  let routerExit: Deno.CommandStatus | null = null;
  let routerExitBeforeCleanup: Deno.CommandStatus | null = null;
  let routerExitWatch: Promise<void> | undefined;
  // Read through a typed accessor: a `let` only ever assigned from a callback
  // narrows to `null` in the checker, which loses the exit code downstream.
  const observedRouterExit = (): Deno.CommandStatus | null => routerExit;
  let driving = true;
  let drivers: Promise<unknown>[] = [];
  let driven = 0;
  let routerLogs = "";
  let observationStartedAtMs = 0;
  let filledAtMs = 0;
  let observationEndedAtMs = 0;
  let observationSatisfied = false;
  let leaseTrace: NodeLeaseWriteObservation[] = [];
  try {
    await fetch(`${owner.origin}/counter?name=log-backpressure`);
    const ownerKey = [...s3.objects.keys()].find((key) =>
      key.startsWith("cells/") && key.endsWith("/own.json")
    );
    assert(ownerKey, "the owner must publish the exercised cell");
    owner.child.kill("SIGKILL");
    await owner.child.status;

    // Keep the dead route authoritative for the complete test while the
    // router renews its own shorter lease several times.
    const ownerLease = s3.read("nodes/log-owner.json");
    s3.seed("nodes/log-owner.json", {
      ...ownerLease,
      expires_ms: Date.now() + 60_000,
    });
    router = new Deno.Command(binary, {
      env: {
        ...Deno.env.toObject(),
        ...credentials,
        CELLD_NODE: "log-router",
        CELLD_ADDR: `127.0.0.1:${routerPort}`,
        CELLD_MAX_RESIDENT_CELLS: "1",
        CELLD_TEST_DATA_DIR: routerData,
        CELLD_TTL_MS: String(routerLeaseTtlMs),
        CELLD_TOKIO_THREADS: "1",
        RUST_LOG: "info",
      },
      args,
      // Deliberately do not construct a reader until after the process exits.
      stdout: "piped",
      stderr: "null",
    }).spawn();
    // A persistent observer, not a race against a timer: a child exit that
    // arrives between two polls must still be visible to every later read.
    routerExitWatch = router.status.then((status) => {
      routerExit = status;
    });
    const routerOrigin = `http://127.0.0.1:${routerPort}`;
    const readyDeadline = Date.now() + 10_000;
    while (Date.now() < readyDeadline) {
      try {
        if ((await fetch(`${routerOrigin}/__celld/health`)).ok) break;
      } catch {
        // Still starting.
      }
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(
      (await fetch(`${routerOrigin}/__celld/health`)).ok,
      "the backpressure router must become ready",
    );

    // Anchor the window on a committed acquisition. A count of writes proves
    // nothing until this node is known to have held authority once.
    let acquisition: NodeLeaseWriteObservation | null = null;
    const acquisitionDeadline = Date.now() + 8_000;
    while (Date.now() < acquisitionDeadline && routerExit === null) {
      acquisition = committedNodeLeaseTrace(nodeLeaseTrace(s3, "log-router"))[0] ?? null;
      if (acquisition) break;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(acquisition, "the backpressure router must commit its node-lease acquisition");
    observationStartedAtMs = acquisition.committedAtMs!;

    // Two workers, paced. Every request forwards to a peer that is gone, so
    // each one costs a refused connection and emits the warning that fills
    // the pipe. The pacing keeps the single Tokio worker off its CPU limit,
    // which is what separates this fault from the flood in the next test.
    drivers = Array.from({ length: 2 }, async () => {
      while (driving) {
        await fetch(`${routerOrigin}/counter?name=log-backpressure`, {
          signal: AbortSignal.timeout(4_000),
        }).catch(() => undefined);
        driven++;
        // Stamp the instant the pipe is certainly full. The drivers carry on
        // past it, so the fault stays engaged for the whole judged window.
        if (filledAtMs === 0 && driven >= logDriveRequests) filledAtMs = Date.now();
        await new Promise((resolve) => setTimeout(resolve, 4));
      }
    });

    // Event driven, never a fixed sleep: wait for the drive volume, then for
    // two TTLs of renewal measured from there, and treat the deadline itself
    // as a failure.
    const observationDeadline = Date.now() + 25_000;
    while (Date.now() < observationDeadline) {
      if (routerExit !== null) break;
      const committed = committedNodeLeaseTrace(nodeLeaseTrace(s3, "log-router"));
      if (
        filledAtMs !== 0 &&
        Date.now() >= filledAtMs + routerObservationMs &&
        renewalsInWindow(committed, filledAtMs).length >= routerRenewalsRequired &&
        nodeLeaseTraceCoversWindow(committed, filledAtMs, filledAtMs + routerObservationMs)
      ) {
        // One event-loop turn, so a just-delivered exit notification is read
        // here rather than after the window has already been declared good.
        await new Promise((resolve) => setTimeout(resolve, 0));
        if (routerExit === null) {
          observationSatisfied = true;
          break;
        }
      }
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    await settleLeaseFence(() => nodeLeaseTrace(s3, "log-router"), observedRouterExit);
    observationEndedAtMs = Date.now();
    routerExitBeforeCleanup = observedRouterExit();
    leaseTrace = nodeLeaseTrace(s3, "log-router");
  } finally {
    driving = false;
    await Promise.allSettled(drivers);
    if (router) {
      if (routerExit === null) {
        try {
          router.kill("SIGKILL");
        } catch {
          // Already exited.
        }
      }
      await (routerExitWatch ?? router.status.then(() => undefined));
      // Drain only after exit so this test does not retain the pipe contents.
      routerLogs = await new Response(router.stdout).text();
    }
    try {
      owner.child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await s3.server.shutdown();
    await Deno.remove(ownerData, { recursive: true });
    await Deno.remove(routerData, { recursive: true });
  }

  const committed = committedNodeLeaseTrace(leaseTrace);
  const diagnostic = leaseDiagnostic(leaseTrace, observationStartedAtMs, {
    observation_ms: observationEndedAtMs - observationStartedAtMs,
    observation_satisfied: observationSatisfied,
    window_offset_ms: filledAtMs === 0 ? null : filledAtMs - observationStartedAtMs,
    renewals_in_window: filledAtMs === 0 ? null : renewalsInWindow(committed, filledAtMs).length,
    driven_requests: driven,
    log_bytes: routerLogs.length,
    late_lease_write: lateNodeLeaseWrite(leaseTrace)?.index ?? null,
    process_exit: routerExitBeforeCleanup,
  });
  assert(
    routerLogs.length >= 60 * 1024,
    `the fault must fill a normal pipe; captured only ${routerLogs.length} log bytes\n${diagnostic}`,
  );
  assert(
    routerExitBeforeCleanup === null,
    `a blocked diagnostic sink alone must not cost this node its lease\n${diagnostic}`,
  );
  assert(
    observationSatisfied,
    `the router must renew through log backpressure without a deadline\n${diagnostic}`,
  );
  assert(
    renewalsInWindow(committed, filledAtMs).length >= routerRenewalsRequired,
    `the router must keep publishing renewals while its sink is blocked; observed ${
      renewalsInWindow(committed, filledAtMs).length
    } inside the window\n${diagnostic}`,
  );
  // The cadence check. Coverage over a window two TTLs long cannot be met by
  // one stale lease, so this is what proves the renewal timer kept turning
  // after the pipe filled rather than before it.
  assert(
    nodeLeaseTraceCoversWindow(committed, filledAtMs, filledAtMs + routerObservationMs),
    `the committed lease trace must cover two complete TTLs of the blocked sink\n${diagnostic}`,
  );
  assertNoLeaseResurrection(leaseTrace, routerExitBeforeCleanup, diagnostic);
});

Deno.test("celld halts instead of resurrecting a node lease a request flood starved", async () => {
  // The same fleet, loaded instead of muzzled: two thousand concurrent
  // requests against a single Tokio worker. Either the node keeps its lease or
  // it loses it, and losing it must halt the process rather than republish a
  // record every peer already read as dead. Both answers are correct, so this
  // test waits for whichever arrives instead of sleeping for a fixed span and
  // counting writes. The sink is drained here, so the fence line is a reliable
  // observation rather than a casualty of a full pipe.
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const ownerData = await Deno.makeTempDir({ prefix: "celld-flood-owner-" });
  const routerData = await Deno.makeTempDir({ prefix: "celld-flood-router-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  const owner = await start({
    ...credentials,
    CELLD_NODE: "flood-owner",
    CELLD_TEST_DATA_DIR: ownerData,
    CELLD_TTL_MS: "10000",
  }, args);
  const routerPort = freePort();
  let router: Deno.ChildProcess | undefined;
  let routerExit: Deno.CommandStatus | null = null;
  let routerExitBeforeCleanup: Deno.CommandStatus | null = null;
  let routerExitWatch: Promise<void> | undefined;
  let routerExitAtMs = 0;
  // Read through a typed accessor: a `let` only ever assigned from a callback
  // narrows to `null` in the checker, which loses the exit code downstream.
  const observedRouterExit = (): Deno.CommandStatus | null => routerExit;
  let drain: Promise<void> | undefined;
  let flood: Promise<unknown>[] = [];
  const routerLogChunks: string[] = [];
  let outcome: "halted" | "renewing" | null = null;
  let observationStartedAtMs = 0;
  let observationEndedAtMs = 0;
  let leaseTrace: NodeLeaseWriteObservation[] = [];
  try {
    await fetch(`${owner.origin}/counter?name=flood-backpressure`);
    const ownerKey = [...s3.objects.keys()].find((key) =>
      key.startsWith("cells/") && key.endsWith("/own.json")
    );
    assert(ownerKey, "the owner must publish the exercised cell");
    owner.child.kill("SIGKILL");
    await owner.child.status;

    // The dead route stays authoritative, so every flooded request pays for a
    // lookup and a refused forward instead of resolving locally.
    const ownerLease = s3.read("nodes/flood-owner.json");
    s3.seed("nodes/flood-owner.json", {
      ...ownerLease,
      expires_ms: Date.now() + 60_000,
    });
    router = new Deno.Command(binary, {
      env: {
        ...Deno.env.toObject(),
        ...credentials,
        CELLD_NODE: "flood-router",
        CELLD_ADDR: `127.0.0.1:${routerPort}`,
        CELLD_MAX_RESIDENT_CELLS: "1",
        CELLD_TEST_DATA_DIR: routerData,
        CELLD_TTL_MS: String(routerLeaseTtlMs),
        CELLD_TOKIO_THREADS: "1",
        RUST_LOG: "info",
      },
      args,
      stdout: "piped",
      stderr: "null",
    }).spawn();
    routerExitWatch = router.status.then((status) => {
      // Stamp here, not after the await below: the halt is only corroborated
      // by when it was observed, and every later read adds lag.
      routerExitAtMs = Date.now();
      routerExit = status;
    });
    drain = (async (stream: ReadableStream<Uint8Array>) => {
      const reader = stream.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (value) routerLogChunks.push(value);
        if (done) return;
      }
    })(router.stdout);
    const routerOrigin = `http://127.0.0.1:${routerPort}`;
    const readyDeadline = Date.now() + 10_000;
    while (Date.now() < readyDeadline) {
      try {
        if ((await fetch(`${routerOrigin}/__celld/health`)).ok) break;
      } catch {
        // Still starting.
      }
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(
      (await fetch(`${routerOrigin}/__celld/health`)).ok,
      "the flooded router must become ready",
    );

    let acquisition: NodeLeaseWriteObservation | null = null;
    const acquisitionDeadline = Date.now() + 8_000;
    while (Date.now() < acquisitionDeadline && routerExit === null) {
      acquisition = committedNodeLeaseTrace(nodeLeaseTrace(s3, "flood-router"))[0] ?? null;
      if (acquisition) break;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(
      acquisition,
      "the flooded router must commit its node-lease acquisition before the load",
    );
    observationStartedAtMs = acquisition.committedAtMs!;

    flood = Array.from(
      { length: 2_000 },
      () =>
        fetch(`${routerOrigin}/counter?name=flood-backpressure`, {
          signal: AbortSignal.timeout(8_000),
        }).catch(() => undefined),
    );

    const observationDeadline = Date.now() + 15_000;
    while (Date.now() < observationDeadline) {
      if (routerExit !== null) {
        outcome = "halted";
        break;
      }
      const committed = committedNodeLeaseTrace(nodeLeaseTrace(s3, "flood-router"));
      if (
        Date.now() >= observationStartedAtMs + routerObservationMs &&
        committed.length >= 1 + routerRenewalsRequired &&
        nodeLeaseTraceCoversWindow(committed, observationStartedAtMs, Date.now())
      ) {
        await new Promise((resolve) => setTimeout(resolve, 0));
        if (routerExit === null) {
          outcome = "renewing";
          break;
        }
      }
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    await settleLeaseFence(() => nodeLeaseTrace(s3, "flood-router"), observedRouterExit);
    observationEndedAtMs = Date.now();
    routerExitBeforeCleanup = observedRouterExit();
    leaseTrace = nodeLeaseTrace(s3, "flood-router");
  } finally {
    if (router) {
      if (routerExit === null) {
        try {
          router.kill("SIGKILL");
        } catch {
          // Already exited.
        }
      }
      await (routerExitWatch ?? router.status.then(() => undefined));
      await drain;
    }
    await Promise.allSettled(flood);
    try {
      owner.child.kill("SIGKILL");
    } catch {
      // Already exited.
    }
    await s3.server.shutdown();
    await Deno.remove(ownerData, { recursive: true });
    await Deno.remove(routerData, { recursive: true });
  }

  const routerLogs = routerLogChunks.join("");
  const committed = committedNodeLeaseTrace(leaseTrace);
  const diagnostic = leaseDiagnostic(leaseTrace, observationStartedAtMs, {
    observation_ms: observationEndedAtMs - observationStartedAtMs,
    outcome,
    committed_lease_writes: committed.length,
    log_bytes: routerLogs.length,
    late_lease_write: lateNodeLeaseWrite(leaseTrace)?.index ?? null,
    process_exit: routerExitBeforeCleanup,
    exit_after_prior_expiry_ms: routerExitAtMs === 0 || committed.length < 2
      ? null
      : routerExitAtMs - committed.at(-2)!.expiresMs!,
  });
  // A node that has lost authority and stays up is the failure this backstop
  // exists to prevent, and the deadline is the only way to observe it.
  assert(
    outcome !== null,
    `under the flood the router must either keep renewing or halt, and it did neither\n${diagnostic}`,
  );
  if (routerExitBeforeCleanup !== null) {
    assertEquals(
      routerExitBeforeCleanup.code,
      3,
      `a node that cannot renew must exit 3, not die another way\n${diagnostic}`,
    );
    assert(
      routerLogs.includes("node_lease_watchdog_fence"),
      `the halt must say why it happened\n${diagnostic}`,
    );
    // Exit 3 and a fence line are also what a node that fenced for no reason
    // would produce, so corroborate the halt against the clock. Compare with
    // the record before the last one: when the halt comes from a write that
    // landed after its predecessor expired, the last record's own expiry is
    // still ahead, and asserting on that one would fail a correct engine.
    // Observation lag only moves the exit later, so this errs safe.
    assert(committed.length >= 2, `a fenced node must have held a lease first\n${diagnostic}`);
    assert(
      routerExitAtMs >= committed.at(-2)!.expiresMs!,
      `the node halted ${
        committed.at(-2)!.expiresMs! - routerExitAtMs
      }ms before the lease it held expired, so renewal was still working\n${diagnostic}`,
    );
  } else {
    assert(
      nodeLeaseTraceCoversWindow(committed, observationStartedAtMs, observationEndedAtMs),
      `a router that survived the flood must hold authority across the window\n${diagnostic}`,
    );
  }
  assertNoLeaseResurrection(leaseTrace, routerExitBeforeCleanup, diagnostic);
});

Deno.test("celld streams a forwarded response instead of buffering it", async () => {
  // The Workerd corpus covers this for celld through its own proxy internals,
  // which celld does not have: it forwards through the dispatcher instead. The
  // property is the same either way -- a response crosses the hop incrementally
  // -- so it is re-expressed here against the path celld actually uses rather
  // than left uncovered.
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const firstData = await Deno.makeTempDir({ prefix: "celld-stream-first-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-stream-second-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const owner = await start(
    { ...credentials, CELLD_NODE: "stream-owner", CELLD_TEST_DATA_DIR: firstData },
    args,
  );
  const forwarder = await start(
    { ...credentials, CELLD_NODE: "stream-forwarder", CELLD_TEST_DATA_DIR: secondData },
    args,
  );
  try {
    // The owner takes the cell first, so the second node has to forward.
    assertEquals(await (await fetch(`${owner.origin}/counter?name=streamed`)).text(), "1");

    const started = Date.now();
    const response = await fetch(`${forwarder.origin}/counter?name=streamed&stream=1`);
    const reader = response.body!.getReader();
    const first = await reader.read();
    const firstAt = Date.now() - started;
    assertEquals(new TextDecoder().decode(first.value), "first\n");

    const rest: Uint8Array[] = [];
    while (true) {
      const chunk = await reader.read();
      if (chunk.done) break;
      rest.push(chunk.value);
    }
    const completedAt = Date.now() - started;
    assertEquals(
      new TextDecoder().decode(new Uint8Array(rest.flatMap((c) => [...c]))),
      "second\n",
    );
    // The fixture holds the second chunk for 1.5s. Receiving the first well
    // before the response completes is the whole property: a node that
    // buffered the body would deliver both at the same moment.
    assert(
      firstAt < completedAt - 750,
      `forwarded body did not stream: first chunk at ${firstAt}ms, complete at ${completedAt}ms`,
    );
  } finally {
    await stop(forwarder.child, forwarder.origin);
    await stop(owner.child, owner.origin);
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

Deno.test("celld streams a forwarded request body to an owned cell instead of buffering it", async () => {
  // The mirror of the response test above, for the request direction. A
  // Worker that routes to a cell it owns dispatches in-isolate, so the request
  // body must cross that seam as a stream: a slow upload reaches the cell
  // incrementally rather than all at once after the Worker collected it (#156).
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const data = await Deno.makeTempDir({ prefix: "celld-reqstream-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const owner = await start(
    { ...credentials, CELLD_NODE: "reqstream-owner", CELLD_TEST_DATA_DIR: data },
    args,
  );
  try {
    // Warm the cell so this node owns it; the upload below then takes the
    // in-isolate owned path -- the one that must not collect the body.
    assertEquals(await (await fetch(`${owner.origin}/counter?name=upstream`)).text(), "1");

    // The cell reports when it saw the first and last body chunks. The client
    // sends the first chunk at once and holds the second for 1.5s.
    const encoder = new TextEncoder();
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(encoder.encode("first\n"));
        setTimeout(() => {
          controller.enqueue(encoder.encode("second\n"));
          controller.close();
        }, 1500);
      },
    });
    const response = await fetch(
      `${owner.origin}/counter?name=upstream&body-timing`,
      { method: "POST", body, duplex: "half" } as RequestInit,
    );
    const timing = await response.json() as { firstMs: number; lastMs: number; streamed: boolean };
    assert(timing.streamed, "the cell received a collected body, not a stream");
    // A seam that collected the body would only start the cell after the whole
    // upload arrived, so the cell would read both chunks at once (gap ~0). A
    // streamed body reaches the cell as the client sends it, so the cell sees
    // the two chunks about 1.5s apart.
    assert(
      timing.lastMs - timing.firstMs > 750,
      `forwarded request body did not stream: cell saw chunks ${
        timing.lastMs - timing.firstMs
      }ms apart (first ${timing.firstMs}ms, last ${timing.lastMs}ms)`,
    );
  } finally {
    await stop(owner.child, owner.origin);
    await s3.server.shutdown();
    await Deno.remove(data, { recursive: true });
  }
});

Deno.test("celld collects a forwarded request body byte-for-byte across a remote hop", async () => {
  // The local owned-cell test above proves the body streams; this one covers
  // the other branch -- a cell owned by a *different* node. There the body
  // cannot stay a stream: the routing node collects it to bytes and base64
  // signs it into the peer frame (collect_body_stream + the remote dispatch in
  // main.rs). That collect+sign path is the highest-risk new code, so assert
  // the far cell receives the exact bytes the client sent, not an empty or
  // truncated body.
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const firstData = await Deno.makeTempDir({ prefix: "celld-reqremote-first-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-reqremote-second-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const owner = await start(
    { ...credentials, CELLD_NODE: "reqremote-owner", CELLD_TEST_DATA_DIR: firstData },
    args,
  );
  const forwarder = await start(
    { ...credentials, CELLD_NODE: "reqremote-forwarder", CELLD_TEST_DATA_DIR: secondData },
    args,
  );
  try {
    // The owner takes the cell first, so the upload below, sent to the second
    // node, must cross to the owner as a signed peer frame.
    assertEquals(await (await fetch(`${owner.origin}/counter?name=remote`)).text(), "1");

    // A non-trivial payload with a distinctive per-byte pattern, so truncation
    // or reordering changes the hash. Compute the expected length and FNV-1a/32
    // in the test and match the cell's report.
    const payload = new Uint8Array(256 * 1024);
    for (let i = 0; i < payload.length; i++) payload[i] = (i * 31 + 7) & 0xff;
    let expectedHash = 0x811c9dc5;
    for (let i = 0; i < payload.length; i++) {
      expectedHash = Math.imul(expectedHash ^ payload[i], 0x01000193);
    }
    expectedHash >>>= 0;

    const response = await fetch(
      `${forwarder.origin}/counter?name=remote&body-echo`,
      { method: "POST", body: payload },
    );
    const echo = await response.json() as { length: number; hash: number };
    assertEquals(echo.length, payload.length);
    assertEquals(echo.hash, expectedHash);
  } finally {
    await stop(forwarder.child, forwarder.origin);
    await stop(owner.child, owner.origin);
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

Deno.test("celld deploys and serves the existing lab Worker through the fleet CLI", async () => {
  const s3 = new S3Fixture();
  const project = decodeURIComponent(
    new URL("../lab/worker-bench", import.meta.url).pathname,
  );
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const deployed = await new Deno.Command(binary, {
    args: [
      "deploy",
      project,
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      s3.origin(),
      "--region",
      "auto",
    ],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "piped",
    stderr: "piped",
  }).output();
  assert(
    deployed.success,
    new TextDecoder().decode(deployed.stderr),
  );
  assert(s3.objects.has("deploy/current.json"));

  const { child, origin } = await start(
    { ...credentials, CELLD_NODE: "node-a" },
    [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      s3.origin(),
      "--region",
      "auto",
    ],
  );
  try {
    const response = await fetch(`${origin}/worker/noop?seed=1`);
    assertEquals(response.status, 200);
    assertEquals(await response.json(), {
      source: "worker",
      version: "baseline",
      profile: "noop",
      seed: 1,
    });
    const diagnosed = await new Deno.Command(binary, {
      args: [
        "diagnose",
        "--listen",
        "127.0.0.1:0",
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        s3.origin(),
        "--region",
        "auto",
      ],
      env: { ...Deno.env.toObject(), ...credentials },
      stdout: "piped",
      stderr: "piped",
    }).output();
    assert(diagnosed.success, new TextDecoder().decode(diagnosed.stderr));
    assert(
      new TextDecoder().decode(diagnosed.stdout).includes("ok peer node-a"),
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
  }
});

// ── The storage conformance probe (denoland/celld#137) ─────────────────
//
// A store can accept If-Match and ignore it. celld decides cell ownership
// with a conditional write, so such a store lets two nodes own one cell —
// and celld, unable to confirm its lease, self-fences in a restart loop.
// These tests hold the line that `celld diagnose` and node startup name
// the store as the fault before an operator loses hours to it.

const probeCredentials = {
  AWS_ACCESS_KEY_ID: "fixture-access",
  AWS_SECRET_ACCESS_KEY: "fixture-secret",
  AWS_REGION: "auto",
  AWS_EC2_METADATA_DISABLED: "true",
};

function probeBucketArgs(s3: S3Fixture, extra: string[] = []) {
  return [
    "--listen",
    "127.0.0.1:0",
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
    ...extra,
  ];
}

async function runDiagnose(s3: S3Fixture, extra: string[] = []) {
  const result = await new Deno.Command(binary, {
    args: ["diagnose", ...probeBucketArgs(s3, extra)],
    env: { ...Deno.env.toObject(), ...probeCredentials },
    stdout: "piped",
    stderr: "piped",
  }).output();
  return {
    success: result.success,
    stdout: new TextDecoder().decode(result.stdout),
    stderr: new TextDecoder().decode(result.stderr),
  };
}

Deno.test("celld diagnose verifies the conditional write and cleans up after itself", async () => {
  const s3 = new S3Fixture();
  try {
    const diagnosed = await runDiagnose(s3);
    assert(diagnosed.success, diagnosed.stderr);
    assert(
      diagnosed.stdout.includes("ok bucket conditional write"),
      diagnosed.stdout,
    );
    // The probe object is debris, so it must not outlive the run.
    const leftover = [...s3.objects.keys()].filter((key) => key.startsWith("probe/"));
    assertEquals(leftover, []);
    // And the probe must actually have exercised both preconditions.
    const sent = s3.preconditions.filter((entry) => entry.key.startsWith("probe/"));
    assert(sent.some((entry) => entry.ifNoneMatch === "*"), "no create precondition");
    assert(sent.some((entry) => entry.ifMatch !== null), "no update precondition");
  } finally {
    await s3.server.shutdown();
  }
});

Deno.test("celld diagnose fails a store that ignores its write preconditions", async () => {
  const s3 = new S3Fixture();
  s3.ignoreWritePreconditions = true;
  try {
    const diagnosed = await runDiagnose(s3);
    assert(!diagnosed.success, "a store that cannot fence must fail diagnose");
    assert(
      diagnosed.stderr.includes("fail bucket conditional write"),
      diagnosed.stderr,
    );
    assert(
      diagnosed.stderr.includes("two nodes can own one cell"),
      diagnosed.stderr,
    );
  } finally {
    await s3.server.shutdown();
  }
});

Deno.test("celld diagnose fails a store that errors where it owes a rejection", async () => {
  const s3 = new S3Fixture();
  s3.failWritePreconditions = true;
  try {
    const diagnosed = await runDiagnose(s3);
    assert(!diagnosed.success, "an ambiguous conditional write must fail diagnose");
    assert(
      diagnosed.stderr.includes("fail bucket conditional write"),
      diagnosed.stderr,
    );
    assert(diagnosed.stderr.includes("clean rejection"), diagnosed.stderr);
  } finally {
    await s3.server.shutdown();
  }
});

Deno.test("celld diagnose --read-only skips the write probe entirely", async () => {
  const s3 = new S3Fixture();
  // The store cannot fence, and --read-only must still pass: the flag is
  // for an operator whose credential cannot write, so it must not run the
  // probe at all rather than run it and forgive the answer.
  s3.ignoreWritePreconditions = true;
  try {
    const diagnosed = await runDiagnose(s3, ["--read-only"]);
    assert(diagnosed.success, diagnosed.stderr);
    assert(
      diagnosed.stdout.includes("skip bucket write probe"),
      diagnosed.stdout,
    );
    const wrote = s3.requests.filter(
      (entry) => entry.method === "PUT" && entry.key.startsWith("probe/"),
    );
    assertEquals(wrote, []);
  } finally {
    await s3.server.shutdown();
  }
});

Deno.test("a node refuses to start on a store that cannot fence", async () => {
  const s3 = new S3Fixture();
  s3.ignoreWritePreconditions = true;
  // `start()` waits on /__celld/health, which never comes up here, so this
  // waits on the exit instead. The point of the startup probe is exactly
  // that the process stops rather than looping.
  const child = new Deno.Command(binary, {
    args: probeBucketArgs(s3),
    env: { ...Deno.env.toObject(), ...probeCredentials, CELLD_NODE: "node-probe" },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const guard = setTimeout(() => {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already gone, which is the outcome under test.
    }
  }, 30_000);
  try {
    const result = await child.output();
    const stderr = new TextDecoder().decode(result.stderr);
    assert(!result.success, `the node must not serve on this store: ${stderr}`);
    assert(stderr.includes("conditional-write contract"), stderr);
  } finally {
    clearTimeout(guard);
    await s3.server.shutdown();
  }
});

Deno.test("an ambiguous conditional write does not stop a node", async () => {
  const s3 = new S3Fixture();
  // This store errors where it owes a rejection, and celld cannot tell
  // that answer from a write that committed. One dropped connection at
  // boot looks the same, so the node must warn and serve. A node that
  // refused here would let a transient fault stop a whole fleet.
  s3.failWritePreconditions = true;
  await seedCounterDeployment(s3);
  const { child, origin } = await start(
    { ...probeCredentials, CELLD_NODE: "node-ambiguous" },
    ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"],
  );
  try {
    assert((await fetch(`${origin}/__celld/health`)).ok);
    // Pin that the node served *through* the probe, not around it: a
    // regression that skipped the probe would otherwise pass here.
    assert(
      s3.requests.some((entry) => entry.key.startsWith("probe/")),
      "the node did not run the probe at all",
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
  }
});

Deno.test("CELLD_STORAGE_PROBE=0 skips the startup probe", async () => {
  const s3 = new S3Fixture();
  // The store cannot fence, so the probe would refuse to start. The
  // escape hatch must both let the node serve and skip the write.
  s3.ignoreWritePreconditions = true;
  await seedCounterDeployment(s3);
  const { child, origin } = await start(
    {
      ...probeCredentials,
      CELLD_NODE: "node-probe-off",
      CELLD_STORAGE_PROBE: "0",
    },
    ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"],
  );
  try {
    assert((await fetch(`${origin}/__celld/health`)).ok);
    assertEquals(s3.requests.filter((entry) => entry.key.startsWith("probe/")), []);
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
  }
});

Deno.test("a managed node reports why it refused to serve", async () => {
  // A self-hosted operator reads the refusal on stderr. An enrolled one
  // watches the Managed Control Plane instead, so a refusal that only
  // logs locally makes the node disappear without a reason — the exact
  // opposite of what this probe exists to do.
  const s3 = new S3Fixture();
  s3.ignoreWritePreconditions = true;
  s3.requiredSignedAccessKey = "managed-access";
  s3.requiredSignedSessionToken = "managed-session";
  const control = new ControlPlaneFixture(s3, "export default { fetch() {} };");
  const configDir = await Deno.makeTempDir({ prefix: "celld-managed-violation-config-" });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-managed-violation-data-" });
  const child = new Deno.Command(binary, {
    args: ["--control-plane", "--listen", "127.0.0.1:0"],
    env: {
      ...Deno.env.toObject(),
      CELLD_CONTROL_URL: control.origin(),
      CELLD_CONFIG_DIR: configDir,
      CELLD_TEST_DATA_DIR: dataDir,
      CELLD_NODE: "node-managed-violation",
      CELLD_PRESENCE_HEARTBEAT_MS: "50",
      AWS_EC2_METADATA_DISABLED: "true",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const guard = setTimeout(() => {
    try {
      child.kill("SIGKILL");
    } catch {
      // Already gone, which is the outcome under test.
    }
  }, 30_000);
  try {
    const result = await child.output();
    const stderr = new TextDecoder().decode(result.stderr);
    const stdout = new TextDecoder().decode(result.stdout);
    assert(!result.success, `the node must not serve on this store: ${stderr}`);
    // The refusal reaches the operator as an error on stderr; the
    // machine-readable state an enrolled installation acts on is a
    // tracing event, and tracing writes to stdout.
    assert(stderr.includes("conditional-write contract"), stderr);
    assert(stdout.includes("storage_contract_violated"), stdout);
  } finally {
    clearTimeout(guard);
    await control.server.shutdown();
    await s3.server.shutdown();
    await Deno.remove(configDir, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld serves deployed assets, Worker-first routes, and the assets binding", async () => {
  const s3 = new S3Fixture();
  const project = await Deno.makeTempDir({ prefix: "celld-assets-project-" });
  const cache = await Deno.makeTempDir({ prefix: "celld-assets-cache-" });
  await Deno.mkdir(`${project}/src`, { recursive: true });
  await Deno.mkdir(`${project}/dist/assets`, { recursive: true });
  const page = "<!doctype html><main>celld assets</main>";
  const script = "document.querySelector('main').dataset.version='a';";
  await Deno.writeTextFile(`${project}/dist/index.html`, page);
  await Deno.writeTextFile(`${project}/dist/assets/app.js`, script);
  await Deno.writeTextFile(
    `${project}/dist/_headers`,
    "/*\n  X-Site: celld\n/assets/*\n  Cache-Control: public, max-age=31536000, immutable\n",
  );
  await Deno.writeTextFile(
    `${project}/dist/_redirects`,
    "/old-app /assets/app.js 302\n",
  );
  await Deno.writeTextFile(
    `${project}/src/index.js`,
    `export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/api/health") return Response.json({ source: "worker" });
        if (url.pathname === "/bound") return env.STATIC.fetch(new URL("/", request.url));
        return new Response("worker route not found", { status: 404 });
      }
    };`,
  );
  await Deno.writeTextFile(
    `${project}/wrangler.jsonc`,
    JSON.stringify({
      name: "celld-assets",
      main: "./src/index.js",
      compatibility_date: "2026-08-02",
      assets: {
        directory: "./dist",
        binding: "STATIC",
        not_found_handling: "none",
        run_worker_first: ["/api/*", "/bound"],
      },
    }),
  );
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "piped",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  const { child, origin } = await start({
    ...credentials,
    CELLD_NODE: "assets-node",
    CELLD_ASSET_CACHE_DIR: cache,
  }, args);
  try {
    const index = await fetch(`${origin}/`);
    assertEquals(index.status, 200);
    assertEquals(await index.text(), page);
    assertEquals(index.headers.get("x-site"), "celld");
    const etag = index.headers.get("etag");
    assert(etag);
    assertEquals(
      (await fetch(`${origin}/`, { headers: { "If-None-Match": etag } })).status,
      304,
    );

    const ranged = await fetch(`${origin}/assets/app.js`, {
      headers: { Range: "bytes=0-7" },
    });
    assertEquals(ranged.status, 206);
    assertEquals(ranged.headers.get("content-range"), `bytes 0-7/${script.length}`);
    assertEquals(await ranged.text(), script.slice(0, 8));
    assertEquals(ranged.headers.get("cache-control"), "public, max-age=31536000, immutable");

    const redirected = await fetch(`${origin}/old-app`, { redirect: "manual" });
    assertEquals(redirected.status, 302);
    assertEquals(redirected.headers.get("location"), "/assets/app.js");
    assertEquals(await (await fetch(`${origin}/api/health`)).json(), { source: "worker" });
    assertEquals(await (await fetch(`${origin}/bound`)).text(), page);
    assertEquals((await fetch(`${origin}/missing`)).status, 404);
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(project, { recursive: true });
    await Deno.remove(cache, { recursive: true });
  }
});

Deno.test("celld serves an asset-only deployment without a user Worker", async () => {
  const s3 = new S3Fixture();
  const project = await Deno.makeTempDir({ prefix: "celld-assets-only-" });
  const cache = await Deno.makeTempDir({ prefix: "celld-assets-only-cache-" });
  const page = "<!doctype html><main>asset-only celld</main>";
  await Deno.mkdir(`${project}/dist`, { recursive: true });
  await Deno.writeTextFile(`${project}/dist/index.html`, page);
  await Deno.writeTextFile(
    `${project}/wrangler.jsonc`,
    JSON.stringify({
      name: "celld-asset-only",
      compatibility_date: "2026-08-02",
      assets: {
        directory: "./dist",
        not_found_handling: "single-page-application",
      },
    }),
  );
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "null",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));
  const pointer = s3.read("deploy/current.json");
  const manifest = s3.read(`${pointer.prefix}/manifest.json`);
  assertEquals(manifest.main_module, null);

  const { child, origin } = await start({
    ...credentials,
    CELLD_NODE: "asset-only-node",
    CELLD_ASSET_CACHE_DIR: cache,
  }, args);
  try {
    const fallback = await fetch(`${origin}/any/client/route`);
    assertEquals(fallback.status, 200);
    assertEquals(await fallback.text(), page);
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(project, { recursive: true });
    await Deno.remove(cache, { recursive: true });
  }
});

Deno.test("celld co-hosts deployed service fetch, RPC, vars, and Durable Objects", async () => {
  const s3 = new S3Fixture();
  const root = await Deno.makeTempDir({ prefix: "celld-services-" });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-services-data-" });
  const target = `${root}/target`;
  const main = `${root}/main`;
  await Deno.mkdir(`${target}/src`, { recursive: true });
  await Deno.mkdir(`${main}/src`, { recursive: true });
  await Deno.writeTextFile(
    `${target}/src/index.js`,
    `import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";
    export class TargetCell extends DurableObject {
      constructor(state, env) { super(state, env); this.state = state; }
      async fetch() {
        const count = (await this.state.storage.get("count") ?? 0) + 1;
        await this.state.storage.put("count", count);
        return Response.json({ count });
      }
    }
    export class Calculator extends WorkerEntrypoint {
      add(left, right) { return { sum: left + right }; }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/do") {
          return env.TARGET_CELL.getByName("service-cell").fetch(request);
        }
        return Response.json({ source: "target", label: env.LABEL });
      }
    };`,
  );
  await Deno.writeTextFile(
    `${target}/wrangler.jsonc`,
    JSON.stringify({
      name: "service-target",
      main: "./src/index.js",
      compatibility_date: "2026-08-02",
      vars: { LABEL: "cohosted" },
      durable_objects: {
        bindings: [{ name: "TARGET_CELL", class_name: "TargetCell" }],
      },
      migrations: [{ tag: "v1", new_sqlite_classes: ["TargetCell"] }],
    }),
  );
  await Deno.writeTextFile(
    `${main}/src/index.js`,
    `export default {
      async fetch(request, env) {
        const path = new URL(request.url).pathname;
        if (path === "/rpc") return Response.json(await env.CALC.add(20, 22));
        if (path === "/do") return env.TARGET.fetch("http://service/do");
        return env.TARGET.fetch("http://service/hello");
      }
    };`,
  );
  await Deno.writeTextFile(
    `${main}/wrangler.jsonc`,
    JSON.stringify({
      name: "service-main",
      main: "./src/index.js",
      compatibility_date: "2026-08-02",
      services: [
        { binding: "TARGET", service: "service-target" },
        { binding: "CALC", service: "service-target", entrypoint: "Calculator" },
      ],
    }),
  );
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  for (const project of [target, main]) {
    const deployed = await new Deno.Command(binary, {
      args: ["deploy", project, ...args],
      env: { ...Deno.env.toObject(), ...credentials },
      stdout: "null",
      stderr: "piped",
    }).output();
    assert(deployed.success, new TextDecoder().decode(deployed.stderr));
  }

  const { child, origin } = await start({
    ...credentials,
    CELLD_NODE: "service-node",
    CELLD_TEST_DATA_DIR: dataDir,
  }, args);
  try {
    assertEquals(await (await fetch(`${origin}/fetch`)).json(), {
      source: "target",
      label: "cohosted",
    });
    assertEquals(await (await fetch(`${origin}/rpc`)).json(), { sum: 42 });
    assertEquals(await (await fetch(`${origin}/do`)).json(), { count: 1 });
    assertEquals(await (await fetch(`${origin}/do`)).json(), { count: 2 });
    const state = (await internalJson(origin, "/state")).body;
    assertEquals(state.occupied, 1);
    assertEquals(state.residents.length, 1);
    assert(String(state.residents[0]).startsWith("TargetCell:"));
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(root, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
});

// A router Worker reaches a backend Worker over a service binding, and the
// backend answers with a WebSocket upgrade from one of its cells. The upgrade
// carries a target the host must bind the client connection to. That target
// used to be dropped on the cross-script hop, so the client got a 101 whose
// socket went nowhere and the browser closed it with 1006 (denoland/celld#149).
Deno.test("celld carries a WebSocket upgrade across a service binding", async () => {
  const s3 = new S3Fixture();
  const root = await Deno.makeTempDir({ prefix: "celld-service-ws-" });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-service-ws-data-" });
  const target = `${root}/target`;
  const main = `${root}/main`;
  await Deno.mkdir(`${target}/src`, { recursive: true });
  await Deno.mkdir(`${main}/src`, { recursive: true });
  await Deno.writeTextFile(
    `${target}/src/index.js`,
    `import { DurableObject } from "cloudflare:workers";
    export class SocketCell extends DurableObject {
      constructor(state, env) { super(state, env); this.state = state; }
      fetch(request) {
        if (request.headers.get("Upgrade") !== "websocket") {
          return new Response("expected an upgrade", { status: 426 });
        }
        const pair = new WebSocketPair();
        this.state.acceptWebSocket(pair[0]);
        return new Response(null, { status: 101, webSocket: pair[1] });
      }
      webSocketMessage(socket, message) { socket.send("echo:" + message); }
      webSocketClose(socket, code, reason) { socket.close(code, reason); }
    }
    export default {
      fetch(request, env) {
        return env.SOCKET_CELL.getByName("service-socket").fetch(request);
      }
    };`,
  );
  await Deno.writeTextFile(
    `${target}/wrangler.jsonc`,
    JSON.stringify({
      name: "socket-target",
      main: "./src/index.js",
      compatibility_date: "2026-08-02",
      durable_objects: {
        bindings: [{ name: "SOCKET_CELL", class_name: "SocketCell" }],
      },
      migrations: [{ tag: "v1", new_sqlite_classes: ["SocketCell"] }],
    }),
  );
  await Deno.writeTextFile(
    `${main}/src/index.js`,
    `export default {
      fetch(request, env) { return env.TARGET.fetch(request); }
    };`,
  );
  await Deno.writeTextFile(
    `${main}/wrangler.jsonc`,
    JSON.stringify({
      name: "socket-main",
      main: "./src/index.js",
      compatibility_date: "2026-08-02",
      services: [{ binding: "TARGET", service: "socket-target" }],
    }),
  );
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  for (const project of [target, main]) {
    const deployed = await new Deno.Command(binary, {
      args: ["deploy", project, ...args],
      env: { ...Deno.env.toObject(), ...credentials },
      stdout: "null",
      stderr: "piped",
    }).output();
    assert(deployed.success, new TextDecoder().decode(deployed.stderr));
  }

  const { child, origin } = await start({
    ...credentials,
    CELLD_NODE: "socket-node",
    CELLD_TEST_DATA_DIR: dataDir,
  }, args);
  const socket = new WebSocket(`${origin.replace("http://", "ws://")}/ws`);
  try {
    await new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("service-bound WebSocket did not open")),
        10_000,
      );
      socket.addEventListener("open", () => {
        clearTimeout(timeout);
        resolve();
      }, { once: true });
      socket.addEventListener("error", () => {
        clearTimeout(timeout);
        reject(new Error("service-bound WebSocket failed to open"));
      }, { once: true });
    });
    const echoed = new Promise<string>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("service-bound WebSocket did not echo")),
        10_000,
      );
      socket.addEventListener("message", (event) => {
        clearTimeout(timeout);
        resolve(String(event.data));
      }, { once: true });
    });
    socket.send("across the binding");
    assertEquals(await echoed, "echo:across the binding");
    const closed = new Promise<CloseEvent>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error("service-bound WebSocket did not close")),
        10_000,
      );
      socket.addEventListener("close", (event) => {
        clearTimeout(timeout);
        resolve(event);
      }, { once: true });
    });
    socket.close(4200, "binding complete");
    const close = await closed;
    assertEquals(close.code, 4200);
    assertEquals(close.wasClean, true);
  } finally {
    socket.close();
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(root, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
});

// A Worker upgrades to one of its cells with `stub.fetch`, and keeps the
// client end itself instead of returning it. The pair straddles two
// isolates, so the ends cannot be linked directly the way a same-isolate
// pair is: `response.webSocket` was dropped on the way back and the caller
// got a 101 with no socket at all (denoland/celld#155). Both directions are
// asserted, and a frame the cell sends before its handler returns must
// arrive too -- that one is queued before anything is bound to carry it.
Deno.test("celld carries a WebSocket upgrade back to a Worker that keeps it", async () => {
  const s3 = new S3Fixture();
  const root = await Deno.makeTempDir({ prefix: "celld-do-ws-" });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-do-ws-data-" });
  await Deno.mkdir(`${root}/src`, { recursive: true });
  await Deno.writeTextFile(
    `${root}/src/index.js`,
    `import { DurableObject } from "cloudflare:workers";
    export class SocketCell extends DurableObject {
      constructor(state, env) { super(state, env); this.state = state; }
      async fetch(request) {
        const url = new URL(request.url);
        if (url.pathname === "/close") {
          return Response.json(await this.state.storage.get("close") ?? null);
        }
        if (request.headers.get("Upgrade") !== "websocket") {
          return new Response("expected an upgrade", { status: 426 });
        }
        const hibernate =
          url.searchParams.get("mode") === "hibernate";
        const pair = new WebSocketPair();
        const client = pair[0], server = pair[1];
        if (hibernate) {
          this.state.acceptWebSocket(server);
        } else {
          server.accept();
          server.addEventListener("message", (event) => {
            server.send("echo:" + event.data);
          });
        }
        // Queued before the 101 leaves this handler, so nothing is bound to
        // carry it yet.
        server.send("greeting");
        return new Response(null, { status: 101, webSocket: client });
      }
      webSocketMessage(socket, message) { socket.send("echo:" + message); }
      async webSocketClose(socket, code, reason, wasClean) {
        await this.state.storage.put("close", { code, reason, wasClean });
        socket.close(code, reason);
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/close") {
          return env.SOCKET_CELL.getByName("kept").fetch("https://cell/close");
        }
        const mode = url.searchParams.get("mode") ?? "regular";
        const response = await env.SOCKET_CELL.getByName("kept")
          .fetch(new Request("https://cell/ws?mode=" + mode, {
            headers: { Upgrade: "websocket" },
          }));
        if (response.status !== 101) {
          return new Response("status " + response.status, { status: 500 });
        }
        const socket = response.webSocket;
        if (!socket) {
          return new Response("no response.webSocket", { status: 500 });
        }
        socket.accept();
        const frames = [];
        const settled = new Promise((resolve) => {
          const timer = setTimeout(() => resolve("timeout"), 5000);
          socket.addEventListener("message", (event) => {
            frames.push(String(event.data));
            if (frames.length === 2) { clearTimeout(timer); resolve("done"); }
          });
        });
        socket.send("ping");
        const outcome = await settled;
        if (mode === "hibernate") socket.close(4201, "caller complete");
        return new Response(JSON.stringify({ outcome, frames }));
      },
    };`,
  );
  await Deno.writeTextFile(
    `${root}/wrangler.jsonc`,
    JSON.stringify({
      name: "kept-socket",
      main: "./src/index.js",
      compatibility_date: "2026-08-02",
      durable_objects: {
        bindings: [{ name: "SOCKET_CELL", class_name: "SocketCell" }],
      },
      migrations: [{ tag: "v1", new_sqlite_classes: ["SocketCell"] }],
    }),
  );
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", root, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "null",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  const { child, origin } = await start({
    ...credentials,
    CELLD_NODE: "kept-socket-node",
    CELLD_TEST_DATA_DIR: dataDir,
  }, args);
  try {
    // A hibernatable server end takes the same route: the host pushes the
    // frame into `webSocketMessage` exactly as it does for an external
    // client, so the caller must not be able to tell the two apart.
    for (const mode of ["regular", "hibernate"]) {
      const response = await fetch(`${origin}/?mode=${mode}`);
      const text = await response.text();
      assertEquals(response.status, 200, `${mode}: ${text}`);
      const body = JSON.parse(text) as {
        outcome: string;
        frames: string[];
      };
      assertEquals(body.outcome, "done", `${mode}: ${JSON.stringify(body)}`);
      // The greeting was queued first, so it must still arrive first.
      assertEquals(body.frames, ["greeting", "echo:ping"], mode);
    }
    const closeDeadline = Date.now() + 5_000;
    let close: { code: number; reason: string; wasClean: boolean } | null = null;
    while (close === null && Date.now() < closeDeadline) {
      close = await (await fetch(`${origin}/close`)).json();
      if (close === null) await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assertEquals(close, {
      code: 4201,
      reason: "caller complete",
      wasClean: true,
    });
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(root, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
});

// The same upgrade, one hop further out: the caller reaches the cell through
// a service binding to another script, and keeps the client end. The hop adds
// a second isolate boundary, and the socket has to survive both -- the
// service seam dropped it for the same reason the Durable Object seam did.
Deno.test("celld carries a WebSocket upgrade back across a service binding", async () => {
  const s3 = new S3Fixture();
  const root = await Deno.makeTempDir({ prefix: "celld-svc-keep-" });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-svc-keep-data-" });
  const target = `${root}/target`;
  const main = `${root}/main`;
  await Deno.mkdir(`${target}/src`, { recursive: true });
  await Deno.mkdir(`${main}/src`, { recursive: true });
  await Deno.writeTextFile(
    `${target}/src/index.js`,
    `import { DurableObject } from "cloudflare:workers";
    export class SocketCell extends DurableObject {
      constructor(state, env) { super(state, env); this.state = state; }
      fetch(request) {
        if (request.headers.get("Upgrade") !== "websocket") {
          return new Response("expected an upgrade", { status: 426 });
        }
        const pair = new WebSocketPair();
        this.state.acceptWebSocket(pair[1]);
        pair[1].send("greeting");
        return new Response(null, { status: 101, webSocket: pair[0] });
      }
      webSocketMessage(socket, message) { socket.send("echo:" + message); }
    }
    export default {
      fetch(request, env) {
        return env.SOCKET_CELL.getByName("kept-across").fetch(request);
      }
    };`,
  );
  await Deno.writeTextFile(
    `${target}/wrangler.jsonc`,
    JSON.stringify({
      name: "keep-target",
      main: "./src/index.js",
      compatibility_date: "2026-08-02",
      durable_objects: {
        bindings: [{ name: "SOCKET_CELL", class_name: "SocketCell" }],
      },
      migrations: [{ tag: "v1", new_sqlite_classes: ["SocketCell"] }],
    }),
  );
  await Deno.writeTextFile(
    `${main}/src/index.js`,
    `export default {
      async fetch(request, env) {
        const response = await env.TARGET.fetch(
          new Request("https://target/ws", {
            headers: { Upgrade: "websocket" },
          }));
        if (response.status !== 101) {
          return new Response("status " + response.status, { status: 500 });
        }
        const socket = response.webSocket;
        if (!socket) {
          return new Response("no response.webSocket", { status: 500 });
        }
        socket.accept();
        const frames = [];
        const settled = new Promise((resolve) => {
          const timer = setTimeout(() => resolve("timeout"), 5000);
          socket.addEventListener("message", (event) => {
            frames.push(String(event.data));
            if (frames.length === 2) { clearTimeout(timer); resolve("done"); }
          });
        });
        socket.send("ping");
        const outcome = await settled;
        return new Response(JSON.stringify({ outcome, frames }));
      }
    };`,
  );
  await Deno.writeTextFile(
    `${main}/wrangler.jsonc`,
    JSON.stringify({
      name: "keep-main",
      main: "./src/index.js",
      compatibility_date: "2026-08-02",
      services: [{ binding: "TARGET", service: "keep-target" }],
    }),
  );
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  for (const project of [target, main]) {
    const deployed = await new Deno.Command(binary, {
      args: ["deploy", project, ...args],
      env: { ...Deno.env.toObject(), ...credentials },
      stdout: "null",
      stderr: "piped",
    }).output();
    assert(deployed.success, new TextDecoder().decode(deployed.stderr));
  }

  const { child, origin } = await start({
    ...credentials,
    CELLD_NODE: "keep-across-node",
    CELLD_TEST_DATA_DIR: dataDir,
  }, args);
  try {
    const response = await fetch(`${origin}/`);
    const text = await response.text();
    assertEquals(response.status, 200, text);
    const body = JSON.parse(text) as { outcome: string; frames: string[] };
    assertEquals(body.outcome, "done", text);
    assertEquals(body.frames, ["greeting", "echo:ping"]);
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(root, { recursive: true });
    await Deno.remove(dataDir, { recursive: true });
  }
});

// An ingress body at or above a megabyte, or one that never declares its
// length, reaches the Worker as a stream instead of as bytes. That is a
// different construction of `request`, so the body has to survive it
// whole, whichever way the handler reads it, and a body far larger than
// the isolate's heap has to pass through at all -- which is the point of
// streaming it. Below the threshold the body still crosses as bytes, so
// the small cases here guard the branch that did not change.
Deno.test("celld streams a large request body through the Worker", async () => {
  const dataDir = await Deno.makeTempDir({ prefix: "celld-ingress-" });
  const scriptPath = `${dataDir}/stream.js`;
  await Deno.writeTextFile(
    scriptPath,
    `const sum = (bytes) => {
      let total = 0;
      for (let i = 0; i < bytes.length; i++) total = (total + bytes[i]) % 65521;
      return total;
    };
    export default {
      async fetch(request) {
        const mode = new URL(request.url).searchParams.get("mode");
        if (mode === "reader") {
          // Incremental read: never holds the whole body. spanMs is the
          // time the handler spent reading, measured from entry -- with a
          // collected body the handler only starts once the last byte has
          // landed, so it spends no time waiting for one.
          const entered = Date.now();
          const reader = request.body.getReader();
          let n = 0, total = 0, chunks = 0;
          for (;;) {
            const r = await reader.read();
            if (r.done) break;
            chunks++;
            n += r.value.byteLength;
            total = (total + sum(r.value)) % 65521;
          }
          return Response.json({
            n, sum: total, chunks, spanMs: Date.now() - entered,
          });
        }
        if (mode === "text") {
          const text = await request.text();
          return Response.json({ n: text.length, head: text.slice(0, 4) });
        }
        const bytes = new Uint8Array(await request.arrayBuffer());
        return Response.json({ n: bytes.byteLength, sum: sum(bytes) });
      },
    };`,
  );
  // A heap far smaller than the largest body proves the streamed path
  // never materializes it.
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_V8_HEAP_LIMIT_MB: "256",
  });
  try {
    const build = (length: number) => {
      const bytes = new Uint8Array(length);
      for (let i = 0; i < length; i++) bytes[i] = (i * 31 + 7) & 0xff;
      return bytes;
    };
    const checksum = (bytes: Uint8Array) => {
      let total = 0;
      for (let i = 0; i < bytes.length; i++) total = (total + bytes[i]) % 65521;
      return total;
    };
    // Either side of the one-megabyte threshold, so both constructions
    // of `request` are covered.
    for (const length of [64, 1024 * 1024 - 1, 1024 * 1024, 4 * 1024 * 1024]) {
      const payload = build(length);
      for (const mode of ["reader", "buffer"]) {
        const response = await fetch(`${origin}/up?mode=${mode}`, {
          method: "POST",
          headers: { "content-type": "application/octet-stream" },
          body: payload,
        });
        assertEquals(response.status, 200);
        const body = await response.json() as Json;
        assertEquals(body.n, length, `${mode} lost bytes at ${length}`);
        if (mode === "buffer") assertEquals(body.sum, checksum(payload));
      }
    }

    // No content-length: the host cannot know the body is small, so this
    // streams whatever its size. It must still arrive whole.
    const chunked = await fetch(`${origin}/up?mode=reader`, {
      method: "POST",
      headers: { "content-type": "application/octet-stream" },
      body: new ReadableStream({
        start(controller) {
          for (let i = 0; i < 4; i++) {
            controller.enqueue(new Uint8Array(1024).fill(i + 1));
          }
          controller.close();
        },
      }),
      // @ts-ignore a streaming request body requires duplex
      duplex: "half",
    });
    assertEquals(chunked.status, 200);
    assertEquals((await chunked.json() as Json).n, 4096);

    // text() over a streamed body drains it through a different path
    // than arrayBuffer(), so it gets its own case.
    const decoded = await fetch(`${origin}/up?mode=text`, {
      method: "POST",
      headers: { "content-type": "text/plain" },
      body: "q".repeat(2 * 1024 * 1024),
    });
    assertEquals((await decoded.json() as Json).n, 2 * 1024 * 1024);

    // The load-bearing case. A slow sender spreads one body over about a
    // second. A streamed handler is entered at once and spends that second
    // inside its read loop; a collected one is not entered until the last
    // byte arrives, and then reads it all without waiting. So the time the
    // handler spends reading is what separates the two, and no assertion
    // about the bytes themselves can.
    const parts = 5;
    const gapMs = 120;
    const slow = await fetch(`${origin}/up?mode=reader`, {
      method: "POST",
      headers: { "content-type": "application/octet-stream" },
      body: new ReadableStream({
        async start(controller) {
          for (let i = 0; i < parts; i++) {
            controller.enqueue(new Uint8Array(2 * 1024 * 1024).fill(i + 1));
            await new Promise((resolve) => setTimeout(resolve, gapMs));
          }
          controller.close();
        },
      }),
      // @ts-ignore a streaming request body requires duplex
      duplex: "half",
    });
    assertEquals(slow.status, 200);
    const spread = await slow.json() as Json;
    assertEquals(spread.n, parts * 2 * 1024 * 1024);
    // Well under the (parts * gapMs) the send takes, so a loaded box does
    // not fail it, and far above the ~0 a collected body produces.
    assert(
      spread.spanMs > parts * gapMs / 2,
      `the handler spent ${spread.spanMs}ms reading a body the client sent ` +
        `over about ${parts * gapMs}ms, so it was collected before the ` +
        `Worker ran rather than streamed into it`,
    );
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

// A Worker that rewraps an incoming body -- `new Request(url, { body:
// request.body })` -- hands the Durable Object a stream-backed request,
// so the DO seam drains it instead of forwarding held bytes. The drain
// used to decode every body to text on the way past, and celld's pure-JS
// UTF-8 decoder builds that string one character at a time, so the cost
// grew faster than the payload: a 64 MiB push exhausted a 1 GiB node.
// Both forwarding shapes must preserve the bytes, and the rewrapped one
// must stay close to the bytes-backed one in time.
Deno.test("celld forwards a rewrapped binary body without decoding it", async () => {
  const dataDir = await Deno.makeTempDir({ prefix: "celld-rewrap-" });
  const scriptPath = `${dataDir}/rewrap.js`;
  await Deno.writeTextFile(
    scriptPath,
    `export class Probe {
      async fetch(request) {
        const bytes = new Uint8Array(await request.arrayBuffer());
        let sum = 0;
        for (let i = 0; i < bytes.length; i++) sum = (sum + bytes[i]) % 65521;
        return Response.json({ bytes: bytes.byteLength, sum });
      }
    }
    export default {
      async fetch(request, env) {
        const forwarded =
          new URL(request.url).searchParams.get("mode") === "stream"
            ? new Request(request.url, {
              method: request.method,
              headers: request.headers,
              body: request.body,
            })
            : request;
        return env.PROBE.get(env.PROBE.idFromName("probe")).fetch(forwarded);
      },
    };`,
  );
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Probe",
    CELLD_TEST_DO_BINDINGS: "PROBE=Probe",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    // Non-UTF-8 bytes: a decode of this payload is pure waste, and it is
    // what made the old path expensive.
    const payload = new Uint8Array(8 * 1024 * 1024);
    for (let i = 0; i < payload.length; i++) payload[i] = (i * 31 + 128) & 0xff;
    let expected = 0;
    for (let i = 0; i < payload.length; i++) {
      expected = (expected + payload[i]) % 65521;
    }
    const send = async (mode: string) => {
      const started = performance.now();
      const response = await fetch(`${origin}/probe?mode=${mode}`, {
        method: "POST",
        headers: { "content-type": "application/octet-stream" },
        body: payload,
      });
      assertEquals(response.status, 200);
      return {
        body: await response.json() as Json,
        ms: performance.now() - started,
      };
    };
    const direct = await send("direct");
    assertEquals(direct.body.bytes, payload.byteLength);
    assertEquals(direct.body.sum, expected);

    const stream = await send("stream");
    assertEquals(stream.body.bytes, payload.byteLength);
    assertEquals(stream.body.sum, expected);

    // The eager decode cost this payload roughly a second, against a few
    // milliseconds for the bytes-backed path. A generous ceiling still
    // fails loudly if the decode returns, and absorbs a loaded CI box.
    assert(
      stream.ms < 500 + direct.ms * 8,
      `the rewrapped body took ${stream.ms.toFixed(0)}ms against ` +
        `${direct.ms.toFixed(0)}ms for the same bytes held directly, so the ` +
        `drain is decoding the body again`,
    );
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld serves a response from the production V8 adapter", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/hello.js", import.meta.url).pathname,
  );
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
  });
  try {
    const response = await fetch(`${origin}/js`);
    assertEquals(response.status, 200);
    assertEquals(response.headers.get("content-type"), "text/plain");
    assertEquals(await response.text(), "hello world");
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld repeats and cancels a Worker's setInterval", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/set-interval.js", import.meta.url).pathname,
  );
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
  });
  try {
    assertEquals(await (await fetch(`${origin}/detect`)).text(), "function:function");
    assertEquals(await (await fetch(`${origin}/repeat`)).text(), "ticks:3");
    assertEquals(await (await fetch(`${origin}/cleared`)).text(), "ticks:0");
    assertEquals(await (await fetch(`${origin}/cross-clear`)).text(), "callbacks:0");
    assertEquals(await (await fetch(`${origin}/throwing`)).text(), "survived");
    const heartbeat = await fetch(`${origin}/heartbeat`);
    assertEquals(heartbeat.headers.get("content-type"), "text/event-stream");
    assertEquals(await heartbeat.text(), "beat 1\nbeat 2\nbeat 3\n");
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld ignores untrusted forwarded and request-target authorities", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/request-url.js", import.meta.url).pathname,
  );
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_WORKERS: "2",
  });
  const { host } = new URL(origin);
  try {
    const spoofed = await fetch(origin, {
      headers: {
        "x-forwarded-host": "evil.example",
        "x-forwarded-proto": "https",
      },
    });
    assertEquals(await spoofed.text(), `http://${host}/`);

    assertEquals(
      await rawRequestBody(origin, "https://evil.example/probe", {
        Host: "safe.example",
      }),
      "http://safe.example/probe",
    );
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld reads the last forwarded value when the operator trusts it", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/request-url.js", import.meta.url).pathname,
  );
  const { child, origin } = await start(
    {
      CELLD_TEST_SCRIPT_PATH: scriptPath,
      CELLD_WORKERS: "2",
    },
    ["--trust-forwarded-headers"],
  );
  try {
    const forwarded = await fetch(origin, {
      headers: {
        "x-forwarded-host": "evil.example, proxy.example",
        "x-forwarded-proto": "http, https",
      },
    });
    assertEquals(await forwarded.text(), "https://proxy.example/");
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld exposes only Worker ingress and reserved health publicly", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/hello.js", import.meta.url).pathname,
  );
  const { child, origin, internalOrigin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
  });
  try {
    for (
      const path of [
        "/health",
        "/state",
        "/cell/example",
        "/evict/example",
        "/do/example",
        "/__celld/probe",
        "/__abort/example/request",
        "/__do/example",
        "/__rpc/example",
      ]
    ) {
      assertEquals(await (await fetch(`${origin}${path}`)).text(), "hello world");
    }
    assertEquals(
      await (await fetch(`${origin}/shutdown`, { method: "POST" })).text(),
      "hello world",
    );
    assertEquals(await (await fetch(`${origin}/__celld/health`)).json(), { ok: true });
    assertEquals((await fetch(`${internalOrigin}/shutdown`)).status, 405);
    assertEquals((await fetch(`${internalOrigin}/state`)).status, 200);
    assertEquals((await fetch(`${internalOrigin}/health`)).status, 404);
    assertEquals((await fetch(`${internalOrigin}/js`)).status, 404);
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld writes telemetry Parquet into the bucket when asked", async () => {
  const s3 = new S3Fixture();
  const dataDir = await Deno.makeTempDir({ prefix: "celld-otel-" });
  // The script logs (correlated via CPED after an await) and makes an
  // outbound fetch (a CLIENT span carrying the url), so both signals
  // must land in the bucket.
  const scriptPath = `${dataDir}/otel.js`;
  await Deno.writeTextFile(
    scriptPath,
    `export default {
      async fetch(request) {
        if (new URL(request.url).pathname === "/work") {
          await Promise.resolve();
          console.log("otel-e2e-log-line");
          await fetch("${s3.origin()}/otel-e2e-probe").catch(() => {});
          return new Response("worked");
        }
        return new Response("hello world");
      }
    };`,
  );
  const { child, origin } = await start({
    ...s3Environment(s3, "node-otel"),
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_OTEL: "1",
    CELLD_OTEL_FLUSH_MS: "100",
  });
  try {
    assertEquals(await (await fetch(`${origin}/js`)).text(), "hello world");
    assertEquals(await (await fetch(`${origin}/work`)).text(), "worked");
    const decoder = new TextDecoder();
    // Column statistics in the footer carry min/max values in the clear,
    // so content is assertable without a Parquet reader: the CLIENT
    // span's url and the captured console line. Spans and logs may land
    // across several flushes, so every object under the prefix counts.
    const gathered = (prefix: string) => {
      const keys = [...s3.objects.keys()].filter((candidate) =>
        candidate.startsWith(`${prefix}/node-otel/`) && candidate.endsWith(".parquet")
      );
      return {
        keys,
        text: keys.map((key) => decoder.decode(s3.objects.get(key)!.body)).join(""),
      };
    };
    const deadline = Date.now() + 5_000;
    while (Date.now() < deadline) {
      if (
        gathered("telemetry/traces").text.includes("otel-e2e-probe") &&
        gathered("telemetry/logs").text.includes("otel-e2e-log-line")
      ) break;
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    const traces = gathered("telemetry/traces");
    const logs = gathered("telemetry/logs");
    assert(traces.keys.length > 0, "no traces object appeared in the bucket");
    assert(logs.keys.length > 0, "no logs object appeared in the bucket");
    // Time-partitioned under the node:
    // telemetry/<signal>/node-otel/yyyy/mm/dd/hh/<flush_us>-<tag>.parquet.
    assertEquals(traces.keys[0].split("/").length, 8);
    for (const key of [...traces.keys, ...logs.keys]) {
      const body = s3.objects.get(key)!.body;
      // A Parquet file begins and ends with the PAR1 magic.
      assertEquals(decoder.decode(body.slice(0, 4)), "PAR1");
      assertEquals(decoder.decode(body.slice(-4)), "PAR1");
    }
    assert(
      traces.text.includes("otel-e2e-probe"),
      "the outbound fetch span's url must reach the traces objects",
    );
    assert(
      logs.text.includes("otel-e2e-log-line"),
      "the console line must reach the logs objects",
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld joins a caller's trace and threads it into the cell", async () => {
  const s3 = new S3Fixture();
  const dataDir = await Deno.makeTempDir({ prefix: "celld-otel-join-" });
  const scriptPath = `${dataDir}/join.js`;
  await Deno.writeTextFile(
    scriptPath,
    `export class Probe {
      fetch() { return new Response("from-do"); }
    }
    export default {
      async fetch(request, env) {
        return env.PROBE.get(env.PROBE.idFromName("x")).fetch(request);
      }
    };`,
  );
  const { child, origin } = await start({
    ...s3Environment(s3, "node-otel-join"),
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Probe",
    CELLD_TEST_DO_BINDINGS: "PROBE=Probe",
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_OTEL: "1",
    CELLD_OTEL_FLUSH_MS: "100",
    // Ratio zero under parentbased: ONLY spans joined to a sampled
    // caller's trace can record. Fresh roots are unsampled, so the cell
    // span appearing at all proves the Worker->DO join carried the
    // caller's context end to end.
    OTEL_TRACES_SAMPLER: "parentbased_traceidratio",
    OTEL_TRACES_SAMPLER_ARG: "0",
  });
  const callerTrace = "abadc0de".repeat(4);
  try {
    const response = await fetch(`${origin}/do`, {
      headers: { traceparent: `00-${callerTrace}-1234567890abcdef-01` },
    });
    assertEquals(await response.text(), "from-do");
    const decoder = new TextDecoder();
    const traces = () =>
      [...s3.objects.keys()]
        .filter((key) =>
          key.startsWith("telemetry/traces/node-otel-join/") && key.endsWith(".parquet")
        )
        .map((key) => decoder.decode(s3.objects.get(key)!.body))
        .join("");
    const deadline = Date.now() + 5_000;
    while (Date.now() < deadline) {
      const text = traces();
      if (text.includes(callerTrace) && text.includes("celld.cell_fetch")) break;
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    const text = traces();
    assert(
      text.includes(callerTrace),
      "the caller's trace id must be adopted by celld's spans",
    );
    assert(
      text.includes("celld.cell_fetch"),
      "the cell span must join the caller's trace (at ratio 0, nothing else records)",
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld sweeps telemetry older than the retention window", async () => {
  const s3 = new S3Fixture();
  // Old day-partitions from two nodes — one of them long dead — plus a
  // key the layout does not prove is dated telemetry, which the sweep
  // must never touch.
  s3.putText("telemetry/traces/node-old/2020/01/01/00/1-aa.parquet", "old");
  s3.putText("telemetry/logs/node-dead/2021/06/15/09/2-bb.parquet", "old");
  s3.putText("telemetry/traces/manifest.json", "not-a-partition");
  const dataDir = await Deno.makeTempDir({ prefix: "celld-otel-sweep-" });
  const scriptPath = `${dataDir}/noop.js`;
  await Deno.writeTextFile(
    scriptPath,
    `export default { fetch() { return new Response("ok"); } };`,
  );
  const { child, origin } = await start({
    ...s3Environment(s3, "node-sweeper"),
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_OTEL: "1",
    CELLD_OTEL_FLUSH_MS: "100",
    CELLD_TEST_OTEL_SWEEP_MS: "200",
  });
  try {
    assertEquals(await (await fetch(`${origin}/js`)).text(), "ok");
    const freshKey = () =>
      [...s3.objects.keys()].find((key) =>
        key.startsWith("telemetry/traces/node-sweeper/") && key.endsWith(".parquet")
      );
    const deadline = Date.now() + 5_000;
    while (Date.now() < deadline) {
      if (
        !s3.objects.has("telemetry/traces/node-old/2020/01/01/00/1-aa.parquet") &&
        !s3.objects.has("telemetry/logs/node-dead/2021/06/15/09/2-bb.parquet") &&
        freshKey() !== undefined
      ) break;
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assert(
      !s3.objects.has("telemetry/traces/node-old/2020/01/01/00/1-aa.parquet"),
      "an expired traces partition must be swept",
    );
    assert(
      !s3.objects.has("telemetry/logs/node-dead/2021/06/15/09/2-bb.parquet"),
      "a dead node's expired logs must be swept too",
    );
    assert(
      s3.objects.has("telemetry/traces/manifest.json"),
      "keys the layout does not date are never touched",
    );
    // Today's objects survive sweeps running on a 200ms cadence.
    assert(freshKey(), "fresh telemetry must survive the sweep");
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld ships telemetry to an OTLP collector without any bucket", async () => {
  const posts: Array<{ path: string; contentType: string; probe: string; body: Uint8Array }> = [];
  const collector = Deno.serve({ hostname: "127.0.0.1", port: 0 }, async (request) => {
    posts.push({
      path: new URL(request.url).pathname,
      contentType: request.headers.get("content-type") ?? "",
      probe: request.headers.get("x-probe") ?? "",
      body: new Uint8Array(await request.arrayBuffer()),
    });
    return new Response(null, { status: 200 });
  });
  const dataDir = await Deno.makeTempDir({ prefix: "celld-otlp-" });
  const scriptPath = `${dataDir}/otlp.js`;
  await Deno.writeTextFile(
    scriptPath,
    `export default {
      async fetch() {
        console.log("otlp-e2e-log-line");
        return new Response("ok");
      }
    };`,
  );
  const addr = collector.addr as Deno.NetAddr;
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_OTEL: "1",
    CELLD_OTEL_SINK: "otlp",
    CELLD_OTEL_FLUSH_MS: "100",
    OTEL_EXPORTER_OTLP_ENDPOINT: `http://127.0.0.1:${addr.port}`,
    OTEL_EXPORTER_OTLP_HEADERS: "x-probe=celld-otlp",
  });
  try {
    assertEquals(await (await fetch(`${origin}/js`)).text(), "ok");
    const decoder = new TextDecoder();
    const got = (path: string, marker: string) =>
      posts.some((post) =>
        post.path === path &&
        post.contentType === "application/x-protobuf" &&
        post.probe === "celld-otlp" &&
        // Protobuf strings are length-delimited raw UTF-8, so markers
        // are findable without a decoder.
        decoder.decode(post.body).includes(marker)
      );
    const deadline = Date.now() + 5_000;
    while (Date.now() < deadline) {
      if (got("/v1/traces", "celld.fetch") && got("/v1/logs", "otlp-e2e-log-line")) break;
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assert(got("/v1/traces", "celld.fetch"), "the collector must receive the request span");
    assert(got("/v1/logs", "otlp-e2e-log-line"), "the collector must receive the console line");
    assert(
      posts.every((post) => decoder.decode(post.body).includes("service.name")),
      "every export carries the resource",
    );
  } finally {
    await stop(child, origin);
    await collector.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld refuses telemetry without a bucket to sink it", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/hello.js", import.meta.url).pathname,
  );
  const port = freePort();
  const child = new Deno.Command(binary, {
    env: {
      ...Deno.env.toObject(),
      CELLD_ADDR: `127.0.0.1:${port}`,
      CELLD_TEST_SCRIPT_PATH: scriptPath,
      CELLD_OTEL: "1",
    },
    stdout: "null",
    stderr: "piped",
  }).spawn();
  const status = await child.status;
  const stderr = await new Response(child.stderr).text();
  assert(!status.success, "telemetry with no bucket must fail startup");
  assert(
    stderr.includes("CELLD_OTEL=1 but this node has no bucket"),
    stderr,
  );
});

Deno.test("celld serves full ICU from V8's builtin data", async () => {
  // celld embeds no icudtl.dat: the rusty_v8 prebuilt links the complete
  // data. If a v8 bump reduces it, this fails and the engine must re-embed
  // rusty_v8's third_party/icu/common/icudtl.dat (celld js.rs Engine::init).
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/icu.js", import.meta.url).pathname,
  );
  const { child, origin } = await start({ CELLD_TEST_SCRIPT_PATH: scriptPath });
  try {
    const response = await fetch(`${origin}/js`);
    assertEquals(response.status, 200);
    assertEquals(await response.json(), {
      emoji: true,
      de: "1.234,5",
      month: "January",
    });
  } finally {
    await stop(child, origin);
  }
});

Deno.test({
  name: "celld serves a fast request while another awaits in the same isolate",
  // Ignored until the isolate-multiplexing work lands
  // (wiki/designs/stateless-worker-concurrency.md). The property is real and
  // the test is correct; it is held out of the gate because this suite exits
  // on first failure, and a standing red hides the next one — the exact way
  // three failures stayed invisible behind one on 2026-08-04. Flip to
  // ignore: false with the change.
  ignore: false,
  fn: async () => {
    // A handler that merely awaits (no CPU) must release its isolate for the
    // wait. The fast request has to answer while the slow request still sleeps.
    const scriptPath = decodeURIComponent(
      new URL("../fixtures/celld/awaiting.js", import.meta.url).pathname,
    );
    const { child, origin } = await start({
      CELLD_TEST_SCRIPT_PATH: scriptPath,
    });
    try {
      const slowStarted = Date.now();
      // Keep the slow request from rejecting unhandled if an assertion below
      // fails and the finally block stops the node underneath it.
      const slow = fetch(`${origin}/slow?ms=3000`).then(async (response) => {
        await response.text();
        return Date.now() - slowStarted;
      }).catch(() => -1);
      // Let the slow handler reach its await before asking for anything else.
      await new Promise((resolve) => setTimeout(resolve, 300));

      const fastStarted = Date.now();
      const fast = await fetch(`${origin}/fast`, {
        signal: AbortSignal.timeout(2_000),
      });
      const fastElapsed = Date.now() - fastStarted;
      assertEquals(fast.status, 200);
      assertEquals(await fast.text(), "fast");
      assert(
        fastElapsed < 1_000,
        `a fast request waited ${fastElapsed}ms behind an awaiting handler; ` +
          "an await must release the isolate",
      );
      assert(await slow >= 3_000, "the slow handler must still have slept");
    } finally {
      await stop(child, origin);
    }
  },
});

Deno.test("celld exposes the opt-in Worker Loader through production startup", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/worker-loader.js", import.meta.url).pathname,
  );
  const disabled = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
  });
  try {
    const response = await fetch(disabled.origin, {
      method: "POST",
      body: "before",
    });
    assertEquals(response.status, 501);
    assertEquals(await response.text(), "loader disabled");
  } finally {
    await stop(disabled.child, disabled.origin);
  }

  const enabled = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_WORKER_LOADER: "loader",
  });
  try {
    const response = await fetch(enabled.origin, {
      method: "POST",
      body: "hello",
    });
    assertEquals(response.status, 200);
    assertEquals(response.headers.get("x-celld-loader"), "dynamic-isolate");
    assertEquals(await response.text(), "loaded:POST:hello");
    // Wasm modules cross the loader boundary as bytes and come back as a
    // compiled import inside the dynamic isolate.
    assertEquals(await (await fetch(`${enabled.origin}/wasm`)).text(), "wadd:42");
  } finally {
    await stop(enabled.child, enabled.origin);
  }
});

Deno.test("celld exposes celld's environment-configured AI binding", async () => {
  const s3 = new S3Fixture();
  const source = await Deno.readTextFile(
    decodeURIComponent(new URL("../fixtures/celld/ai-binding.js", import.meta.url).pathname),
  );
  await seedWorkerDeployment(s3, source, "ai-v1");
  const calls: unknown[] = [];
  const ai = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    async (request) => {
      const body = await request.json();
      calls.push(body);
      return Response.json({ accepted: body });
    },
  );
  const address = ai.addr as Deno.NetAddr;
  const endpoint = `http://${address.hostname}:${address.port}`;

  const exercise = async (node: string, binding?: string) => {
    const process = await start({
      ...s3Environment(s3, node),
      CELLD_BUCKET: "managed-test",
      CELLD_AI_URL: endpoint,
      ...(binding ? { CELLD_AI_BINDING: binding } : {}),
    });
    try {
      const response = await fetch(process.origin, {
        method: "POST",
        body: node,
      });
      const body = await response.text();
      assertEquals(response.status, 200, body);
      return JSON.parse(body);
    } finally {
      await stop(process.child, process.origin);
    }
  };

  try {
    assertEquals(await exercise("node-ai-default"), {
      binding: "AI",
      result: {
        accepted: { model: "test-model", input: { prompt: "node-ai-default" } },
      },
    });
    assertEquals(await exercise("node-ai-named", "MODEL"), {
      binding: "MODEL",
      result: {
        accepted: { model: "test-model", input: { prompt: "node-ai-named" } },
      },
    });
    assertEquals(calls, [
      { model: "test-model", input: { prompt: "node-ai-default" } },
      { model: "test-model", input: { prompt: "node-ai-named" } },
    ]);
  } finally {
    await ai.shutdown();
    await s3.server.shutdown();
  }
});

Deno.test("celld streams the existing lab Worker response", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../lab/stream-probe/index.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-stream-lab-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Streamer",
    CELLD_TEST_DO_BINDINGS: "STREAMER=Streamer",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    const streamed = await fetch(`${origin}/?chunks=4&delay=5&size=3`);
    assertEquals(streamed.status, 200);
    assertEquals(streamed.headers.get("x-writes"), "1");
    assertEquals(await streamed.text(), "0:xxx\n1:xxx\n2:xxx\n3:xxx\n");
    assertEquals(await (await fetch(`${origin}/count`)).json(), { writes: 1 });
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld reports where its queued cold starts are parked", async () => {
  // Issue #50: a fleet held `restoring` at 5,944 for fifteen minutes while it
  // served nothing, and the record could not say what those cells were doing.
  // `restoring` is a sum of two very different states -- holding a permit and
  // doing work, or queued behind the activation ceiling with no work started --
  // and only the breakdown tells an operator which.
  //
  // One activation at a time, so everything after the first request queues.
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-queue-census-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_ACTIVATIONS: "1",
    CELLD_MAX_RESIDENT_CELLS: "1000",
  });
  const parked: AbortController[] = [];
  try {
    const flights: Promise<unknown>[] = [];
    for (let i = 0; i < 60; i++) {
      const control = new AbortController();
      parked.push(control);
      flights.push(
        fetch(`${internal(origin)}/do/queued-${i}`, { signal: control.signal })
          .then((response) => response.text(), () => "aborted"),
      );
    }

    // Wait for a queue to exist, then read the breakdown.
    let body: Record<string, number> & { phases: Record<string, number> };
    const deadline = Date.now() + 10_000;
    do {
      body = (await internalJson(origin, "/state")).body as typeof body;
      if (body.activation_waiting > 0) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    } while (Date.now() < deadline);

    assert(
      body.activation_waiting > 0,
      `no cold start queued behind an activation ceiling of 1: ${JSON.stringify(body)}`,
    );
    assertEquals(
      body.activating + body.activation_waiting,
      body.restoring,
      "the parts must sum to the total an operator sees",
    );
    assertEquals(
      body.phases.waiting_activation,
      body.activation_waiting,
      "the census must agree with the queue length",
    );
    for (const control of parked) control.abort();
    await Promise.allSettled(flights);
  } finally {
    for (const control of parked) control.abort();
    await stop(child, origin);
  }
});

Deno.test("celld sheds an idle resident when capacity is exhausted", async () => {
  const { child, origin } = await start();
  try {
    assertEquals((await internalJson(origin, "/cell/a")).response.status, 200);
    assertEquals((await internalJson(origin, "/cell/b")).response.status, 200);
    assertEquals(await strictState(origin), {
      ownership: "memory",
      occupied: 1,
      quiescing: 0,
      evicting: 0,
      releasing: 0,
      adopting: 0,
      restoring: 0,
      handed_off: 0,
      handoff_failed: 0,
      shedding: null,
      residents: ["b"],
      published: ["b"],
      publishes: 2,
      stops: 1,
    });
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld runs the existing actor lab self and cycle paths", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../lab/actor-bench/index.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-actor-lab-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "BenchActor",
    CELLD_TEST_DO_BINDINGS: "ACTOR=BenchActor",
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_MAX_RESIDENT_CELLS: "8",
  });
  try {
    for (
      const [path, hops, finalIndex] of [
        ["/self?prefix=self", 1, 0],
        ["/pair?prefix=pair", 1, 1],
        ["/cycle?prefix=cycle", 2, 0],
        ["/waterfall?prefix=waterfall&hops=4", 4, 4],
      ] as const
    ) {
      const result = await fetch(`${origin}${path}`, {
        signal: AbortSignal.timeout(5_000),
      }).catch((error) => {
        throw new Error(`${path}: ${error}`);
      });
      assert(result.ok, `${path} returned ${result.status}`);
      const body: Json = await result.json();
      assertEquals(body.ok, true);
      assertEquals(body.hops, hops);
      assertEquals(body.final_index, finalIndex);
    }
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld gates every co-hosted Durable Object write, not just the first", async () => {
  // Regression guard for the coverage gap: a resident DO invoked from a
  // co-located worker runs its fetch inline (the owned fast path), which once
  // bypassed the output gate — so only the first (activating, routed) write was
  // gated and the rest were acknowledged before durable. ltx uploads on the
  // gate's path; sequential acked writes must each land a replica PUT.
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const dataDir = await Deno.makeTempDir({ prefix: "celld-gate-cohost-" });
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const { child, origin } = await start(
    {
      AWS_ACCESS_KEY_ID: "fixture-access",
      AWS_SECRET_ACCESS_KEY: "fixture-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      CELLD_NODE: "gate-cohost",
      CELLD_TEST_DATA_DIR: dataDir,
    },
    args,
  );
  try {
    const replicaPuts = () =>
      s3.requests.filter((request) => request.method === "PUT" && request.key.includes("/ltx/"))
        .length;
    const before = replicaPuts();
    const writes = 4;
    for (let i = 0; i < writes; i++) {
      const r = await fetch(`${origin}/counter?name=gated`, {
        signal: AbortSignal.timeout(10_000),
      });
      assert(r.ok, `write ${i} returned ${r.status}`);
      await r.text();
    }
    const syncs = replicaPuts() - before;
    // Each sequential write is acked only after its replica upload, so N
    // writes need at least N PUTs. Before the fix this was 1 (only the
    // activating, routed write); the co-hosted rest went ungated.
    assert(
      syncs >= writes,
      `expected at least ${writes} durability proofs, saw ${syncs}`,
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld holds a reader that starts inside the durability window", async () => {
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const dataDir = await Deno.makeTempDir({ prefix: "celld-gate-reader-" });
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const { child, origin } = await start({
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    AWS_MAX_ATTEMPTS: "1",
    CELLD_NODE: "gate-reader",
    CELLD_TEST_DATA_DIR: dataDir,
  }, args);
  try {
    // Warm the cell before stalling the next replica write, so only the tested
    // write occupies the window.
    assertEquals(await (await fetch(`${origin}/counter?name=reader`)).text(), "1");
    s3.stallReplicaWrites = true;
    const write = fetch(`${origin}/counter?name=reader`);
    const deadline = Date.now() + 5_000;
    while (s3.stalledReplicaWrites.length === 0 && Date.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assertEquals(s3.stalledReplicaWrites.length, 1, "the write did not enter its durability gate");

    let readerSettled = false;
    const read = fetch(`${origin}/counter?name=reader&peek=1`).then(async (response) => {
      readerSettled = true;
      return await response.text();
    });
    await new Promise((resolve) => setTimeout(resolve, 100));
    assertEquals(readerSettled, false, "the reader escaped before the observed write was durable");

    s3.releaseStalledReplicaWrites();
    assertEquals(await (await write).text(), "2");
    assertEquals(await read, "2");
  } finally {
    s3.releaseStalledReplicaWrites();
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld holds read-only egress that starts inside the durability window", async () => {
  // The in-handler counterpart to the reader test above. That test observes
  // only the final response, so it cannot see a side effect leaving the
  // process from inside the handler. A read-only handler advances no write
  // position of its own, so a gate that compares this event's own position
  // against its start snapshot lets the outbound fetch escape while another
  // request's write is still unproven.
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const dataDir = await Deno.makeTempDir({ prefix: "celld-gate-egress-" });
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const received: string[] = [];
  const collector = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    async (request) => {
      received.push(await request.text());
      return new Response("ok");
    },
  );
  const collectorAddress = collector.addr as Deno.NetAddr;
  const sink = encodeURIComponent(
    `http://${collectorAddress.hostname}:${collectorAddress.port}`,
  );
  const { child, origin } = await start({
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    AWS_MAX_ATTEMPTS: "1",
    CELLD_NODE: "gate-egress",
    CELLD_TEST_DATA_DIR: dataDir,
  }, args);
  // Both in-flight requests are settled in `finally` too. An assertion that
  // fails before the awaits below would otherwise leave a rejected promise
  // behind, and the unhandled rejection would mask the assertion.
  let write: Promise<Response> | undefined;
  let read: Promise<string> | undefined;
  try {
    // Warm the cell before stalling the next replica write, so only the tested
    // write occupies the window.
    assertEquals(await (await fetch(`${origin}/counter?name=reader-egress`)).text(), "1");
    s3.stallReplicaWrites = true;
    write = fetch(`${origin}/counter?name=reader-egress`, {
      signal: AbortSignal.timeout(10_000),
    });
    const deadline = Date.now() + 5_000;
    while (s3.stalledReplicaWrites.length === 0 && Date.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assertEquals(s3.stalledReplicaWrites.length, 1, "the write did not enter its durability gate");

    read = fetch(`${origin}/counter?name=reader-egress&peek-fetch=1&sink=${sink}`, {
      signal: AbortSignal.timeout(10_000),
    }).then(async (response) => {
      const body = await response.text();
      assert(response.ok, body);
      return body;
    });
    await new Promise((resolve) => setTimeout(resolve, 250));
    assertEquals(received, [], "read-only egress escaped before the observed write was durable");

    s3.releaseStalledReplicaWrites();
    assertEquals(await (await write).text(), "2");
    assertEquals(await read, "2");
    // The held egress must resume, not vanish. Without this the assertion
    // above would also pass against a broken route or a dropped request.
    const collectorDeadline = Date.now() + 5_000;
    while (received.length === 0 && Date.now() < collectorDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assertEquals(received, ["2"]);
  } finally {
    s3.releaseStalledReplicaWrites();
    await write?.then((response) => response.text()).catch(() => {});
    await read?.catch(() => {});
    await stop(child, origin);
    await collector.shutdown();
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

/// Bring up one celld against the fake S3 with the counter deployment, warm
/// the named cell to `1`, and open a socket the isolate accepts itself. The
/// socket is opened before any stall: the upgrade's own 101 is a read-only
/// response and the response gate holds it too, so a socket opened inside the
/// window would prove nothing about the frames this suite is about.
async function startGatedSocket(node: string, cell: string) {
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const dataDir = await Deno.makeTempDir({ prefix: `celld-${node}-` });
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const { child, origin } = await start({
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    AWS_MAX_ATTEMPTS: "1",
    CELLD_NODE: node,
    CELLD_TEST_DATA_DIR: dataDir,
  }, args);
  return { s3, dataDir, child, origin, cell };
}

async function stopGatedSocket(
  context: { s3: S3Fixture; dataDir: string; child: Deno.ChildProcess; origin: string },
  socket: WebSocket,
) {
  context.s3.releaseStalledReplicaWrites();
  if (socket.readyState < WebSocket.CLOSING) {
    // Closed and awaited before the node is stopped. The close dispatch
    // raises gated frames and teardown waits for them, so racing `stop`
    // against that wait exercises the window the wait's own bound covers --
    // which makes teardown pay that bound, at random, in a test that is not
    // about it.
    const closed = socketEvent(socket, "close", 10_000).catch(() => {});
    socket.close();
    await closed;
  }
  await stop(context.child, context.origin);
  await context.s3.server.shutdown();
  await Deno.remove(context.dataDir, { recursive: true });
}

/// Park a write on the cell's durability gate and answer once it is there, so
/// a frame raised afterwards is raised inside the window.
async function parkWrite(s3: S3Fixture, url: string) {
  s3.stallReplicaWrites = true;
  const write = fetch(url, { signal: AbortSignal.timeout(10_000) });
  const deadline = Date.now() + 5_000;
  while (s3.stalledReplicaWrites.length === 0 && Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  assertEquals(s3.stalledReplicaWrites.length, 1, "the write did not enter its durability gate");
  // Wrapped, never returned bare: an async function flattens a promise it
  // returns, so `await parkWrite(...)` would wait for the parked write.
  return { write };
}

Deno.test("celld holds a read-only WebSocket frame that reveals a pending write", async () => {
  // The `ws_self` channel of the same property the fetch test covers. The
  // message handler writes nothing, so the frame it sends can only be held by
  // a gate that trails the cell's newest pending write rather than this
  // event's own write position.
  const context = await startGatedSocket("gate-ws-read", "ws-reader");
  const { s3, origin } = context;
  const socket = new WebSocket(`${origin.replace("http://", "ws://")}/counter?name=ws-reader&ws=1`);
  let write: Promise<Response> | undefined;
  try {
    await socketEvent(socket, "open");
    assertEquals(await (await fetch(`${origin}/counter?name=ws-reader`)).text(), "1");

    const parked = await parkWrite(s3, `${origin}/counter?name=ws-reader`);
    write = parked.write;
    let frame: string | null = null;
    socket.addEventListener("message", (event) => {
      frame = String((event as MessageEvent).data);
    }, { once: true });
    socket.send("peek");
    await new Promise((resolve) => setTimeout(resolve, 250));
    assertEquals(frame, null, "a WebSocket frame revealed a write that was not yet durable");

    s3.releaseStalledReplicaWrites();
    assertEquals(await (await parked.write).text(), "2");
    const deadline = Date.now() + 5_000;
    while (frame === null && Date.now() < deadline) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    // Non-vacuous: the held frame resumes rather than vanishing, so the
    // assertion above proves an ordering and not a broken route.
    assertEquals(frame, "2");
  } finally {
    await write?.then((response) => response.text()).catch(() => {});
    await stopGatedSocket(context, socket);
  }
});

Deno.test(
  "celld holds a hibernatable WebSocket frame behind another channel's pending write",
  async () => {
    // The `ws_hibernatable` channel of the same property, and the one case the
    // other two cannot reach. The host accepts this socket, so its frames are
    // captured and handed to the cell's barrier queue instead of taking an
    // in-handler durability ticket. That queue only ever held writes a
    // `webSocketMessage` handler made itself, so a write from any other
    // channel was invisible to it -- here an ordinary HTTP request, whose
    // value this frame reads and reveals.
    const context = await startGatedSocket("gate-ws-hibernatable", "ws-hib");
    const { s3, origin } = context;
    const socket = new WebSocket(
      `${origin.replace("http://", "ws://")}/counter?name=ws-hib&ws-hibernatable=1`,
    );
    let write: Promise<Response> | undefined;
    try {
      await socketEvent(socket, "open");
      // Warmed after the socket is open, so the connect handler cannot leave a
      // barrier of its own and the only pending write is the parked one below.
      assertEquals(await (await fetch(`${origin}/counter?name=ws-hib`)).text(), "1");

      const parked = await parkWrite(s3, `${origin}/counter?name=ws-hib`);
      write = parked.write;
      // Collected rather than latched: a single slot cannot tell one frame
      // from two, and the gate must preserve how many frames leave and in
      // what order, not merely that something eventually arrives.
      const frames: string[] = [];
      socket.addEventListener("message", (event) => {
        frames.push(String((event as MessageEvent).data));
      });
      socket.send("peek");
      await new Promise((resolve) => setTimeout(resolve, 250));
      assertEquals(frames, [], "a WebSocket frame revealed a write that was not yet durable");
      // Non-vacuous: a gate that closed the socket instead of holding the
      // frame would satisfy the assertion above for the wrong reason.
      assertEquals(
        socket.readyState,
        WebSocket.OPEN,
        "the gate closed the socket instead of holding its frame",
      );

      s3.releaseStalledReplicaWrites();
      assertEquals(await (await parked.write).text(), "2");
      const deadline = Date.now() + 5_000;
      while (frames.length === 0 && Date.now() < deadline) {
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
      assertEquals(frames, ["2"]);
    } finally {
      await write?.then((response) => response.text()).catch(() => {});
      await stopGatedSocket(context, socket);
    }
  },
);

Deno.test("celld delivers the close reason a read-only close handler chose", async () => {
  // The close frame is the one frame whose destination dies with it: the
  // socket task drains the handler's output and then decides whether to echo
  // the peer's own close instead. A close held past that drain is replaced by
  // the peer's reason, which reads as a clean close of the wrong shape.
  const context = await startGatedSocket("gate-ws-close", "ws-closer");
  const { origin } = context;
  const socket = new WebSocket(`${origin.replace("http://", "ws://")}/counter?name=ws-closer&ws=1`);
  try {
    await socketEvent(socket, "open");
    assertEquals(await (await fetch(`${origin}/counter?name=ws-closer`)).text(), "1");

    const closed = socketEvent(socket, "close");
    socket.close(1000, "client is done");
    const close = await closed as CloseEvent;
    assertEquals(close.code, 1000);
    assertEquals(close.reason, "closed at 1");
  } finally {
    await stopGatedSocket(context, socket);
  }
});

Deno.test("celld closes a WebSocket behind the frames it already held", async () => {
  // A close raised while frames are still held must not overtake them: a
  // WebSocket is an ordered stream, and a peer that sees the close first
  // reads the held frames as belonging to a connection that already ended.
  // Releasing the close early is therefore not a fix for holding it late.
  const context = await startGatedSocket("gate-ws-order", "ws-order");
  const { s3, origin } = context;
  const socket = new WebSocket(`${origin.replace("http://", "ws://")}/counter?name=ws-order&ws=1`);
  let write: Promise<Response> | undefined;
  try {
    await socketEvent(socket, "open");
    assertEquals(await (await fetch(`${origin}/counter?name=ws-order`)).text(), "1");

    const parked = await parkWrite(s3, `${origin}/counter?name=ws-order`);
    write = parked.write;
    const seen: string[] = [];
    socket.addEventListener("message", (event) => {
      seen.push(String((event as MessageEvent).data));
    });
    const closed = socketEvent(socket, "close", 10_000);
    socket.send("peek");
    await new Promise((resolve) => setTimeout(resolve, 250));
    assertEquals(seen, [], "a WebSocket frame revealed a write that was not yet durable");
    socket.close(1000, "client is done");
    await new Promise((resolve) => setTimeout(resolve, 250));
    assertEquals(seen, [], "the close released frames the gate still held");

    s3.releaseStalledReplicaWrites();
    assertEquals(await (await parked.write).text(), "2");
    const close = await closed as CloseEvent;
    assertEquals(seen, ["2"], "the held frame did not arrive before the close");
    assertEquals(close.reason, "closed at 2");
  } finally {
    await write?.then((response) => response.text()).catch(() => {});
    await stopGatedSocket(context, socket);
  }
});

Deno.test("celld delivers the close reason a writing close handler chose", async () => {
  // The same delivery, for a close handler that writes. This one has been
  // broken since the gate could hold a frame at all: the write opens a
  // barrier, the frame waits for it, and the socket task has already decided
  // to echo the peer's close by the time the barrier settles.
  const context = await startGatedSocket("gate-ws-write-close", "ws-write-closer");
  const { origin } = context;
  const socket = new WebSocket(
    `${origin.replace("http://", "ws://")}/counter?name=ws-write-closer&ws=1&write-on-close=1`,
  );
  try {
    await socketEvent(socket, "open");
    assertEquals(await (await fetch(`${origin}/counter?name=ws-write-closer`)).text(), "1");

    const closed = socketEvent(socket, "close", 10_000);
    socket.close(1000, "client is done");
    const close = await closed as CloseEvent;
    assertEquals(close.code, 1000);
    assertEquals(close.reason, "closed at 1");
  } finally {
    await stopGatedSocket(context, socket);
  }
});

Deno.test("celld reactivates a hibernated chatroom from a WebSocket frame", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../lab/chatroom/index.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-websocket-lab-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "ChatRoom",
    CELLD_TEST_DO_BINDINGS: "CHATROOM=ChatRoom",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  const socket = new WebSocket(
    `${origin.replace("http://", "ws://")}/rooms/socket-room?client_id=client-1&after=0`,
  );
  try {
    const opened = socketEvent(socket, "open");
    const ready = socketEvent(socket, "message");
    await opened;
    const readyEvent = await ready as MessageEvent;
    assertEquals(JSON.parse(String(readyEvent.data)).type, "ready");

    const resident = (await internalJson(origin, "/state")).body.residents[0];
    assert(String(resident).startsWith("ChatRoom:"));
    assert((await fetch(`${internal(origin)}/evict/${resident}`)).ok);
    assertEquals((await internalJson(origin, "/state")).body.occupied, 0);

    const broadcast = socketEvent(socket, "message");
    socket.send(JSON.stringify({
      type: "message",
      message_id: "after-hibernation",
      body: "hello from the same socket",
    }));
    const broadcastEvent = await broadcast as MessageEvent;
    const message = JSON.parse(String(broadcastEvent.data));
    assertEquals(message.type, "message");
    assertEquals(message.message_id, "after-hibernation");
    assertEquals(message.client_id, "client-1");
    assertEquals((await internalJson(origin, "/state")).body.occupied, 1);

    const closed = socketEvent(socket, "close");
    socket.close(1000, "test complete");
    await closed;
  } finally {
    if (socket.readyState < WebSocket.CLOSING) socket.close();
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld answers an auto-response match without waking the cell", async () => {
  const dataDir = await Deno.makeTempDir({ prefix: "celld-ws-auto-response-" });
  const scriptPath = `${dataDir}/auto.js`;
  await Deno.writeTextFile(
    scriptPath,
    `export class Probe {
      constructor(ctx) {
        this.ctx = ctx;
        this.ctx.setWebSocketAutoResponse(
          new WebSocketRequestResponsePair("ping", "pong"),
        );
      }
      async fetch(request) {
        const path = new URL(request.url).pathname;
        if (path === "/ws") {
          const pair = new WebSocketPair();
          this.ctx.acceptWebSocket(pair[1]);
          return new Response(null, { status: 101, webSocket: pair[0] });
        }
        if (path === "/report") {
          const sockets = this.ctx.getWebSockets();
          const stamp = sockets.length
            ? this.ctx.getWebSocketAutoResponseTimestamp(sockets[0])
            : null;
          const pair = this.ctx.getWebSocketAutoResponse();
          return Response.json({
            dispatched: (await this.ctx.storage.get("dispatched")) ?? 0,
            pair: pair ? [pair.request, pair.response] : null,
            stamp: stamp ? stamp.getTime() : null,
          });
        }
        if (path === "/unset") {
          this.ctx.setWebSocketAutoResponse();
          return new Response("unset");
        }
        if (path === "/oversize") {
          try {
            this.ctx.setWebSocketAutoResponse(
              new WebSocketRequestResponsePair("x".repeat(2049), "ok"),
            );
            return new Response("no error");
          } catch (error) {
            return new Response(error.constructor.name + ": " + error.message);
          }
        }
        return new Response("probe");
      }
      async webSocketMessage(ws, message) {
        const count = ((await this.ctx.storage.get("dispatched")) ?? 0) + 1;
        await this.ctx.storage.put("dispatched", count);
        ws.send("echo:" + message);
      }
    }
    export default {
      fetch(request, env) {
        return env.PROBE.get(env.PROBE.idFromName("only")).fetch(request);
      },
    };`,
  );
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Probe",
    CELLD_TEST_DO_BINDINGS: "PROBE=Probe",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  const socket = new WebSocket(`${origin.replace("http://", "ws://")}/ws`);
  try {
    await socketEvent(socket, "open");

    // Before any match: the pair reads back, the timestamp is unset.
    let report = (await json(origin, "/report")).body;
    assertEquals(report.pair, ["ping", "pong"]);
    assertEquals(report.stamp, null);
    assertEquals(report.dispatched, 0);

    // A matched message is answered in the shell: the reply arrives, the
    // handler never runs, and the socket's timestamp is stamped.
    const before = Date.now();
    let reply = socketEvent(socket, "message");
    socket.send("ping");
    assertEquals(String(((await reply) as MessageEvent).data), "pong");
    report = (await json(origin, "/report")).body;
    assertEquals(report.dispatched, 0);
    assert(report.stamp !== null && report.stamp >= before - 1_000);

    // A non-matching message dispatches normally.
    reply = socketEvent(socket, "message");
    socket.send("hello");
    assertEquals(String(((await reply) as MessageEvent).data), "echo:hello");
    assertEquals((await json(origin, "/report")).body.dispatched, 1);

    // The killer property: evict the cell, match again, and the cell stays
    // out. The pong comes from the shell while occupied remains zero.
    const resident = (await internalJson(origin, "/state")).body.residents[0];
    assert(String(resident).startsWith("Probe:"));
    assert((await fetch(`${internal(origin)}/evict/${resident}`)).ok);
    assertEquals((await internalJson(origin, "/state")).body.occupied, 0);
    reply = socketEvent(socket, "message");
    socket.send("ping");
    assertEquals(String(((await reply) as MessageEvent).data), "pong");
    assertEquals((await internalJson(origin, "/state")).body.occupied, 0);

    // A non-match still wakes it, exactly as before.
    reply = socketEvent(socket, "message");
    socket.send("hello");
    assertEquals(String(((await reply) as MessageEvent).data), "echo:hello");
    assertEquals((await internalJson(origin, "/state")).body.occupied, 1);

    // Unset: the former request now reaches webSocketMessage.
    assertEquals(await (await fetch(`${origin}/unset`)).text(), "unset");
    assertEquals((await json(origin, "/report")).body.pair, null);
    reply = socketEvent(socket, "message");
    socket.send("ping");
    assertEquals(String(((await reply) as MessageEvent).data), "echo:ping");

    // Workerd's size cap, byte for byte.
    assertEquals(
      await (await fetch(`${origin}/oversize`)).text(),
      "RangeError: Request cannot be larger than 2048 bytes. " +
        "A request of size 2049 was provided.",
    );

    const closed = socketEvent(socket, "close");
    socket.close(1000, "test complete");
    await closed;
  } finally {
    if (socket.readyState < WebSocket.CLOSING) socket.close();
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld delivers a writing connect handler's frames, gated", async () => {
  // A connect handler that writes and then sends a ready frame produces the
  // one frame whose flush must outlive the dispatch: the frame is held for
  // the write's durability, and the dispatch that produced it has already
  // returned by the time the ticket resolves. Two owners silently killed
  // that flush — the dispatch's op region (aborts survivors at close) and
  // the isolate thread's local runtime (unpolled after the dispatch) — so
  // the ready frame never left the process, with no error anywhere. The
  // flush now lives on the host runtime; this pins it.
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/writing_connect.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-writing-connect-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Greeter",
    CELLD_TEST_DO_BINDINGS: "GREETER=Greeter",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  const socket = new WebSocket(`${origin.replace("http://", "ws://")}/greet`);
  try {
    await socketEvent(socket, "open");
    const ready = await socketEvent(socket, "message") as MessageEvent;
    const message = JSON.parse(String(ready.data));
    assertEquals(message.type, "ready");
    assertEquals(message.greeted, 1);

    const closed = socketEvent(socket, "close");
    socket.close(1000, "test complete");
    await closed;
  } finally {
    if (socket.readyState < WebSocket.CLOSING) socket.close();
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld keeps a regular WebSocket resident until it closes", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/regular_websocket.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-regular-websocket-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "RegularSocket",
    CELLD_TEST_DO_BINDINGS: "REGULAR=RegularSocket",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  const socket = new WebSocket(`${origin.replace("http://", "ws://")}/regular`);
  try {
    await socketEvent(socket, "open");
    const resident = (await internalJson(origin, "/state")).body.residents[0];
    assert(String(resident).startsWith("RegularSocket:"));

    assert((await fetch(`${internal(origin)}/evict/${resident}`)).ok);
    assertEquals((await internalJson(origin, "/state")).body.occupied, 1);
    const echoed = socketEvent(socket, "message");
    socket.send("still-resident");
    assertEquals(String((await echoed as MessageEvent).data), "echo:still-resident");

    const closed = socketEvent(socket, "close");
    socket.close(1000, "test complete");
    await closed;
    assert((await fetch(`${internal(origin)}/evict/${resident}`)).ok);
    assertEquals((await internalJson(origin, "/state")).body.occupied, 0);
  } finally {
    if (socket.readyState < WebSocket.CLOSING) socket.close();
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld accepts fresh diagnostic connections while draining", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/regular_websocket.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-drain-diagnostics-" });
  const { child, origin, internalOrigin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "RegularSocket",
    CELLD_TEST_DO_BINDINGS: "REGULAR=RegularSocket",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  const socket = new WebSocket(`${origin.replace("http://", "ws://")}/regular`);
  try {
    await socketEvent(socket, "open");
    assertEquals((await internalJson(origin, "/state")).body.occupied, 1);

    const shutdown = await freshHttp(internalOrigin, "/shutdown", "POST");
    assertEquals(shutdown.status, 200);

    const healthDeadline = Date.now() + 2_000;
    let health = await freshHttp(origin, "/__celld/health");
    while (health.status !== 503 && Date.now() < healthDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 10));
      health = await freshHttp(origin, "/__celld/health");
    }
    assertEquals(health.status, 503);
    const state = await freshHttp(internalOrigin, "/state");
    assertEquals(state.status, 200);
    assertEquals(state.headers.get("connection"), "close");
    assert(state.body.includes('"occupied":1'));

    const abort = await freshHttp(
      internalOrigin,
      "/__abort/example/00000000000000000000000000000000",
      "POST",
    );
    assertEquals(abort.status, 401);
    assertEquals(abort.headers.get("connection"), "close");

    const closed = socketEvent(socket, "close");
    socket.close(1000, "test complete");
    await closed;
  } finally {
    if (socket.readyState < WebSocket.CLOSING) socket.close();
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld tunnels a chatroom WebSocket to its authenticated peer owner", async () => {
  const s3 = new S3Fixture();
  const scriptPath = decodeURIComponent(
    new URL("../lab/chatroom/index.js", import.meta.url).pathname,
  );
  const dataA = await Deno.makeTempDir({ prefix: "celld-websocket-peer-a-" });
  const dataB = await Deno.makeTempDir({ prefix: "celld-websocket-peer-b-" });
  const common = {
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "ChatRoom",
    CELLD_TEST_DO_BINDINGS: "CHATROOM=ChatRoom",
  };
  const owner = await start({
    ...s3Environment(s3, "websocket-owner"),
    ...common,
    CELLD_TEST_DATA_DIR: dataA,
  });
  let ingress: Awaited<ReturnType<typeof start>> | undefined;
  let socket: WebSocket | undefined;
  try {
    const seeded = await fetch(`${owner.origin}/rooms/peer-room/messages`);
    assert(seeded.ok);
    ingress = await start({
      ...s3Environment(s3, "websocket-ingress"),
      ...common,
      CELLD_TEST_DATA_DIR: dataB,
    });
    socket = new WebSocket(
      `${ingress.origin.replace("http://", "ws://")}/rooms/peer-room?client_id=peer-client&after=0`,
    );
    const opened = socketEvent(socket, "open");
    const ready = socketEvent(socket, "message");
    await opened;
    assertEquals(JSON.parse(String((await ready as MessageEvent).data)).type, "ready");

    const ownerResident = (await internalJson(owner.origin, "/state")).body.residents[0];
    assert((await fetch(`${internal(owner.origin)}/evict/${ownerResident}`)).ok);
    assertEquals((await internalJson(owner.origin, "/state")).body.occupied, 0);

    const broadcast = socketEvent(socket, "message");
    socket.send(JSON.stringify({
      type: "message",
      message_id: "through-peer-tunnel",
      body: "remote hello",
    }));
    const message = JSON.parse(String((await broadcast as MessageEvent).data));
    assertEquals(message.message_id, "through-peer-tunnel");
    assertEquals(message.client_id, "peer-client");
    assertEquals((await internalJson(ingress.origin, "/state")).body.occupied, 0);
    assertEquals((await internalJson(owner.origin, "/state")).body.occupied, 1);

    const closed = socketEvent(socket, "close");
    socket.close(1000, "test complete");
    await closed;
  } finally {
    if (socket && socket.readyState < WebSocket.CLOSING) socket.close();
    if (ingress) await stop(ingress.child, ingress.origin);
    await stop(owner.child, owner.origin);
    await s3.server.shutdown();
    await Deno.remove(dataA, { recursive: true });
    await Deno.remove(dataB, { recursive: true });
  }
});

Deno.test("celld runs both outbound WebSocket paths from the existing lab", async () => {
  const echo = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    (request) => {
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.addEventListener("message", (event) => socket.send(event.data));
      return response;
    },
  );
  const echoAddress = echo.addr as Deno.NetAddr;
  const target = `ws://127.0.0.1:${echoAddress.port}`;
  const scriptPath = decodeURIComponent(
    new URL("../lab/ws-client-probe/index.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-outbound-websocket-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "WsClient",
    CELLD_TEST_DO_BINDINGS: "WS_CLIENT=WsClient",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    const worker: Json = await (await fetch(
      `${origin}/worker?target=${encodeURIComponent(target)}&messages=3`,
      { signal: AbortSignal.timeout(5_000) },
    )).json();
    assertEquals(worker.ok, true);
    assertEquals(worker.path, "worker");
    assertEquals(worker.seen, 3);

    const durable: Json = await (await fetch(
      `${origin}/do?target=${encodeURIComponent(target)}&messages=3&cell=outbound-lab`,
      { signal: AbortSignal.timeout(5_000) },
    )).json();
    assertEquals(durable.ok, true);
    assertEquals(durable.path, "do");
    assertEquals(durable.seen, 3);
    assertEquals(durable.runs, 1);
  } finally {
    await stop(child, origin);
    await echo.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld drives the existing chatroom alarm through a core timer", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../lab/chatroom/index.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-alarm-lab-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "ChatRoom",
    CELLD_TEST_DO_BINDINGS: "CHATROOM=ChatRoom",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    const scheduledAt = Date.now() + 100;
    const armed = await fetch(`${origin}/rooms/timer/alarm`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        message_id: "core-timer",
        body: "fired",
        scheduled_at_ms: scheduledAt,
      }),
    });
    assertEquals(armed.status, 202);

    const deadline = Date.now() + 3_000;
    let messages: Array<{ message_id: string }> = [];
    while (Date.now() < deadline) {
      const history: Json = await (await fetch(`${origin}/rooms/timer/messages`)).json();
      messages = history.messages;
      if (messages.some((message) => message.message_id === "core-timer")) break;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(messages.some((message) => message.message_id === "core-timer"));

    const resident = (await internalJson(origin, "/state")).body.residents[0];
    assert((await fetch(`${internal(origin)}/evict/${resident}`)).ok);
    assertEquals((await internalJson(origin, "/state")).body.occupied, 0);
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld hibernates a covered alarm and wakes it without a request", async () => {
  const s3 = new S3Fixture();
  const project = decodeURIComponent(
    new URL("../lab/chatroom", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-hibernated-alarm-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "piped",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  const { child, origin } = await start({
    ...credentials,
    // The near-alarm residency window would hold a cell whose alarm is this
    // close, which is the point of the window and the opposite of what this
    // test is about. Turn it off so hibernation is reachable.
    CELLD_ALARM_RESIDENT_MS: "1",
    CELLD_NODE: "node-a",
    CELLD_TEST_DATA_DIR: dataDir,
  }, args);
  try {
    const scheduledAt = Date.now() + 750;
    const armed = await fetch(`${origin}/rooms/sleeper/alarm`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        message_id: "wake-without-request",
        body: "fired",
        scheduled_at_ms: scheduledAt,
      }),
    });
    assertEquals(armed.status, 202);
    assert([...s3.objects.keys()].some((key) => key.startsWith("wake/")));

    const resident = (await internalJson(origin, "/state")).body.residents[0];
    // Hibernation is refused until the bucket actually holds this epoch, and
    // the fake replicator uploads on its own schedule rather than inside the
    // sync it acknowledges.
    await waitForReplica(s3);
    assert((await fetch(`${internal(origin)}/evict/${resident}`)).ok);
    assertEquals((await internalJson(origin, "/state")).body.occupied, 0);

    const deadline = Date.now() + 4_000;
    let state: Record<string, unknown> = {};
    while (Date.now() < deadline) {
      state = (await internalJson(origin, "/state")).body;
      if ((state.publishes as number) >= 2) break;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert((state.publishes as number) >= 2, "alarm timer did not reactivate the cell");
    let fired = false;
    while (Date.now() < deadline) {
      const history: Json = await (await fetch(`${origin}/rooms/sleeper/messages`)).json();
      fired = history.messages.some((message: { message_id: string }) =>
        message.message_id === "wake-without-request"
      );
      if (fired) break;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(fired);
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

async function evictionUnderSync(sync: string): Promise<{ before: number; after: number }> {
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const dataDir = await Deno.makeTempDir({ prefix: `celld-replica-gate-${sync}-` });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const { child, origin } = await start(
    { ...credentials, CELLD_NODE: `replica-gate-${sync}`, CELLD_TEST_DATA_DIR: dataDir },
    args,
  );
  try {
    // Make the cell resident with healthy replication, then evict and watch
    // whether the durability proof lets it go. (The unprovable-replica case
    // is no longer expressible through this helper: a failed write proof
    // resets the cell before any eviction is asked for -- see the reset test
    // below.)
    await fetch(`${origin}/counter?name=gated`).then((response) => response.text());
    const before = (await internalJson(origin, "/state")).body.occupied as number;
    assertEquals(before, 1, "the cell must be resident before the eviction");
    const resident = (await internalJson(origin, "/state")).body.residents[0];
    await fetch(`${internal(origin)}/evict/${resident}`);
    // The proof has ten seconds to fail; give the verdict room to land.
    const deadline = Date.now() + 15_000;
    let after = before;
    while (Date.now() < deadline) {
      after = (await internalJson(origin, "/state")).body.occupied as number;
      if (after !== before) break;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    return { before, after };
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
}

Deno.test("celld refuses to hibernate a cell with no replica objects", async () => {
  // The fleet's registration ceiling leaves a fifth to a third of published
  // cells with no database registered for replication. `sync_wait` asks the
  // watcher about a path, so for those cells its answer says nothing about
  // whether bytes exist -- and hibernating on that answer deletes the only
  // copy. That is the eviction cohort that 404s on restore and then retries
  // forever.
  //
  // Here the bucket simply has no objects under the cell's epoch prefix. The
  // node must keep the cell rather than trade it for room.
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const dataDir = await Deno.makeTempDir({ prefix: "celld-no-replica-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const { child, origin } = await start(
    { ...credentials, CELLD_NODE: "no-replica", CELLD_TEST_DATA_DIR: dataDir },
    args,
  );
  try {
    // Replicate honestly, then the bucket's replica objects vanish (lost
    // data, foreign cleanup). The sync proof alone would still pass -- no
    // frames are pending -- so only the fail-closed epoch-prefix LIST can
    // notice the bucket holds nothing to restore from.
    assertEquals(await (await fetch(`${origin}/counter?name=orphan`)).text(), "1");
    const resident = (await internalJson(origin, "/state")).body.residents[0];
    for (const key of [...s3.objects.keys()]) {
      if (key.includes("/ltx/")) s3.objects.delete(key);
    }
    s3.failReplicaWrites = true;
    await fetch(`${internal(origin)}/evict/${resident}`);
    const deadline = Date.now() + 15_000;
    let occupied = 1;
    while (Date.now() < deadline) {
      occupied = (await internalJson(origin, "/state")).body.occupied as number;
      if (occupied === 0) break;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assertEquals(
      [...s3.objects.keys()].filter((key) => key.includes("/ltx/")),
      [],
      "the premise: this cell has no replica objects at all",
    );
    assertEquals(
      occupied,
      1,
      "a cell with no replica objects was hibernated; its state is gone and \
       every restore of it will 404",
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld resets a cell rather than keep state it cannot prove durable", async () => {
  // This test used to assert the weaker contract: an unprovable replica kept
  // the cell resident ("refuses to hibernate"). Resident was itself the bug
  // -- the cell kept serving, from local memory, the very write whose
  // failure the caller had just been told about (Heyang Zhou's
  // FailedIsNotServed, CelldPersistence.tla). With StopCause::Reset the cell
  // is stopped, the local image discarded, and the next activation restores
  // the acked history from the bucket. Nothing unproven survives -- in
  // memory, on disk, or in a hibernation snapshot -- so the old observable
  // (a cell wedged resident) is gone by design, and the assertion moves to
  // the thing that actually matters: the unacknowledged write never
  // reappears.
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const dataDir = await Deno.makeTempDir({ prefix: "celld-reset-unproven-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const { child, origin } = await start(
    { ...credentials, CELLD_NODE: "reset-unproven", CELLD_TEST_DATA_DIR: dataDir },
    args,
  );
  try {
    // An acked write, durable in the bucket.
    assertEquals(await (await fetch(`${origin}/counter?name=gated`)).text(), "1");
    // Break replication and commit one more. Its gate can never open, so the
    // caller is abandoned without an acknowledgement.
    const replicaWrites = () =>
      s3.requests.filter(({ method, key }) => method === "PUT" && key.includes("/ltx/"))
        .length;
    const writesBeforeFailure = replicaWrites();
    s3.failReplicaWrites = true;
    const unproven = fetch(`${origin}/counter?name=gated`, {
      signal: AbortSignal.timeout(2_000),
    }).then((response) => response.body?.cancel()).catch(() => {});
    // The first request can hibernate before this fetch reaches the cell. Do
    // not mistake that earlier occupied=0 for the failed write's reset.
    const attemptedDeadline = Date.now() + 5_000;
    while (replicaWrites() === writesBeforeFailure && Date.now() < attemptedDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(
      replicaWrites() > writesBeforeFailure,
      "the injected replica failure was never exercised",
    );
    // The failed proof resets the cell -- no eviction was asked for.
    const deadline = Date.now() + 15_000;
    let occupied = 1;
    while (Date.now() < deadline) {
      occupied = (await internalJson(origin, "/state")).body.occupied as number;
      if (occupied === 0) break;
      await new Promise((resolve) => setTimeout(resolve, 100));
    }
    assertEquals(
      occupied,
      0,
      "a cell holding state it could not prove durable must reset, not stay \
       resident serving that state",
    );
    await unproven;
    // Replication heals; the next request restores from the bucket. "2" is
    // the acked history plus this request; "3" would be the node serving a
    // write it told no one about.
    s3.failReplicaWrites = false;
    assertEquals(await (await fetch(`${origin}/counter?name=gated`)).text(), "2");
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }

  // And a healthy eviction still goes through: the reset above is the
  // durability verdict deciding, not eviction being broken.
  const healthy = await evictionUnderSync("ok");
  assertEquals(healthy.after, 0, "a provable replica must let the cell go");
});

Deno.test("celld withholds the alarm acknowledgement until the wake entry lands", async () => {
  // The kill test next door shows an acknowledged alarm surviving, but a kill
  // a few milliseconds later cannot distinguish "durable before the answer"
  // from "durable very shortly after it". Only one of those is a guarantee.
  //
  // So hold the wake write open and watch the caller. If the acknowledgement
  // is a promise of durability it cannot arrive while the write is still in
  // the air; if it arrives anyway, the promise is a guess that usually wins a
  // race.
  const s3 = new S3Fixture();
  const project = decodeURIComponent(
    new URL("../lab/chatroom", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-arm-gate-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "piped",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  const { child, origin } = await start({
    ...credentials,
    CELLD_NODE: "arm-gate",
    CELLD_TEST_DATA_DIR: dataDir,
  }, args);
  try {
    s3.stallWakeWrites = true;
    let answered = false;
    const arming = fetch(`${origin}/rooms/gated/alarm`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        message_id: "gated",
        body: "fired",
        scheduled_at_ms: Date.now() + 60_000,
      }),
    }).then((response) => {
      answered = true;
      return response;
    });

    // Long enough that an ungated answer would certainly have arrived: the
    // same request answers in single-digit milliseconds when nothing is held.
    const deadline = Date.now() + 3_000;
    while (Date.now() < deadline && s3.stalledWakeWrites.length === 0) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assert(s3.stalledWakeWrites.length > 0, "no wake write was attempted at all");
    await new Promise((resolve) => setTimeout(resolve, 500));
    assert(
      !answered,
      "the arm was acknowledged while its wake entry was still in flight, so \
       the acknowledgement promises nothing",
    );

    // Release it and the answer arrives.
    s3.stallWakeWrites = false;
    for (const release of s3.stalledWakeWrites.splice(0)) release();
    assertEquals((await arming).status, 202);
  } finally {
    s3.stallWakeWrites = false;
    for (const release of s3.stalledWakeWrites.splice(0)) release();
    await stop(child, origin);
    await s3.server.shutdown();
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld fires an alarm the caller was promised even if the node is killed", async () => {
  // The boot-scan case next door hibernates the cell and stops the node
  // cleanly, so the alarm is written down by an orderly shutdown. This is the
  // case an orderly shutdown cannot speak for: the acknowledgement is the
  // whole promise. `setAlarm` withholds its response until the wake entry is
  // durable in the bucket, which means a 202 is a claim that the alarm now
  // survives this process -- so the honest test is to destroy the process the
  // instant the claim is made, with nothing evicted and nothing flushed.
  //
  // The assertion is that a cell reactivates on a node that was never asked
  // for it. Nothing else can cause that: no request is ever sent to the second
  // node, so the only thing that can wake a cell there is an entry the first
  // node left behind before it died.
  const s3 = new S3Fixture();
  const project = decodeURIComponent(
    new URL("../lab/chatroom", import.meta.url).pathname,
  );
  const firstData = await Deno.makeTempDir({ prefix: "celld-killed-alarm-first-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-killed-alarm-second-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "piped",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  const first = await start({
    ...credentials,
    CELLD_NODE: "killed-a",
    CELLD_TEST_DATA_DIR: firstData,
  }, args);
  const scheduledAt = Date.now() + 1_000;
  const armed = await fetch(`${first.origin}/rooms/killed/alarm`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      message_id: "survived-the-kill",
      body: "fired",
      scheduled_at_ms: scheduledAt,
    }),
  });
  assertEquals(armed.status, 202, "the arm was acknowledged, so it is promised");

  // No eviction, no shutdown, no chance to flush anything.
  first.child.kill("SIGKILL");
  await first.child.status;

  const lease = s3.read("nodes/killed-a.json");
  s3.seed("nodes/killed-a.json", { ...lease, expires_ms: Date.now() - 1 });
  await new Promise((resolve) => setTimeout(resolve, Math.max(0, scheduledAt - Date.now() + 50)));

  const second = await start({
    ...credentials,
    CELLD_NODE: "killed-b",
    CELLD_TEST_DATA_DIR: secondData,
  }, args);
  try {
    const deadline = Date.now() + 8_000;
    let woke = false;
    while (Date.now() < deadline) {
      const state = (await internalJson(second.origin, "/state")).body;
      if ((state.publishes as number) > 0) {
        woke = true;
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
    assert(
      woke,
      "no cell reactivated on a node nobody asked, so the acknowledged alarm \
       did not survive the kill",
    );
  } finally {
    await stop(second.child, second.origin);
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

Deno.test("celld cold-restores acknowledged writes made by an RPC method", async () => {
  // The sibling of the fetch test below, for the path Cloudflare's docs
  // recommend over fetch. It is not redundant: until 2026-08-05 an RPC
  // method's writes were never replicated at all -- the reply was
  // acknowledged, the cell's bucket prefix held only own.json, and a SIGKILL
  // lost every acked write. The fetch test could not see it, because
  // call_dispatch_rpc never sampled the committed-write position, so the
  // output gate had nothing to hold the reply behind.
  //
  // Delete the sampling in call_dispatch_rpc and this test answers count=1
  // on the cold restore instead of WRITES + 1.
  const s3 = new S3Fixture();
  const project = decodeURIComponent(
    new URL("../lab/rpc-durability", import.meta.url).pathname,
  );
  const firstData = await Deno.makeTempDir({ prefix: "celld-rpc-durable-a-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-rpc-durable-b-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "null",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  // The stateless Worker and the Durable Object use separate isolate pools,
  // so this call takes the cross-isolate RPC path. The same-isolate fast path
  // was already gated, so it would not detect this regression.
  const first = await start({
    ...credentials,
    CELLD_NODE: "rpc-durable-a",
    CELLD_TEST_DATA_DIR: firstData,
  }, args);
  const WRITES = 10;
  const counts = await Promise.all(
    Array.from({ length: WRITES }, async () => {
      const response = await fetch(`${first.origin}/rpc-durable`);
      assertEquals(response.status, 200);
      return ((await response.json()) as { count: number }).count;
    }),
  );
  assertEquals(
    [...counts].sort((a, b) => a - b),
    Array.from({ length: WRITES }, (_, i) => i + 1),
  );

  // Nothing evicted, nothing flushed: only the gate can have made these
  // durable.
  first.child.kill("SIGKILL");
  await first.child.status;

  const lease = s3.read("nodes/rpc-durable-a.json");
  s3.seed("nodes/rpc-durable-a.json", { ...lease, expires_ms: Date.now() - 1 });

  const second = await start({
    ...credentials,
    CELLD_NODE: "rpc-durable-b",
    CELLD_TEST_DATA_DIR: secondData,
  }, args);
  try {
    const response = await fetch(`${second.origin}/rpc-durable`);
    assertEquals(response.status, 200);
    const body = (await response.json()) as { count: number };
    assertEquals(
      body.count,
      WRITES + 1,
      `cold restore answered count=${body.count}: ` +
        `${WRITES + 1 - body.count} acknowledged RPC write(s) never reached ` +
        "the bucket",
    );
  } finally {
    await stop(second.child, second.origin);
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

Deno.test("celld cold-restores every acknowledged write after a SIGKILL", async () => {
  // The output gate's whole claim is that a write response is withheld until
  // the write is recoverable from the bucket, so a 200 carrying `count: N` is
  // a durability statement about all N increments. The honest test is the
  // fleet's rapid one, in miniature: burst concurrent writes at one cell,
  // destroy the process the instant the last ack returns — nothing evicted,
  // nothing flushed — and cold-restore on a node with an empty data dir. The
  // counter is its own oracle: if any acked write died in the ack→upload
  // window, the next increment lands on stale state and answers with a count
  // smaller than what was already acknowledged.
  //
  // The DST cannot hold this line: a write path that skips the gate emits no
  // `Wrote` event at all, so only real I/O against a real bucket can. The
  // fleet run that motivated it lost 19 of 20 acked writes.
  const s3 = new S3Fixture();
  const project = decodeURIComponent(
    new URL("../lab/stateful-cutover", import.meta.url).pathname,
  );
  const firstData = await Deno.makeTempDir({ prefix: "celld-kill-window-a-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-kill-window-b-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "null",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  const first = await start({
    ...credentials,
    CELLD_NODE: "kill-window-a",
    CELLD_TEST_DATA_DIR: firstData,
  }, args);
  const WRITES = 20;
  const counts = await Promise.all(
    Array.from({ length: WRITES }, async () => {
      const response = await fetch(`${first.origin}/kill-window`);
      assertEquals(response.status, 200);
      return ((await response.json()) as { count: number }).count;
    }),
  );
  // Input gates make the read-modify-write atomic per event, so the acks are
  // exactly 1..WRITES — every one of them a durability claim.
  assertEquals(
    [...counts].sort((a, b) => a - b),
    Array.from({ length: WRITES }, (_, i) => i + 1),
  );

  // No eviction, no shutdown, no chance to flush anything.
  first.child.kill("SIGKILL");
  await first.child.status;

  const lease = s3.read("nodes/kill-window-a.json");
  s3.seed("nodes/kill-window-a.json", { ...lease, expires_ms: Date.now() - 1 });

  const second = await start({
    ...credentials,
    CELLD_NODE: "kill-window-b",
    CELLD_TEST_DATA_DIR: secondData,
  }, args);
  try {
    const response = await fetch(`${second.origin}/kill-window`);
    assertEquals(response.status, 200);
    const body = (await response.json()) as { count: number };
    assertEquals(
      body.count,
      WRITES + 1,
      `cold restore answered count=${body.count}: ` +
        `${WRITES + 1 - body.count} acknowledged write(s) died in the ` +
        "ack→upload window",
    );
  } finally {
    await stop(second.child, second.origin);
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

Deno.test("celld holds an acknowledged deleteAll to the same durability bar", async () => {
  // deleteAll is a DROP TABLE sweep, and DROP changes no rows — so a handler
  // whose only mutation is deleteAll() looked read-only to the output gate:
  // acknowledged with no durability proof and no upload even scheduled. Kill
  // the node after that ack and the deleted data resurrected on cold
  // restore, after an acknowledged delete. workerd's contract is explicit:
  // deleteAll always requires confirmation (actor-sqlite.c++:863). The fix
  // adds the schema cookie to write_position, so deleteAll and user DDL both
  // enter the gate; this test is red without that term. (Widened only after
  // the gated-frame flush learned to outlive its dispatch — before that,
  // counting DDL silently lost lazily-CREATE-ing connect handlers' frames.)
  const s3 = new S3Fixture();
  await seedCounterDeployment(s3);
  const firstData = await Deno.makeTempDir({ prefix: "celld-wipe-kill-a-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-wipe-kill-b-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const first = await start(
    { ...credentials, CELLD_NODE: "wipe-kill-a", CELLD_TEST_DATA_DIR: firstData },
    args,
  );
  // A durable count, then an acknowledged wipe, then nothing — no eviction,
  // no flush, no further write that could carry the wipe to the bucket.
  assertEquals(await (await fetch(`${first.origin}/counter?name=wiped`)).text(), "1");
  assertEquals(await (await fetch(`${first.origin}/counter?name=wiped&wipe`)).text(), "wiped");
  first.child.kill("SIGKILL");
  await first.child.status;

  const lease = s3.read("nodes/wipe-kill-a.json");
  s3.seed("nodes/wipe-kill-a.json", { ...lease, expires_ms: Date.now() - 1 });

  const second = await start(
    { ...credentials, CELLD_NODE: "wipe-kill-b", CELLD_TEST_DATA_DIR: secondData },
    args,
  );
  try {
    const response = await fetch(`${second.origin}/counter?name=wiped`);
    assertEquals(response.status, 200);
    assertEquals(
      await response.text(),
      "1",
      "the acknowledged deleteAll died in the ack→upload window: the deleted \
       count resurrected on cold restore",
    );
  } finally {
    await stop(second.child, second.origin);
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

Deno.test("celld boot scan restores and fires a hibernated alarm", async () => {
  const s3 = new S3Fixture();
  const project = decodeURIComponent(new URL("../lab/chatroom", import.meta.url).pathname);
  const firstData = await Deno.makeTempDir({ prefix: "celld-alarm-boot-a-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-alarm-boot-b-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = [
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
  ];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "null",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  const first = await start({
    ...credentials,
    CELLD_ALARM_RESIDENT_MS: "1",
    CELLD_NODE: "node-a",
    CELLD_TEST_DATA_DIR: firstData,
  }, args);
  const scheduledAt = Date.now() + 1_000;
  const armed = await fetch(`${first.origin}/rooms/restart/alarm`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      message_id: "boot-wake",
      body: "fired",
      scheduled_at_ms: scheduledAt,
    }),
  });
  assertEquals(armed.status, 202);
  const resident = (await internalJson(first.origin, "/state")).body.residents[0];
  assert((await fetch(`${internal(first.origin)}/evict/${resident}`)).ok);
  await waitForReplica(s3);
  await stop(first.child, first.origin);
  const lease = s3.read("nodes/node-a.json");
  s3.seed("nodes/node-a.json", { ...lease, expires_ms: Date.now() - 1 });
  await new Promise((resolve) => setTimeout(resolve, Math.max(0, scheduledAt - Date.now() + 50)));

  const second = await start({
    ...credentials,
    CELLD_NODE: "node-b",
    CELLD_TEST_DATA_DIR: secondData,
  }, args);
  try {
    const deadline = Date.now() + 5_000;
    let fired = false;
    while (Date.now() < deadline) {
      const state = (await internalJson(second.origin, "/state")).body;
      if (state.publishes > 0) {
        const history: Json = await (await fetch(`${second.origin}/rooms/restart/messages`)).json();
        fired = history.messages.some((message: { message_id: string }) =>
          message.message_id === "boot-wake"
        );
        if (fired) break;
      }
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert(fired, "boot wake did not fire the persisted alarm");
  } finally {
    await stop(second.child, second.origin);
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

Deno.test("celld materializes and evicts a SQLite-backed cell runtime", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-cell-runtime-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_TEST_FAIL_PUBLISH_ONCE: "1",
  });
  try {
    const denied = await internalJson(origin, "/do/counter-a");
    assertEquals(denied.response.status, 503);
    assertEquals(denied.body, { error: "PublishFailed" });
    assertEquals(await settledState(origin), {
      ownership: "memory",
      occupied: 0,
      quiescing: 0,
      evicting: 0,
      releasing: 0,
      adopting: 0,
      restoring: 0,
      handed_off: 0,
      handoff_failed: 0,
      shedding: null,
      residents: [],
      published: [],
      publishes: 1,
      stops: 1,
    });

    assertEquals(await (await fetch(`${internal(origin)}/do/counter-a`)).text(), "1");
    assertEquals(await (await fetch(`${internal(origin)}/do/counter-a`)).text(), "2");
    assertEquals(await strictState(origin), {
      ownership: "memory",
      occupied: 1,
      quiescing: 0,
      evicting: 0,
      releasing: 0,
      adopting: 0,
      restoring: 0,
      handed_off: 0,
      handoff_failed: 0,
      shedding: null,
      residents: ["Counter:counter-a"],
      published: ["Counter:counter-a"],
      publishes: 2,
      stops: 1,
    });

    assert((await fetch(`${internal(origin)}/evict/Counter:counter-a`)).ok);
    assertEquals((await internalJson(origin, "/state")).body.occupied, 0);
    assertEquals(await (await fetch(`${internal(origin)}/do/counter-a`)).text(), "3");
    assertEquals((await internalJson(origin, "/state")).body.publishes, 3);
    assertEquals((await internalJson(origin, "/state")).body.stops, 2);
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("a standalone eviction wake survives a same-data-dir restart", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-standalone-restart-" });
  const environment = {
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DATA_DIR: dataDir,
    CELLD_NODE: "standalone-restart",
  };
  try {
    const first = await start(environment);
    try {
      assertEquals(await (await fetch(`${internal(first.origin)}/do/counter-a`)).text(), "1");
      assert((await fetch(`${internal(first.origin)}/evict/Counter:counter-a`)).ok);
      assertEquals((await internalJson(first.origin, "/state")).body.occupied, 0);
      assertEquals(await (await fetch(`${internal(first.origin)}/do/counter-a`)).text(), "2");

      // No epoch transition moves the SQLite family in standalone mode, so
      // there is no WAL/SHM/DB rename boundary at which a crash can split it.
      const stable = `${dataDir}/Counter:counter-a/ltx/e1/db.sqlite`;
      assert((await Deno.stat(stable)).isFile);
      await assertRejects(
        () => Deno.stat(`${dataDir}/Counter:counter-a/ltx/e2/db.sqlite`),
        Deno.errors.NotFound,
      );
    } finally {
      await stop(first.child, first.origin);
    }

    const second = await start(environment);
    try {
      assertEquals(
        await (await fetch(`${internal(second.origin)}/do/counter-a?peek`)).text(),
        "2",
      );
      assertEquals(await (await fetch(`${internal(second.origin)}/do/counter-a`)).text(), "3");
    } finally {
      await stop(second.child, second.origin);
    }
  } finally {
    await Deno.remove(dataDir, { recursive: true });
  }
});

/// An eviction must destroy what a cell holds in memory, and nothing else.
///
/// The cell kept its JavaScript instance when it stopped, so the next event got
/// the instance back and the constructor never ran a second time. A cell that
/// cached a stored value in a field then served the cached value after a
/// restore replaced the data underneath it, and the memory the instance held
/// could not be reclaimed -- the node cannot shed a cell that already left
/// residency. Releasing the instance is what fixes both, so this pins the
/// release from all three sides: the field goes, and the storage and the id
/// name stay.
///
/// The first two requests are the control. They share one residency, so the
/// field must survive between them -- without that, an assertion that the field
/// is gone after an eviction passes even if the field never worked at all.
Deno.test("an evicted cell loses its memory and keeps its storage and name", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/instance.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-cell-instance-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Instance",
    CELLD_TEST_DO_BINDINGS: "INSTANCE=Instance",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  const call = async () =>
    await (await fetch(`${origin}/cell?name=alice`)).json() as {
      remembered: string | null;
      stored: string | null;
      name: string | null;
    };
  try {
    assertEquals(await call(), {
      remembered: null,
      stored: "written",
      name: "alice",
    });
    assertEquals(await call(), {
      remembered: "yes",
      stored: "written",
      name: "alice",
    });

    const [scope] = (await internalJson(origin, "/state")).body
      .residents as string[];
    assert((await fetch(`${internal(origin)}/evict/${scope}`)).ok);
    assertEquals((await internalJson(origin, "/state")).body.occupied, 0);

    assertEquals(await call(), {
      remembered: null,
      stored: "written",
      name: "alice",
    });
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

/// A breakage belongs to the instance that broke, not to the isolate that
/// hosted it.
///
/// A cell broken under a stub-mediated abort was recorded in `__brokenActors`,
/// which nothing removed, so the cell refused every later RPC with the original
/// reason for the life of the isolate -- including after an eviction handed it
/// a newly constructed instance. The stub that carried the breakage outlived
/// the residency too, and calling through it reached the released instance
/// instead of failing.
Deno.test("an evicted cell drops its breakage and the stub that carried it", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/residency.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-cell-residency-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Keeper,Holder",
    CELLD_TEST_DO_BINDINGS: "KEEPER=Keeper,HOLDER=Holder",
    CELLD_TEST_DATA_DIR: dataDir,
    // Both cells must be resident together: the stub is local only while the
    // holder and the keeper share an isolate.
    CELLD_MAX_RESIDENT_CELLS: "4",
  });
  const call = async (path: string) =>
    await (await fetch(`${origin}${path}`)).json() as {
      ok?: string;
      error?: string;
    };
  const evictKeeper = async () => {
    const residents = (await internalJson(origin, "/state")).body
      .residents as string[];
    const keeper = residents.find((scope) => scope.startsWith("Keeper:"));
    assert(keeper, `no resident keeper in ${JSON.stringify(residents)}`);
    assert((await fetch(`${internal(origin)}/evict/${keeper}`)).ok);
  };
  try {
    assertEquals(await call("/ping"), { ok: "pong" });
    // The control: the stub reaches the keeper for as long as it is resident.
    assertEquals(await call("/hold"), { ok: "handle" });
    assertEquals(await call("/held"), { ok: "handle" });

    await evictKeeper();
    // The stub was minted by the residency that ended, so it fails rather
    // than reaching the instance the eviction released.
    const held = await call("/held");
    assert(
      held.error?.includes("no longer runs on this node"),
      `a stub of an evicted cell must fail loudly, got ${JSON.stringify(held)}`,
    );

    assertEquals(await call("/hold"), { ok: "handle" });
    assert((await call("/break")).error);
    // The second control: while the residency lasts, the breakage stands.
    assert((await call("/ping")).error, "a broken cell must refuse RPC");

    await evictKeeper();
    assertEquals(await call("/ping"), { ok: "pong" });
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

/// A cell scope becomes a path component under the data directory and a key
/// under the bucket prefix, so a scope carrying its own path segments walks out
/// of both. `fetch` normalises `..` away before the request leaves, so the
/// traversal only reaches celld over a raw socket — which is exactly how an
/// attacker would send it.
async function rawRequestStatus(origin: string, path: string): Promise<number> {
  const { hostname, port } = new URL(origin);
  const connection = await Deno.connect({
    hostname,
    port: Number(port),
  });
  try {
    await connection.write(
      new TextEncoder().encode(
        `GET ${path} HTTP/1.1\r\nHost: ${hostname}\r\nConnection: close\r\n\r\n`,
      ),
    );
    const reply = new Uint8Array(256);
    const read = await connection.read(reply);
    const status = new TextDecoder().decode(reply.subarray(0, read ?? 0));
    return Number(status.split(" ")[1]);
  } finally {
    connection.close();
  }
}

Deno.test("celld refuses a cell scope that would escape the data directory", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-scope-fence-" });
  const escape = await Deno.makeTempDir({ prefix: "celld-scope-escape-" });
  const { child, origin, internalOrigin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_WORKERS: "2",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    // `escape` is a sibling of the data directory. Three `..` reach it, not
    // two: the leading `Counter:..` is a LITERAL directory name, so climbing
    // out of it consumes the first one. Without the gate this exact request
    // answers 200 and leaves a db.sqlite (plus -wal and -shm) under `escape`.
    const target = `../../../${escape.split("/").pop()}/pwn`;

    // The class is real, so nothing but the scope gate stands in the way.
    assertEquals(await rawRequestStatus(internalOrigin, `/do/Counter:${target}`), 400);
    // And a class that does not exist must be refused at the same point: the
    // restore effect runs on a successful ownership claim, before the class is
    // ever checked, so the directories appear either way.
    assertEquals(await rawRequestStatus(internalOrigin, `/do/Z:${target}`), 400);

    assertEquals(
      await Array.fromAsync(Deno.readDir(escape)),
      [],
      "nothing may be created outside the data directory",
    );
    // The literal `Counter:..` and `Z:..` directories the unfenced path leaves
    // behind inside the data directory must not appear either.
    assertEquals(
      (await Array.fromAsync(Deno.readDir(dataDir)))
        .map((entry) => entry.name)
        .filter((name) => name.includes("..")),
      [],
      "no traversal component may reach the data directory",
    );
    assertEquals((await internalJson(origin, "/state")).body.residents, []);

    // The fence must not cost a legitimate scope.
    assertEquals(await (await fetch(`${internalOrigin}/do/counter-a`)).text(), "1");
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
    await Deno.remove(escape, { recursive: true });
  }
});

Deno.test("celld refuses a bare traversal scope on the unprefixed routes", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  // The data directory is nested, so its parent is a directory this test owns
  // and can assert on. A bare `..` climbs exactly one level, so the parent is
  // where the escape lands.
  const base = await Deno.makeTempDir({ prefix: "celld-dotdot-" });
  const dataDir = `${base}/data`;
  await Deno.mkdir(dataDir);
  const { child, origin, internalOrigin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_WORKERS: "2",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    // `/do/` prefixes a bare id with the class, so `..` becomes the literal
    // `Counter:..` and stays put. `/cell/` and `/evict/` do not prefix, so the
    // scope reaches `db_path` as `..` and `data_dir.join("..")` is the parent.
    // The charset admits `..` — it is one component — so only the name check
    // stands between this request and a write outside the data directory.
    assertEquals(await rawRequestStatus(internalOrigin, "/cell/.."), 400);
    assertEquals(await rawRequestStatus(internalOrigin, "/evict/.."), 400);
    assertEquals(await rawRequestStatus(internalOrigin, "/cell/."), 400);

    assertEquals(
      (await Array.fromAsync(Deno.readDir(base)))
        .map((entry) => entry.name)
        .sort(),
      ["data"],
      "nothing may be created beside the data directory",
    );
    assertEquals((await internalJson(origin, "/state")).body.residents, []);

    // The fence must not cost a legitimate scope on the same routes.
    assertEquals(
      (await internalJson(origin, "/cell/Counter:ok")).body.route,
      "local",
    );
  } finally {
    await stop(child, origin);
    await Deno.remove(base, { recursive: true });
  }
});

Deno.test("celld applies the fleet length bound to the scope the class prefix makes", async () => {
  const s3 = new S3Fixture();
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-scope-length-" });
  const { child, origin, internalOrigin } = await start({
    ...s3Environment(s3, "node-scope-length"),
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_WORKERS: "2",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  // `/do/` prefixes a bare id with the class, so the scope that reaches storage
  // is longer than the id the gate sees first. The bound is fleet-wide, so the
  // same cell scope is valid or invalid on every node that can join the fleet.
  const maxScope = 255;
  const prefix = "Counter:".length;
  try {
    // One byte over once the prefix is on. Gating the id alone admits this,
    // the ownership CAS commits cells/<scope>/own.json durably, and only then
    // does create_dir_all fail — an owned cell that can never start.
    assertEquals(
      await rawRequestStatus(
        internalOrigin,
        `/do/${"a".repeat(maxScope - prefix + 1)}`,
      ),
      400,
    );
    assertEquals((await internalJson(origin, "/state")).body.residents, []);
    assertEquals(
      [...s3.objects.keys()].filter((key) => key.endsWith("/own.json")),
      [],
      "a refused scope may not commit ownership",
    );
    assertEquals(
      await Array.fromAsync(Deno.readDir(dataDir)),
      [],
      "a refused scope may not leave a directory behind",
    );

    // Exactly the bound with the prefix on must still serve, so the fence
    // costs no id a client can legitimately use.
    const longest = "a".repeat(maxScope - prefix);
    assertEquals(await (await fetch(`${internalOrigin}/do/${longest}`)).text(), "1");
    assertEquals(
      (await Array.fromAsync(Deno.readDir(dataDir))).map((entry) => entry.name),
      [`Counter:${longest}`],
      "the longest admitted scope becomes a directory",
    );
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
    await s3.server.shutdown();
  }
});

Deno.test("celld ignores a wake scope above the fleet storage limit", async () => {
  const s3 = new S3Fixture();
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-wake-scope-length-" });
  const oversized = "a".repeat(256);
  s3.seed(`wake/2020-01-01T00:00/${oversized}`, new Uint8Array());
  const { child, origin } = await start({
    ...s3Environment(s3, "node-wake-scope-length"),
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    await new Promise((resolve) => setTimeout(resolve, 100));
    assertEquals(
      [...s3.objects.keys()].filter((key) => key.endsWith("/own.json")),
      [],
      "an unusable wake scope may not commit ownership",
    );
    assertEquals((await internalJson(origin, "/state")).body.residents, []);
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
    await s3.server.shutdown();
  }
});

Deno.test("celld routes a production Durable Object namespace binding through the core", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-do-binding-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DO_BINDINGS: "COUNTER=Counter",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    assertEquals(await (await fetch(`${origin}/counter?name=bound`)).text(), "1");
    assertEquals(await (await fetch(`${origin}/counter?name=bound`)).text(), "2");
    assertEquals((await internalJson(origin, "/state")).body.occupied, 1);
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld routes native structured-clone RPC through the core", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/native_rpc.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-native-rpc-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "RpcActor",
    CELLD_TEST_DO_BINDINGS: "RPC=RpcActor",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    assertEquals(await (await fetch(`${origin}/`)).json(), {
      calls: 1,
      sum: 42,
      bytes: [1, 2, 3, 255],
      answer: 42,
    });
    assertEquals(await (await fetch(`${origin}/`)).json(), {
      calls: 2,
      sum: 42,
      bytes: [1, 2, 3, 255],
      answer: 42,
    });
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld preserves structured-clone RPC across peer routing", async () => {
  const s3 = new S3Fixture();
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/native_rpc.js", import.meta.url).pathname,
  );
  const dataA = await Deno.makeTempDir({ prefix: "celld-rpc-peer-a-" });
  const dataB = await Deno.makeTempDir({ prefix: "celld-rpc-peer-b-" });
  const common = {
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "RpcActor",
    CELLD_TEST_DO_BINDINGS: "RPC=RpcActor",
  };
  const owner = await start({
    ...s3Environment(s3, "rpc-owner"),
    ...common,
    CELLD_TEST_DATA_DIR: dataA,
  });
  let ingress: Awaited<ReturnType<typeof start>> | undefined;
  try {
    assertEquals(((await (await fetch(`${owner.origin}/`)).json()) as Json).calls, 1);
    ingress = await start({
      ...s3Environment(s3, "rpc-ingress"),
      ...common,
      CELLD_TEST_DATA_DIR: dataB,
    });
    assertEquals(await (await fetch(`${ingress.origin}/`)).json(), {
      calls: 2,
      sum: 42,
      bytes: [1, 2, 3, 255],
      answer: 42,
    });
    assertEquals((await internalJson(ingress.origin, "/state")).body.occupied, 0);
    assertEquals((await internalJson(owner.origin, "/state")).body.occupied, 1);
  } finally {
    if (ingress) await stop(ingress.child, ingress.origin);
    await stop(owner.child, owner.origin);
    await s3.server.shutdown();
    await Deno.remove(dataA, { recursive: true });
    await Deno.remove(dataB, { recursive: true });
  }
});

Deno.test("celld rejects unsigned internal Durable Object calls", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-peer-auth-" });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DO_BINDINGS: "COUNTER=Counter",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    const denied = await fetch(`${internal(origin)}/__do/Counter:unsigned`, {
      method: "POST",
      body: JSON.stringify({ url: "http://cell/", method: "GET" }),
    });
    assertEquals(denied.status, 401);
    assertEquals(denied.headers.get("x-cells-peer-version"), "2");
    assertEquals((await internalJson(origin, "/state")).body.occupied, 0);
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld authenticates a cross-node Durable Object dispatch", async () => {
  const s3 = new S3Fixture();
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataA = await Deno.makeTempDir({ prefix: "celld-peer-a-" });
  const dataB = await Deno.makeTempDir({ prefix: "celld-peer-b-" });
  const common = {
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DO_BINDINGS: "COUNTER=Counter",
  };
  const a = await start({
    ...s3Environment(s3, "node-a"),
    ...common,
    CELLD_TEST_DATA_DIR: dataA,
  });
  let b: Awaited<ReturnType<typeof start>> | undefined;
  try {
    assertEquals(await (await fetch(`${a.origin}/counter?name=shared`)).text(), "1");
    b = await start({
      ...s3Environment(s3, "node-b"),
      ...common,
      CELLD_TEST_DATA_DIR: dataB,
    });
    assertEquals(await (await fetch(`${b.origin}/counter?name=shared`)).text(), "2");
  } finally {
    if (b) await stop(b.child, b.origin);
    await stop(a.child, a.origin);
    await s3.server.shutdown();
    await Deno.remove(dataA, { recursive: true });
    await Deno.remove(dataB, { recursive: true });
  }
});

Deno.test("celld cancels an owner request when its forwarding peer disconnects", async () => {
  const s3 = new S3Fixture();
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataA = await Deno.makeTempDir({ prefix: "celld-peer-cancel-owner-" });
  const dataB = await Deno.makeTempDir({ prefix: "celld-peer-cancel-ingress-" });
  const common = {
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DO_BINDINGS: "COUNTER=Counter",
  };
  const owner = await start({
    ...s3Environment(s3, "peer-cancel-owner"),
    ...common,
    CELLD_TEST_DATA_DIR: dataA,
  });
  let ingress: Awaited<ReturnType<typeof start>> | undefined;
  let client: Deno.TcpConn | undefined;
  const slowStarted = Promise.withResolvers<void>();
  const notify = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    () => {
      slowStarted.resolve();
      return new Response("ok");
    },
  );
  try {
    assertEquals(await (await fetch(`${owner.origin}/counter?name=slow`)).text(), "1");
    const resident = (await internalJson(owner.origin, "/state")).body.residents[0];
    assert(typeof resident === "string");
    ingress = await start({
      ...s3Environment(s3, "peer-cancel-ingress"),
      ...common,
      CELLD_TEST_DATA_DIR: dataB,
    });

    const notifyAddress = notify.addr as Deno.NetAddr;
    const notifyUrl = `http://${notifyAddress.hostname}:${notifyAddress.port}/started`;
    const requestUrl = new URL(
      `/counter?name=slow&wait=5000&notify=${encodeURIComponent(notifyUrl)}`,
      ingress.origin,
    );
    client = await Deno.connect({
      hostname: requestUrl.hostname,
      port: Number(requestUrl.port),
    });
    const request = new TextEncoder().encode(
      `GET ${requestUrl.pathname}${requestUrl.search} HTTP/1.1\r\n` +
        `Host: ${requestUrl.host}\r\nConnection: close\r\n\r\n`,
    );
    let written = 0;
    while (written < request.length) {
      written += await client.write(request.subarray(written));
    }
    await Promise.race([
      slowStarted.promise,
      new Promise((_, reject) =>
        setTimeout(() => reject(new Error("the slow owner request did not start")), 5_000)
      ),
    ]);
    const ownerBeforeEviction = (await internalJson(owner.origin, "/state")).body;
    const ingressBeforeEviction = (await internalJson(ingress.origin, "/state")).body;
    assertEquals(
      ownerBeforeEviction.occupied,
      1,
      `the slow request ran on the wrong node: owner=${JSON.stringify(ownerBeforeEviction)} ` +
        `ingress=${JSON.stringify(ingressBeforeEviction)}`,
    );
    assertEquals(
      ingressBeforeEviction.occupied,
      0,
      `the forwarding node unexpectedly owns the slow cell: ${
        JSON.stringify(
          ingressBeforeEviction,
        )
      }`,
    );
    client.close();
    client = undefined;
    await new Promise((resolve) => setTimeout(resolve, 200));
    const eviction = await fetch(`${internal(owner.origin)}/evict/${resident}`);
    assert(eviction.ok);
    const releaseDeadline = Date.now() + 2_000;
    let state = (await internalJson(owner.origin, "/state")).body;
    while (state.occupied !== 0 && Date.now() < releaseDeadline) {
      await new Promise((resolve) => setTimeout(resolve, 20));
      state = (await internalJson(owner.origin, "/state")).body;
    }
    assertEquals(
      state.occupied,
      0,
      `the owner kept a disconnected peer request active: ${JSON.stringify(state)}`,
    );
  } finally {
    try {
      client?.close();
    } catch {
      // The test already closed the client connection.
    }
    if (ingress) {
      try {
        ingress.child.kill("SIGKILL");
      } catch {
        // The forwarding node already exited.
      }
      await ingress.child.status;
    }
    try {
      owner.child.kill("SIGKILL");
    } catch {
      // The owner already exited.
    }
    await owner.child.status;
    await notify.shutdown();
    await s3.server.shutdown();
    await Deno.remove(dataA, { recursive: true });
    await Deno.remove(dataB, { recursive: true });
  }
});

Deno.test("celld forwards a cross-node Durable Object stream without a pump task", async () => {
  const s3 = new S3Fixture();
  const scriptPath = decodeURIComponent(
    new URL("../lab/stream-probe/index.js", import.meta.url).pathname,
  );
  const dataA = await Deno.makeTempDir({ prefix: "celld-stream-peer-a-" });
  const dataB = await Deno.makeTempDir({ prefix: "celld-stream-peer-b-" });
  const common = {
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Streamer",
    CELLD_TEST_DO_BINDINGS: "STREAMER=Streamer",
  };
  const a = await start({
    ...s3Environment(s3, "node-a"),
    ...common,
    CELLD_TEST_DATA_DIR: dataA,
  });
  let b: Awaited<ReturnType<typeof start>> | undefined;
  try {
    await (await fetch(`${a.origin}/?n=shared&chunks=1&delay=0&size=1`)).text();
    b = await start({
      ...s3Environment(s3, "node-b"),
      ...common,
      CELLD_TEST_DATA_DIR: dataB,
    });
    const streamed = await fetch(`${b.origin}/?n=shared&chunks=4&delay=5&size=2`);
    assertEquals(streamed.headers.get("x-writes"), "2");
    assertEquals(await streamed.text(), "0:xx\n1:xx\n2:xx\n3:xx\n");
  } finally {
    if (b) await stop(b.child, b.origin);
    await stop(a.child, a.origin);
    await s3.server.shutdown();
    await Deno.remove(dataA, { recursive: true });
    await Deno.remove(dataB, { recursive: true });
  }
});

Deno.test("celld redispatches an authenticated stale-owner response once", async () => {
  const s3 = new S3Fixture();
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const common = {
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DO_BINDINGS: "COUNTER=Counter",
  };
  const seedData = await Deno.makeTempDir({ prefix: "celld-route-seed-" });
  const targetData = await Deno.makeTempDir({ prefix: "celld-route-target-" });
  const ingressData = await Deno.makeTempDir({ prefix: "celld-route-ingress-" });
  const seeder = await start({
    ...s3Environment(s3, "node-seed"),
    ...common,
    CELLD_TEST_DATA_DIR: seedData,
  });
  await fetch(`${seeder.origin}/counter?name=moved`);
  const ownerKey = [...s3.objects.keys()].find((key) =>
    key.startsWith("cells/") && key.endsWith("/own.json")
  );
  assert(ownerKey);
  const scope = ownerKey.slice("cells/".length, -"/own.json".length);
  await stop(seeder.child, seeder.origin);

  const target = await start({
    ...s3Environment(s3, "node-new"),
    ...common,
    CELLD_TEST_DATA_DIR: targetData,
  });
  const staleReached = Promise.withResolvers<void>();
  const releaseStale = Promise.withResolvers<void>();
  let staleCalls = 0;
  const staleServer = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    async () => {
      staleCalls++;
      staleReached.resolve();
      await releaseStale.promise;
      return new Response("stale route", {
        status: 409,
        headers: {
          "x-cells-peer-version": "2",
          "x-cells-route-error": "stale-owner",
        },
      });
    },
  );
  const staleAddress = staleServer.addr as Deno.NetAddr;
  s3.seed(ownerKey, { node: "node-old", epoch: 10 });
  s3.seed("nodes/node-old.json", {
    node: "node-old",
    addr: `${staleAddress.hostname}:${staleAddress.port}`,
    expires_ms: Date.now() + 60_000,
    peer_protocol: 2,
  });

  const ingress = await start({
    ...s3Environment(s3, "node-ingress"),
    ...common,
    CELLD_TEST_DATA_DIR: ingressData,
  });
  try {
    const pending = fetch(`${ingress.origin}/counter?name=moved`);
    await Promise.race([
      staleReached.promise,
      new Promise((_, reject) =>
        setTimeout(() => reject(new Error("stale peer was not reached")), 5_000)
      ),
    ]);
    s3.seed(ownerKey, { node: "node-new", epoch: 11 });
    releaseStale.resolve();
    assertEquals(await (await pending).text(), "1");
    assertEquals(staleCalls, 1);
    assertEquals(s3.read(ownerKey), { node: "node-new", epoch: 12 });
    assert(scope.length > 0);
  } finally {
    releaseStale.resolve();
    await stop(ingress.child, ingress.origin);
    await stop(target.child, target.origin);
    await staleServer.shutdown();
    await s3.server.shutdown();
    await Deno.remove(seedData, { recursive: true });
    await Deno.remove(targetData, { recursive: true });
    await Deno.remove(ingressData, { recursive: true });
  }
});

Deno.test("celld never redispatches a truncated peer response", async () => {
  const s3 = new S3Fixture();
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const common = {
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DO_BINDINGS: "COUNTER=Counter",
  };
  const seedData = await Deno.makeTempDir({ prefix: "celld-truncated-seed-" });
  const ingressData = await Deno.makeTempDir({ prefix: "celld-truncated-ingress-" });
  const seeder = await start({
    ...s3Environment(s3, "node-seed"),
    ...common,
    CELLD_TEST_DATA_DIR: seedData,
  });
  await fetch(`${seeder.origin}/counter?name=truncated`);
  const ownerKey = [...s3.objects.keys()].find((key) =>
    key.startsWith("cells/") && key.endsWith("/own.json")
  );
  assert(ownerKey);
  await stop(seeder.child, seeder.origin);

  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  let peerCalls = 0;
  const serving = (async () => {
    try {
      for await (const connection of listener) {
        peerCalls++;
        const buffer = new Uint8Array(64 * 1024);
        await connection.read(buffer);
        await connection.write(new TextEncoder().encode(
          "HTTP/1.1 200 OK\r\n" +
            "x-cells-peer-version: 2\r\n" +
            "content-length: 20\r\n" +
            "connection: close\r\n\r\nshort",
        ));
        connection.close();
      }
    } catch (error) {
      if (!(error instanceof Deno.errors.BadResource)) throw error;
    }
  })();
  const peerAddress = listener.addr as Deno.NetAddr;
  s3.seed(ownerKey, { node: "node-truncated", epoch: 10 });
  s3.seed("nodes/node-truncated.json", {
    node: "node-truncated",
    addr: `${peerAddress.hostname}:${peerAddress.port}`,
    expires_ms: Date.now() + 60_000,
    peer_protocol: 2,
  });
  const ingress = await start({
    ...s3Environment(s3, "node-ingress"),
    ...common,
    CELLD_TEST_DATA_DIR: ingressData,
  });
  try {
    // Every proxied body streams through, so the 200 head is out before the
    // truncation is known and the failure surfaces as a body read that
    // rejects — never as a clean, complete body. A buffered 500 was tried
    // and rejected: it materializes every proxied response on the ingress
    // to improve only this corner, and aborting mid-body is how any
    // streaming proxy reports an upstream truncation.
    const failed = await fetch(`${ingress.origin}/counter?name=truncated`);
    assertEquals(failed.status, 200);
    await assertRejects(() => failed.text());
    // The point of the test: the owner already ran the request, so a
    // truncated read is ambiguous and must never be sent to a second node.
    await new Promise((resolve) => setTimeout(resolve, 100));
    assertEquals(peerCalls, 1);
  } finally {
    await stop(ingress.child, ingress.origin);
    listener.close();
    await serving;
    await s3.server.shutdown();
    await Deno.remove(seedData, { recursive: true });
    await Deno.remove(ingressData, { recursive: true });
  }
});

Deno.test("celld releases residency when cell storage cannot open", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld-cell-start-failure-" });
  await Deno.mkdir(`${dataDir}/Counter:broken/ltx/e1/db.sqlite`, { recursive: true });
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Counter",
    CELLD_TEST_DATA_DIR: dataDir,
  });
  try {
    const failed = await internalJson(origin, "/do/broken");
    assertEquals(failed.response.status, 503);
    assertEquals(failed.body, { error: "RuntimeFailed" });
    assertEquals(await strictState(origin), {
      ownership: "memory",
      occupied: 0,
      quiescing: 0,
      evicting: 0,
      releasing: 0,
      adopting: 0,
      restoring: 0,
      handed_off: 0,
      handoff_failed: 0,
      shedding: null,
      residents: [],
      published: [],
      publishes: 0,
      stops: 0,
    });
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld publishes before routing and cleanup releases residency", async () => {
  const { child, origin } = await start();
  try {
    const first = await internalJson(origin, "/cell/a");
    assert(first.response.ok);
    assertEquals(first.body, { route: "local", cell: "a" });

    assertEquals(await settledState(origin), {
      ownership: "memory",
      occupied: 1,
      quiescing: 0,
      evicting: 0,
      releasing: 0,
      adopting: 0,
      restoring: 0,
      handed_off: 0,
      handoff_failed: 0,
      shedding: null,
      residents: ["a"],
      published: ["a"],
      publishes: 1,
      stops: 0,
    });

    const warm = await internalJson(origin, "/cell/a");
    assert(warm.response.ok);
    assertEquals((await internalJson(origin, "/state")).body.publishes, 1);

    assert((await fetch(`${internal(origin)}/evict/a`)).ok);
    assertEquals(await settledState(origin), {
      ownership: "memory",
      occupied: 0,
      quiescing: 0,
      evicting: 0,
      releasing: 0,
      adopting: 0,
      restoring: 0,
      handed_off: 0,
      handoff_failed: 0,
      shedding: null,
      residents: [],
      published: [],
      publishes: 1,
      stops: 1,
    });

    const second = await internalJson(origin, "/cell/b");
    assert(second.response.ok);
    assertEquals(second.body, { route: "local", cell: "b" });
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld publish failure never leaks a resident route and retries cleanly", async () => {
  const { child, origin } = await start({ CELLD_TEST_FAIL_PUBLISH_ONCE: "1" });
  try {
    const failed = await internalJson(origin, "/cell/x");
    assertEquals(failed.response.status, 503);
    assertEquals(failed.body, { error: "PublishFailed" });
    assertEquals(await strictState(origin), {
      ownership: "memory",
      occupied: 0,
      quiescing: 0,
      evicting: 0,
      releasing: 0,
      adopting: 0,
      restoring: 0,
      handed_off: 0,
      handoff_failed: 0,
      shedding: null,
      residents: [],
      published: [],
      publishes: 1,
      stops: 1,
    });

    const retried = await internalJson(origin, "/cell/x");
    assert(retried.response.ok);
    assertEquals(retried.body, { route: "local", cell: "x" });
    assertEquals(await strictState(origin), {
      ownership: "memory",
      occupied: 1,
      quiescing: 0,
      evicting: 0,
      releasing: 0,
      adopting: 0,
      restoring: 0,
      handed_off: 0,
      handoff_failed: 0,
      shedding: null,
      residents: ["x"],
      published: ["x"],
      publishes: 2,
      stops: 1,
    });
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld drives conditional ownership through the real S3 adapter", async () => {
  const s3 = new S3Fixture();
  const { child, origin } = await start(s3Environment(s3, "node-a"));
  try {
    const activated = await internalJson(origin, "/cell/new-cell");
    assertEquals(activated.response.status, 200);
    assertEquals(s3.read("cells/new-cell/own.json"), { node: "node-a", epoch: 1 });
    assertEquals(
      s3.preconditions.filter((entry) => entry.key === "cells/new-cell/own.json"),
      [{
        key: "cells/new-cell/own.json",
        ifMatch: null,
        ifNoneMatch: "*",
      }],
    );
    assertEquals((await internalJson(origin, "/state")).body.ownership, "s3");
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
  }
});

Deno.test("celld reconciles a self-node lease create that committed before error", async () => {
  const s3 = new S3Fixture();
  s3.failAfterCommitKey = "nodes/node-a.json";
  const { child, origin } = await start(s3Environment(s3, "node-a"));
  try {
    assertEquals((await internalJson(origin, "/state")).body.ownership, "s3");
    const lease = s3.read("nodes/node-a.json");
    const { load, probe_public_key: probePublicKey, ...leaseFields } = lease;
    assertEquals(leaseFields, {
      node: "node-a",
      expires_ms: lease.expires_ms,
      addr: lease.addr,
      peer_protocol: 2,
      paced_handoff: true,
      ownership_index_generation: probePublicKey,
    });
    assert(
      typeof probePublicKey === "string" && /^[0-9a-f]{64}$/.test(probePublicKey),
      "the authoritative lease must publish a valid diagnostic probe key",
    );
    assert(typeof (load as Record<string, unknown>).sampled_ms === "number");
    assertEquals(
      s3.requests.filter((request) =>
        request.method === "GET" && request.key === "nodes/node-a.json"
      ).length,
      2,
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
  }
});

Deno.test("celld routes a live S3 owner and conditionally takes over an expired one", async () => {
  const s3 = new S3Fixture();
  const liveLeaseExpiresMs = Date.now() + 2_000;
  s3.seed("cells/live-cell/own.json", { node: "node-b", epoch: 7 });
  s3.seed("cells/stale-cell/own.json", { node: "node-b", epoch: 11 });
  s3.seed("nodes/node-b.json", {
    node: "node-b",
    addr: "10.0.0.2:8787",
    expires_ms: liveLeaseExpiresMs,
    peer_protocol: 2,
  });
  const staleEtag = s3.objects.get("cells/stale-cell/own.json")!.etag;
  const { child, origin } = await start(s3Environment(s3, "node-a"));
  try {
    const live = await internalJson(origin, "/cell/live-cell");
    assertEquals(live.response.status, 307);
    assertEquals(live.body, {
      route: "remote",
      node: "node-b",
      addr: "10.0.0.2:8787",
      epoch: 7,
      peer_protocol: 2,
    });

    s3.seed("nodes/node-b.json", {
      node: "node-b",
      addr: "10.0.0.2:8787",
      expires_ms: Date.now() - 1,
      peer_protocol: 2,
    });
    // Node leases are shared routing authority for every cell owned by that
    // node. The deterministic core may reuse the live record above until its
    // observed expiry, but never beyond it; replacing the backing object does
    // not retroactively invalidate an already-read lease.
    await new Promise((resolve) =>
      setTimeout(resolve, Math.max(0, liveLeaseExpiresMs - Date.now() + 25))
    );
    const stale = await internalJson(origin, "/cell/stale-cell");
    assertEquals(stale.response.status, 200);
    assertEquals(s3.read("cells/stale-cell/own.json"), { node: "node-a", epoch: 12 });
    assertEquals(
      s3.preconditions.find((entry) => entry.key === "cells/stale-cell/own.json")?.ifMatch,
      staleEtag,
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
  }
});

Deno.test("celld reconciles an S3 CAS whose error arrives after commit", async () => {
  const s3 = new S3Fixture();
  s3.failAfterCommitKey = "cells/ambiguous/own.json";
  const { child, origin } = await start(s3Environment(s3, "node-a"));
  try {
    const activated = await internalJson(origin, "/cell/ambiguous");
    assertEquals(activated.response.status, 200);
    assertEquals(activated.body, { route: "local", cell: "ambiguous" });
    assertEquals(s3.read("cells/ambiguous/own.json"), { node: "node-a", epoch: 1 });
    assertEquals(
      s3.requests.filter((request) =>
        request.method === "GET" && request.key === "cells/ambiguous/own.json"
      ).length,
      2,
    );
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
  }
});

Deno.test("celld processes another request while an ownership effect is in flight", async () => {
  const s3 = new S3Fixture();
  s3.delayedGet = { key: "cells/slow/own.json", milliseconds: 750 };
  const { child, origin } = await start({
    ...s3Environment(s3, "node-a"),
    CELLD_MAX_RESIDENT_CELLS: "2",
  });
  try {
    const slow = internalJson(origin, "/cell/slow");
    while (
      !s3.requests.some((request) =>
        request.method === "GET" && request.key === "cells/slow/own.json"
      )
    ) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    const fast = await Promise.race([
      internalJson(origin, "/cell/fast"),
      new Promise<never>((_, reject) =>
        setTimeout(() => reject(new Error("fast request blocked behind slow S3 GET")), 400)
      ),
    ]);
    assertEquals(fast.response.status, 200);
    assertEquals(fast.body, { route: "local", cell: "fast" });
    assertEquals((await slow).response.status, 200);
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
  }
});

Deno.test("celld self-fences while an S3 lease renewal remains hung", async () => {
  const s3 = new S3Fixture();
  const { child, origin } = await start({
    ...s3Environment(s3, "node-a"),
    CELLD_TTL_MS: "300",
    RUST_LOG: "celld=info",
  });
  let exited = false;
  try {
    const activated = await internalJson(origin, "/cell/fenced-cell");
    assertEquals(activated.response.status, 200);
    const renewalDeadline = Date.now() + 1_000;
    while (
      s3.requests.filter((request) =>
          request.method === "PUT" && request.key === "nodes/node-a.json"
        ).length < 2 && Date.now() < renewalDeadline
    ) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    assert(
      s3.requests.filter((request) =>
        request.method === "PUT" && request.key === "nodes/node-a.json"
      ).length >= 2,
      "one renewal must land before the stalled attempt",
    );
    s3.stallNodeLeaseWrites = true;
    const stalledAt = Date.now();

    const status = await Promise.race([
      child.status,
      new Promise<never>((_, reject) =>
        setTimeout(() => reject(new Error("celld did not self-fence")), 2_000)
      ),
    ]);
    exited = true;
    assertEquals(status.code, 3);
    assert(Date.now() - stalledAt < 1_500);
    assert(
      s3.requests.filter((request) =>
        request.method === "PUT" && request.key === "nodes/node-a.json"
      ).length >= 2,
    );
    const logs = await childStdout.get(child) ?? "";
    const renewal = logs.split("\n").find((line) =>
      line.includes('event="node_lease_attempt"') &&
      line.includes('attempt="renew"') &&
      line.includes('outcome="applied"')
    );
    assert(renewal, `a successful renewal must report its headroom:\n${logs}`);
    for (
      const field of [
        "elapsed_ms",
        "prior_authority_headroom_ms",
        "candidate_headroom_ms",
      ]
    ) {
      assert(
        new RegExp(`\\b${field}=\\d+`).test(renewal),
        `the renewal event must include ${field}: ${renewal}`,
      );
    }
  } finally {
    if (!exited) child.kill("SIGKILL");
    s3.releaseStalledNodeLeaseWrites();
    await s3.server.shutdown();
  }
});

// A cron cell has no client to wake it, so celld makes the first call itself
// after a deployment loads. Without that the schedule would sit unarmed until
// something happened to address the cell, which for a cron is never.
Deno.test("celld arms a cron schedule with no request, and creates no cell without one", async () => {
  const script = decodeURIComponent(
    new URL("../fixtures/cron/index.js", import.meta.url).pathname,
  );
  const armedData = await Deno.makeTempDir({ prefix: "celld-cron-armed-" });
  const bareData = await Deno.makeTempDir({ prefix: "celld-cron-bare-" });
  const armed = await start({
    CELLD_TEST_SCRIPT_PATH: script,
    CELLD_TEST_CRONS: "*/5 * * * *",
    CELLD_TEST_DATA_DIR: armedData,
    CELLD_ALARM_RESIDENT_MS: "600000",
  });
  try {
    const deadline = Date.now() + 10_000;
    let residents: string[] = [];
    while (Date.now() < deadline) {
      residents = (await internalJson(armed.origin, "/state")).body.residents;
      if (residents.includes(".cron:celld-local")) break;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    // The reserved class is punctuated because `.` cannot start a JavaScript
    // identifier, so no exported class can ever collide with it.
    assert(
      residents.includes(".cron:celld-local"),
      `cron cell was never armed; residents: ${JSON.stringify(residents)}`,
    );
  } finally {
    await stop(armed.child, armed.origin);
  }

  // The same worker with no `triggers.crons` must not mint the cell at all.
  const bare = await start({
    CELLD_TEST_SCRIPT_PATH: script,
    CELLD_TEST_DATA_DIR: bareData,
  });
  try {
    await new Promise((resolve) => setTimeout(resolve, 1_500));
    const residents: string[] = (await internalJson(bare.origin, "/state")).body.residents;
    assertEquals(residents.filter((cell) => cell.startsWith(".cron")), []);
  } finally {
    await stop(bare.child, bare.origin);
    await Deno.remove(armedData, { recursive: true });
    await Deno.remove(bareData, { recursive: true });
  }
});

// The load-bearing claim of the whole feature: a cron fires once per fleet,
// not once per node. Nothing new enforces it. Both nodes try to arm the same
// reserved cell, one wins the ownership CAS, and the loser routes to the
// winner -- the same arbiter that already makes an alarm fire once.
//
// This test costs up to a minute of wall clock because a cron's resolution is
// one minute and there is no way to observe a real occurrence sooner.
Deno.test("a cron fires once per fleet, not once per node", async () => {
  const s3 = new S3Fixture();
  const project = decodeURIComponent(new URL("../fixtures/cron", import.meta.url).pathname);
  const firstData = await Deno.makeTempDir({ prefix: "celld-cron-fleet-a-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-cron-fleet-b-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "null",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  // Start close enough to a minute boundary that one occurrence lands while
  // both nodes are up, without waiting out a whole extra period.
  const lead = 12_000;
  let target = Math.ceil(Date.now() / 60_000) * 60_000;
  if (target - Date.now() < lead) target += 60_000;
  await new Promise((resolve) => setTimeout(resolve, target - Date.now() - lead));

  const first = await start({
    ...credentials,
    CELLD_NODE: "node-a",
    CELLD_TEST_DATA_DIR: firstData,
    CELLD_ALARM_RESIDENT_MS: "600000",
  }, args);
  const second = await start({
    ...credentials,
    CELLD_NODE: "node-b",
    CELLD_TEST_DATA_DIR: secondData,
    CELLD_ALARM_RESIDENT_MS: "600000",
  }, args);
  try {
    await new Promise((resolve) => setTimeout(resolve, target - Date.now() + 3_000));
    // A committed cron alarm is mirrored into the wake index like any other,
    // so a node that dies between occurrences leaves the schedule
    // discoverable rather than lost. The cron cell needs no separate recovery
    // path because it never had a separate arming path.
    const wakeWrites = s3.requests.filter(({ method, key }) =>
      method === "PUT" && key.startsWith("wake/") && key.endsWith("/.cron:cron")
    );
    assert(
      wakeWrites.length > 0,
      "the cron cell's alarm left no wake entry in the bucket",
    );
  } finally {
    await stop(first.child, first.origin);
    await stop(second.child, second.origin);
  }
  const ticks = (log: string) =>
    log.split("\n").filter((line) => line.includes("CRON TICK")).map((line) =>
      line.slice(line.indexOf("CRON TICK"))
    );
  const firstTicks = ticks(await childStdout.get(first.child) ?? "");
  const secondTicks = ticks(await childStdout.get(second.child) ?? "");
  try {
    assertEquals(
      firstTicks.length + secondTicks.length,
      1,
      `expected one tick across the fleet, got ${JSON.stringify([firstTicks, secondTicks])}`,
    );
    // The controller carries the expression the developer wrote and the
    // occurrence it belongs to, not the moment the handler happened to run.
    assertEquals([...firstTicks, ...secondTicks][0], `CRON TICK * * * * * ${target}`);
  } finally {
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

// A retry deadline is a backoff instant and not an occurrence, so a cell that
// reads what to run out of the deadline it woke on gets both halves wrong: it
// repeats the expressions that already succeeded, and it tells the handler the
// backoff instant is its `scheduledTime`. Once the backoff crosses the minute
// the same read matches nothing at all and the failed tick disappears with no
// log line. What the cell owes therefore comes from the failure, not the wake.
//
// This test costs up to two minutes of wall clock: a cron's resolution is one
// minute, so a real occurrence cannot be observed sooner, and two expressions
// only overlap on an even one.
Deno.test("a retried cron repeats the expression that failed, for the occurrence it failed", async () => {
  const script = decodeURIComponent(
    new URL("../fixtures/cron/retry.js", import.meta.url).pathname,
  );
  const data = await Deno.makeTempDir({ prefix: "celld-cron-retry-" });
  const node = await start({
    CELLD_TEST_SCRIPT_PATH: script,
    CELLD_TEST_CRONS: "* * * * *;*/2 * * * *",
    CELLD_TEST_DATA_DIR: data,
    CELLD_ALARM_RESIDENT_MS: "600000",
  });
  // The occurrence to watch is chosen after the node is up, not before it
  // starts: both expressions only share an even minute, and a startup that
  // overran a fixed lead would hand the test an odd one and a schedule that
  // never fails.
  //
  // The node can be ready more than a minute before that occurrence, and
  // `* * * * *` then fires on the odd minute in between. Those runs are
  // correct, so the assertion reads the target occurrence and holds the rest
  // to a shape instead of demanding the node start inside a phase it cannot
  // control.
  let target = Math.ceil(Date.now() / 120_000) * 120_000;
  if (target - Date.now() < 5_000) target += 120_000;
  try {
    // The occurrence, then the 4s backoff `alarm::alarm_retry` gives the first
    // failure, and slack for both.
    await new Promise((resolve) => setTimeout(resolve, target - Date.now() + 10_000));
  } finally {
    await stop(node.child, node.origin);
  }
  const logged = (await childStdout.get(node.child) ?? "").split("\n")
    .filter((line) => line.includes("CRON ATTEMPT"))
    .map((line) => line.slice(line.indexOf("CRON ATTEMPT")));
  // The trailing space matters: without it a target of 1787128920000 also
  // claims a line stamped 21787128920000.
  const attempts = logged.filter((line) => line.endsWith(` ${target}`));
  const earlier = logged.filter((line) => !line.endsWith(` ${target}`));
  try {
    // Both expressions run for the shared occurrence, and only the one that
    // threw runs again. Every line carries the occurrence, so a retry that
    // reported its own deadline instead would leave two lines here rather
    // than three, and a retry that repeated the expression that already
    // succeeded would leave four.
    assertEquals(attempts, [
      `CRON ATTEMPT * * * * * ${target}`,
      `CRON ATTEMPT */2 * * * * ${target}`,
      `CRON ATTEMPT */2 * * * * ${target}`,
    ]);
    // An earlier occurrence is legitimate, a backoff instant is not. Each
    // remaining line must still name a whole minute before the target, and
    // `*/2` can only name an even one, so a deadline reported as a
    // `scheduledTime` fails here too rather than passing unread.
    for (const line of earlier) {
      const found = /^CRON ATTEMPT (\* \* \* \* \*|\*\/2 \* \* \* \*) (\d+)$/.exec(line);
      assert(found, `unreadable cron attempt: ${line}`);
      const occurrence = Number(found[2]);
      assert(
        occurrence < target && occurrence % 60_000 === 0,
        `an attempt before the target must name a whole earlier minute: ${line}`,
      );
      assert(
        found[1] === "* * * * *" || occurrence % 120_000 === 0,
        `*/2 * * * * can only run on an even minute: ${line}`,
      );
    }
  } finally {
    await Deno.remove(data, { recursive: true });
  }
});

// `alarm_retry`'s ceiling of six counts failures within one occurrence, so a
// failing cron backs off inside its minute and starts again at the next one. A
// count that carried across occurrences would make the ceiling a budget for the
// whole schedule instead: one bad minute spends it, and every occurrence after
// that gets its single attempt and no retry, in silence, until a handler
// succeeds. The occurrence itself always fires, which is why nothing else in
// this suite notices.
//
// This test costs about two and a half minutes of wall clock: it needs two
// whole occurrences of a one-minute schedule and the backoff that follows the
// second. It runs in `full-tests.yml` with the rest of this file, and not in
// the per-push gate.
Deno.test("a failing cron gets its retries back at the next occurrence", async () => {
  const script = decodeURIComponent(
    new URL("../fixtures/cron/always-fails.js", import.meta.url).pathname,
  );
  const data = await Deno.makeTempDir({ prefix: "celld-cron-budget-" });
  const node = await start({
    CELLD_TEST_SCRIPT_PATH: script,
    CELLD_TEST_CRONS: "* * * * *",
    CELLD_TEST_DATA_DIR: data,
    CELLD_ALARM_RESIDENT_MS: "600000",
  });
  try {
    // Two occurrences, and long enough past the second for the 4s backoff that
    // only a reset count can produce.
    const second = Math.ceil(Date.now() / 60_000) * 60_000 + 60_000;
    await new Promise((resolve) => setTimeout(resolve, second - Date.now() + 20_000));
  } finally {
    await stop(node.child, node.origin);
  }
  const byOccurrence = new Map<string, number>();
  for (const line of (await childStdout.get(node.child) ?? "").split("\n")) {
    const found = line.match(/CRON FAILING (\d+)/);
    if (found) byOccurrence.set(found[1], (byOccurrence.get(found[1]) ?? 0) + 1);
  }
  try {
    const occurrences = [...byOccurrence.entries()];
    assert(
      occurrences.length >= 2,
      `expected two occurrences, got ${JSON.stringify(occurrences)}`,
    );
    // The first occurrence spends most of the ceiling. What matters is the
    // second: a carried count leaves it with exactly one attempt and no retry.
    const [, attempts] = occurrences[1];
    assert(
      attempts >= 2,
      `the second occurrence got ${attempts} attempt(s) and so never retried; ` +
        `all occurrences: ${JSON.stringify(occurrences)}`,
    );
  } finally {
    await Deno.remove(data, { recursive: true });
  }
});

Deno.test("celld serves the D1 binding over a cell's SQLite", async () => {
  // A D1 database is a cell of the runtime-supplied __D1Database class. The
  // worker here is stateless, so every call crosses into that cell's own
  // isolate and back through the structured-clone RPC transport.
  //
  // Remove the D1_CLASS skip in js.rs's do_classes registration loop and every
  // case below fails with "no DO class __D1Database": the loader reads the
  // class off the module namespace, finds undefined because it is not a worker
  // export, and overwrites the harness's own registration.
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/d1.js", import.meta.url).pathname,
  );
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_D1_BINDINGS: "DB=testdb",
  });
  const json = async (path: string) => {
    const response = await fetch(`${origin}${path}`);
    const body = await response.text();
    assertEquals(response.status, 200, `${path} failed: ${body}`);
    return JSON.parse(body);
  };
  try {
    // exec() runs multiple statements and reports how many.
    assertEquals(await json("/exec"), { count: 2 });

    // run() reports last_row_id and changes, which are read from SQLite
    // itself rather than inferred from the cursor.
    assertEquals(await json("/insert?name=ada&score=10"), {
      success: true,
      last_row_id: 1,
      changes: 1,
      changed_db: true,
      rows_written: 1,
    });
    assertEquals(await json("/insert?name=grace&score=20"), {
      success: true,
      last_row_id: 2,
      changes: 1,
      changed_db: true,
      rows_written: 1,
    });

    assertEquals(await json("/all"), {
      success: true,
      results: [{ name: "grace", score: 20 }, { name: "ada", score: 10 }],
      served_by_primary: true,
    });

    // first() shapes a row, first(column) reads one value, and a query with
    // no rows is null rather than undefined or a throw.
    assertEquals(await json("/first"), {
      row: { name: "grace", score: 20 },
      name: "grace",
      missing: null,
    });

    // raw() stays positional; columnNames prepends the header row.
    assertEquals(await json("/raw"), {
      rows: [["grace", 20], ["ada", 10]],
      withNames: [["name", "score"], ["grace", 20], ["ada", 10]],
    });

    // bind() returns a new statement. If it mutated the receiver instead,
    // the second read would repeat the first.
    assertEquals(await json("/bind-reuse"), { first: 10, second: 20 });

    // A BLOB survives the bind encoding and the isolate boundary.
    assertEquals(await json("/blob"), { bytes: [1, 2, 3] });

    // Applications match on the D1_ERROR prefix and read .cause. The message
    // is SQLite's own text with no internal step name in front of it: the
    // adapter rework (celld#29 review) made the engine report the failure
    // exactly as upstream D1 does, because applications match the text too.
    const failure = await json("/sql-error") as {
      message: string;
      hasCause: boolean;
    };
    assertEquals(
      failure.message,
      "D1_ERROR: no such table: does_not_exist",
    );
    assert(failure.hasCause, "a D1 error must carry its cause");

    assertEquals(await json("/batch"), {
      resultCount: 3,
      seenInsideTransaction: 2,
      failure: "D1_ERROR: UNIQUE constraint failed: batched.n",
      after: 2,
    });

    assertEquals(await json("/batch-rollback-conflict"), {
      failure: "D1_ERROR: UNIQUE constraint failed: rollback_batched.n",
      after: 0,
    });

    const session = await json("/session") as {
      before: null;
      value: number;
      bookmark: string;
      resumedBefore: string;
      resumedAfter: string;
      batch: number[];
    };
    assertEquals(session.before, null);
    assertEquals(session.value, 42);
    assert(session.bookmark.startsWith("celld:"));
    assertEquals(session.resumedBefore, session.bookmark);
    assertEquals(session.resumedAfter, session.resumedBefore);
    assertEquals(session.batch, [1, 2]);

    // What is not built must say so, rather than fail quietly or half-work.
    const unimplemented = await json("/unimplemented") as Record<string, string>;
    for (const method of ["dump"]) {
      assert(
        unimplemented[method].startsWith("D1_ERROR: ") &&
          unimplemented[method].includes(method),
        `${method}() must refuse loudly: ${unimplemented[method]}`,
      );
    }

    // Byte-shaped binds store BLOBs (celld#29 review, N1). Before the typed
    // boundary, a Uint8Array bind fell through the JSON round-trip to SQL
    // NULL: this call answered kind "null" and bytes [] for both rows.
    assertEquals(await json("/bind-bytes"), {
      stored: [
        { kind: "blob", bytes: [4, 5, 6] },
        { kind: "blob", bytes: [7, 8] },
      ],
    });

    // Unsupported binds throw D1_TYPE_ERROR at bind(), with upstream's exact
    // message shape and a cause (celld#29 review, N1); they used to bind NULL.
    const invalid = await json("/bind-invalid") as Record<
      string,
      { message: string; hasCause: boolean }
    >;
    assertEquals(
      invalid.object.message,
      "D1_TYPE_ERROR: Type 'object' not supported for value '[object Object]'",
    );
    assertEquals(
      invalid.undefined.message,
      "D1_TYPE_ERROR: Type 'undefined' not supported for value 'undefined'",
    );
    assert(
      invalid.function.message.startsWith(
        "D1_TYPE_ERROR: Type 'function' not supported",
      ),
      `a function bind must be a type error: ${invalid.function.message}`,
    );
    for (const attempt of Object.values(invalid)) {
      assert(attempt.hasCause, "a D1_TYPE_ERROR must carry its cause");
    }

    // changed_db is SQLite's statement-readonly answer, not a rows_written
    // inference: a DROP TABLE writes no rows and still changes the database
    // (celld#29 review, N6; upstream's own test pins DDL at changed_db true).
    assertEquals(await json("/ddl-meta"), {
      create: true,
      drop: true,
      drop_rows_written: 0,
      read: false,
    });

    // A result column named __proto__ survives shaping (celld#29 review, N8).
    assertEquals(await json("/proto-column"), { proto: 1, plain: 2 });

    // first() on an absent column is its own family with a cause (celld#29
    // review, N9), matching upstream's message exactly.
    assertEquals(await json("/missing-column"), {
      message: "D1_COLUMN_NOTFOUND: Column not found (absent)",
      hasCause: true,
    });

    // The row cap refuses the result, never the statement: every INSERT of
    // an over-cap INSERT ... RETURNING lands before the refusal (celld#29
    // review, M1). An adapter that stopped stepping at the cap loses the row
    // past it and answers n: 100000 here.
    const drained = await json("/returning-drain") as {
      message: string;
      n: number;
    };
    assert(
      drained.message.startsWith("D1_ERROR: query returned more than 100000"),
      `the row cap must fire as itself: ${drained.message}`,
    );
    assertEquals(drained.n, 100002, "a capped statement must still complete");

    // Wide rows hit the byte bound with its own message, and the binding
    // still serves the next query (celld#29 review, NA: bounded bytes as
    // well as rows).
    const byteCap = await json("/byte-cap") as { message: string; after: number };
    assert(
      byteCap.message.startsWith("D1_ERROR: query result exceeds"),
      `the byte cap must fire as itself: ${byteCap.message}`,
    );
    assertEquals(byteCap.after, 1);

    const blobByteCap = await json("/blob-byte-cap") as {
      message: string;
      splitMessage: string;
      after: number;
    };
    assert(
      blobByteCap.message.startsWith("D1_ERROR: query result exceeds"),
      `the BLOB byte cap must fire before expansion: ${blobByteCap.message}`,
    );
    assert(
      blobByteCap.splitMessage.startsWith("D1_ERROR: query result exceeds"),
      `the BLOB cap must include earlier columns: ${blobByteCap.splitMessage}`,
    );
    assertEquals(blobByteCap.after, 1);

    const escapedTextByteCap = await json("/escaped-text-byte-cap") as {
      message: string;
      after: number;
    };
    assert(
      escapedTextByteCap.message.startsWith("D1_ERROR: query result exceeds"),
      `the TEXT cap must include JSON escaping: ${escapedTextByteCap.message}`,
    );
    assertEquals(escapedTextByteCap.after, 1);

    const batchDurations = await json("/batch-durations") as {
      first: number;
      second: number;
    };
    assert(
      batchDurations.first > batchDurations.second,
      `batch durations must be per statement: ${JSON.stringify(batchDurations)}`,
    );

    assertEquals(await json("/meta-scan"), {
      total: 5050,
      rows_read: 100,
      served_by_region: "local",
    });

    // exec() without a trailing semicolon is valid, as upstream tests it
    // (celld#29 review, N5). The JS remainder parser used to refuse it.
    assertEquals(await json("/exec-no-semicolon"), { count: 1 });
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld cold-restores acknowledged D1 writes", async () => {
  // D1 inherits RPO=0 from the cell it is: the binding calls a Durable Object
  // RPC method, so an acknowledged write is already behind the output gate.
  // This test is what proves the inheritance is real rather than assumed, and
  // it also covers `celld deploy` accepting `d1_databases` end to end.
  const s3 = new S3Fixture();
  const project = decodeURIComponent(
    new URL("../lab/d1-durability", import.meta.url).pathname,
  );
  const firstData = await Deno.makeTempDir({ prefix: "celld-d1-durable-a-" });
  const secondData = await Deno.makeTempDir({ prefix: "celld-d1-durable-b-" });
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    AWS_MAX_ATTEMPTS: "1",
  };
  const args = ["--bucket", "s3://managed-test", "--endpoint", s3.origin(), "--region", "auto"];
  const deployed = await new Deno.Command(binary, {
    args: ["deploy", project, ...args],
    env: { ...Deno.env.toObject(), ...credentials },
    stdout: "null",
    stderr: "piped",
  }).output();
  assert(deployed.success, new TextDecoder().decode(deployed.stderr));

  const first = await start({
    ...credentials,
    CELLD_NODE: "d1-durable-a",
    CELLD_TEST_DATA_DIR: firstData,
    CELLD_MAX_COHOSTED: "0",
  }, args);
  // Issued concurrently: the database is one cell with one writer, so the
  // increments must serialize into exactly 1..WRITES with no duplicate and no
  // gap, however they interleave on the way in.
  const WRITES = 10;
  const counts = await Promise.all(
    Array.from({ length: WRITES }, async () => {
      const response = await fetch(`${first.origin}/`);
      assertEquals(response.status, 200);
      return ((await response.json()) as { count: number }).count;
    }),
  );
  assertEquals(
    [...counts].sort((a, b) => a - b),
    Array.from({ length: WRITES }, (_, i) => i + 1),
    `concurrent D1 writes did not serialize: ${JSON.stringify(counts)}`,
  );

  // Nothing evicted, nothing flushed: only the output gate can have made
  // these durable.
  first.child.kill("SIGKILL");
  await first.child.status;

  const lease = s3.read("nodes/d1-durable-a.json");
  s3.seed("nodes/d1-durable-a.json", { ...lease, expires_ms: Date.now() - 1 });

  const second = await start({
    ...credentials,
    CELLD_NODE: "d1-durable-b",
    CELLD_TEST_DATA_DIR: secondData,
    CELLD_MAX_COHOSTED: "0",
  }, args);
  try {
    const response = await fetch(`${second.origin}/`);
    assertEquals(response.status, 200);
    const body = (await response.json()) as { count: number };
    assertEquals(
      body.count,
      WRITES + 1,
      `cold restore answered count=${body.count}: ` +
        `${WRITES + 1 - body.count} acknowledged D1 write(s) never reached ` +
        "the bucket",
    );
  } finally {
    await stop(second.child, second.origin);
    await s3.server.shutdown();
    await Deno.remove(firstData, { recursive: true });
    await Deno.remove(secondData, { recursive: true });
  }
});

Deno.test("celld addresses D1 databases by name and isolates them", async () => {
  // CELLD_MAX_COHOSTED=0 forces every database into its own isolate, so these
  // calls take the cross-isolate RPC path rather than the same-isolate fast
  // path. Co-hosted, a broken structured-clone shape would go unnoticed.
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/d1.js", import.meta.url).pathname,
  );
  const { child, origin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_D1_BINDINGS: "DB=testdb,ALIAS=testdb,OTHER=other",
    CELLD_TEST_DO_CLASSES: "Probe",
    CELLD_TEST_DO_BINDINGS: "PROBE=Probe",
    CELLD_MAX_RESIDENT_CELLS: "8",
    CELLD_MAX_COHOSTED: "0",
  });
  const json = async (path: string) => {
    const response = await fetch(`${origin}${path}`);
    const body = await response.text();
    assertEquals(response.status, 200, `${path} failed: ${body}`);
    return JSON.parse(body);
  };
  try {
    // Two bindings naming one database_name are one cell. If the binding
    // addressed by env name instead, ALIAS would read an empty database.
    assertEquals(await json("/alias"), { throughAlias: "written-through-DB" });

    // A different database_name is a different cell with its own file.
    assertEquals(await json("/isolation"), { db: "DB", other: "OTHER" });

    // SQLite types survive the bind encoding and the structured clone, and a
    // bound boolean arrives as an integer because SQLite has no boolean.
    assertEquals(await json("/types"), {
      i: 42,
      r: 1.5,
      t: "text",
      n: null,
      b: 1,
    });

    // meta is populated for a read, not only for a write. The /types route
    // above wrote through this same cell, so last_row_id and changes at zero
    // prove a read reports zeroes rather than that write's leftovers.
    assertEquals(await json("/meta"), {
      rows_read: 1,
      changed_db: false,
      last_row_id: 0,
      changes: 0,
      durationIsNumber: true,
      sizeIsNumber: true,
      served_by: "celld",
    });

    // The result cap is a documented behavior, and it must not be reported as
    // an out-of-memory failure.
    const capped = await json("/too-many") as { message: string };
    assert(
      capped.message.startsWith("D1_ERROR: query returned more than 100000 rows"),
      `the row cap must fail as itself: ${capped.message}`,
    );

    // first() over the same over-cap result set keeps one row on the cell
    // side, so it must answer rather than trip the cap.
    assertEquals(await json("/first-large"), { x: 1 });

    // exec() failures carry their own family, as upstream: an application
    // that matches D1_EXEC_ERROR must see it here too (celld#29 review, N9).
    const execFailure = await json("/exec-error") as { message: string };
    assert(
      execFailure.message.startsWith("D1_EXEC_ERROR: "),
      `exec() must fail as a D1 exec error: ${execFailure.message}`,
    );

    // A Durable Object reaching D1 is a cell calling a cell. It must work,
    // and it must persist across calls like any other cell.
    assertEquals(await json("/from-do"), { n: 1 });
    assertEquals(await json("/from-do"), { n: 2 });
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld keeps a D1 database stable across a Worker rename", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/d1.js", import.meta.url).pathname,
  );
  const data = await Deno.makeTempDir({ prefix: "celld-d1-identity-" });
  const common = {
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_D1_BINDINGS: "DB=stable-database",
    CELLD_TEST_DATA_DIR: data,
  };
  const first = await start({ ...common, CELLD_TEST_SCRIPT_NAME: "before-rename" });
  try {
    const response = await fetch(`${first.origin}/identity-write`);
    assertEquals(response.status, 200, await response.text());
  } finally {
    await stop(first.child, first.origin);
  }

  const second = await start({ ...common, CELLD_TEST_SCRIPT_NAME: "after-rename" });
  try {
    const response = await fetch(`${second.origin}/identity-read`);
    const body = await response.text();
    assertEquals(response.status, 200, body);
    assertEquals(JSON.parse(body), { value: "stable" });
  } finally {
    await stop(second.child, second.origin);
    await Deno.remove(data, { recursive: true });
  }
});

// ---- celld d1: the migration CLI -----------------------------------------
// A D1 database is a cell, so the CLI cannot open the SQLite file: it walks
// the bucket's node leases, sends SQL to a live node, and that node forwards
// to the owner. These tests drive the real binary against a real fleet, so
// they cover the reach as well as the migration bookkeeping.

const D1_CREDENTIALS = {
  AWS_ACCESS_KEY_ID: "fixture-access",
  AWS_SECRET_ACCESS_KEY: "fixture-secret",
  AWS_REGION: "auto",
  AWS_EC2_METADATA_DISABLED: "true",
  AWS_MAX_ATTEMPTS: "1",
};

/// The Worker under every migration test: it reports what the schema holds,
/// so a migration is proven by a Worker reading it rather than by the CLI
/// reporting its own success.
const D1_MIGRATION_WORKER = `
export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    try {
      if (url.pathname === "/migrations") {
        const { results } = await env.DB
          .prepare("SELECT name FROM d1_migrations ORDER BY id").all();
        return Response.json(results.map((row) => row.name));
      }
      if (url.pathname === "/columns") {
        const { results } = await env.DB
          .prepare("PRAGMA table_info(widgets)").all();
        return Response.json(results.map((row) => row.name));
      }
      if (url.pathname === "/rows") {
        const { results } = await env.DB
          .prepare("SELECT * FROM widgets ORDER BY id").all();
        return Response.json(results);
      }
      if (url.pathname === "/history") {
        // The renamed bookkeeping table (migrations_table), read through the
        // Worker so the test proves where the rows actually landed.
        const { results } = await env.DB
          .prepare("SELECT name FROM history ORDER BY id").all();
        return Response.json(results.map((row) => row.name));
      }
      if (url.pathname === "/count-trivia") {
        const n = await env.DB.prepare("SELECT count(*) AS n FROM trivia").first("n");
        return Response.json({ n });
      }
      if (url.pathname === "/other") {
        const { results } = await env.OTHER
          .prepare(
            "SELECT name FROM sqlite_master WHERE type='table' " +
              "AND substr(name, 1, 1) <> '_' ORDER BY name",
          )
          .all();
        return Response.json(results.map((row) => row.name));
      }
      return Response.json({ ok: true });
    } catch (error) {
      return Response.json({ error: String(error.message) }, { status: 500 });
    }
  },
};
`;

type MigrationFixture = {
  project: string;
  s3: S3Fixture;
  args: string[];
  child: Deno.ChildProcess;
  origin: string;
  /// Run `celld d1 ...`, with the bucket flags already appended.
  d1: (...args: string[]) => Promise<{ code: number; out: string; err: string }>;
  /// Write or overwrite a migration file.
  write: (name: string, sql: string) => void;
  /// GET a path on the Worker and decode the JSON.
  json: (path: string) => Promise<unknown>;
  done: () => Promise<void>;
};

async function d1Fixture(options: {
  migrations?: Record<string, string>;
  migrationsDir?: string;
  /// One `migrations_dir` per database name, for the case where sharing one
  /// directory across databases would be the defect under test.
  perDatabaseMigrationsDir?: Record<string, string>;
  /// Files per directory, keyed the same way as `perDatabaseMigrationsDir`.
  migrationsByDir?: Record<string, Record<string, string>>;
  databases?: Array<
    {
      binding: string;
      database_name: string;
      database_id?: string;
      migrations_table?: string;
    }
  >;
  node?: string;
} = {}): Promise<MigrationFixture> {
  // Everything that needs releasing is pushed here as soon as it exists, so a
  // throw part-way through setup does not leak a temp directory, an S3 server,
  // or a started node -- Deno's resource sanitizer would report that leak as a
  // second failure and hide the real one.
  const cleanup: Array<() => Promise<void>> = [];
  const release = async () => {
    let failure;
    for (const step of cleanup.reverse()) {
      try {
        await step();
      } catch (error) {
        failure ??= error;
      }
    }
    if (failure) throw failure;
  };
  try {
    const project = await Deno.makeTempDir({ prefix: "celld-d1-migrate-" });
    cleanup.push(() => Deno.remove(project, { recursive: true }));
    const databases = options.databases ??
      [{ binding: "DB", database_name: "widgets" }];
    await Deno.writeTextFile(
      `${project}/wrangler.jsonc`,
      JSON.stringify({
        name: "d1-migrate",
        main: "index.js",
        compatibility_date: "2026-08-12",
        d1_databases: databases.map((database, index) => {
          const scoped = options.perDatabaseMigrationsDir?.[database.database_name];
          if (scoped) return { ...database, migrations_dir: scoped };
          return index === 0 && options.migrationsDir
            ? { ...database, migrations_dir: options.migrationsDir }
            : database;
        }),
      }),
    );
    await Deno.writeTextFile(`${project}/index.js`, D1_MIGRATION_WORKER);
    const directory = `${project}/${options.migrationsDir ?? "migrations"}`;
    await Deno.mkdir(directory, { recursive: true });
    const write = (name: string, sql: string) =>
      Deno.writeTextFileSync(`${directory}/${name}`, sql);
    for (const [name, sql] of Object.entries(options.migrations ?? {})) {
      write(name, sql);
    }
    for (const [dir, files] of Object.entries(options.migrationsByDir ?? {})) {
      await Deno.mkdir(`${project}/${dir}`, { recursive: true });
      for (const [name, sql] of Object.entries(files)) {
        await Deno.writeTextFile(`${project}/${dir}/${name}`, sql);
      }
    }

    const s3 = new S3Fixture();
    cleanup.push(() => s3.server.shutdown());
    const args = [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      s3.origin(),
      "--region",
      "auto",
    ];
    const deployed = await new Deno.Command(binary, {
      args: ["deploy", project, ...args],
      env: { ...Deno.env.toObject(), ...D1_CREDENTIALS },
      stdout: "null",
      stderr: "piped",
    }).output();
    assert(deployed.success, new TextDecoder().decode(deployed.stderr));

    const data = await Deno.makeTempDir({ prefix: "celld-d1-migrate-data-" });
    cleanup.push(() => Deno.remove(data, { recursive: true }));
    const { child, origin } = await start({
      ...D1_CREDENTIALS,
      CELLD_NODE: options.node ?? "d1-migrate-node",
      CELLD_TEST_DATA_DIR: data,
      CELLD_MAX_RESIDENT_CELLS: "8",
    }, args);
    cleanup.push(() => stop(child, origin));

    const d1 = async (...extra: string[]) => {
      const output = await new Deno.Command(binary, {
        args: ["d1", ...extra, project, ...args],
        env: { ...Deno.env.toObject(), ...D1_CREDENTIALS },
        stdout: "piped",
        stderr: "piped",
      }).output();
      return {
        code: output.code,
        out: new TextDecoder().decode(output.stdout),
        err: new TextDecoder().decode(output.stderr),
      };
    };
    const json = async (path: string) => {
      const response = await fetch(`${origin}${path}`);
      return await response.json();
    };
    return { project, s3, args, child, origin, d1, write, json, done: release };
  } catch (error) {
    // Setup threw, so nothing returned a `done` for the caller to run.
    await release().catch(() => {});
    throw error;
  }
}

Deno.test("celld d1 migrations apply runs pending migrations in file order", async () => {
  // The numbers are deliberately out of insertion order in the object and
  // include a two-digit jump, because the ordering contract is the file name
  // sorted lexically -- which is what makes zero-padded wrangler names work.
  const fixture = await d1Fixture({
    migrations: {
      "0010_third.sql": "ALTER TABLE widgets ADD COLUMN colour TEXT;",
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY, name TEXT);",
      "0002_second.sql": "ALTER TABLE widgets ADD COLUMN size INTEGER;",
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(applied.code, 0, applied.err);
    // 0010 alters a table 0001 creates, so any other order fails outright.
    assertEquals(
      await fixture.json("/migrations"),
      ["0001_first.sql", "0002_second.sql", "0010_third.sql"],
    );
    // The Worker reads the schema the CLI built: the CLI reporting success is
    // not evidence that the database changed.
    assertEquals(
      await fixture.json("/columns"),
      ["id", "name", "size", "colour"],
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations apply is idempotent and applies only what is new", async () => {
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY, name TEXT);",
    },
  });
  try {
    assertEquals((await fixture.d1("migrations", "apply", "widgets")).code, 0);
    // A second apply must be a no-op. Re-running 0001 would fail on the
    // CREATE, so "no migrations" is the only outcome that is both silent and
    // correct.
    const again = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(again.code, 0, again.err);
    assert(
      again.out.includes("No migrations to apply"),
      `second apply reported: ${again.out}`,
    );
    assertEquals(await fixture.json("/migrations"), ["0001_first.sql"]);

    // A migration added after a first apply is the ordinary case, and only it
    // must run.
    fixture.write("0002_second.sql", "ALTER TABLE widgets ADD COLUMN size INTEGER;");
    const second = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(second.code, 0, second.err);
    assert(
      second.out.includes("Applied 0002_second.sql") &&
        !second.out.includes("Applied 0001_first.sql"),
      `apply re-ran an applied migration: ${second.out}`,
    );
    assertEquals(await fixture.json("/columns"), ["id", "name", "size"]);
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations list reports pending work and changes nothing", async () => {
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
      "0002_second.sql": "ALTER TABLE widgets ADD COLUMN name TEXT;",
    },
  });
  try {
    const listed = await fixture.d1("migrations", "list", "widgets");
    assertEquals(listed.code, 0, listed.err);
    assert(
      listed.out.includes("0001_first.sql") && listed.out.includes("0002_second.sql"),
      `list did not report both migrations: ${listed.out}`,
    );
    // list creates the bookkeeping table, because it must read it. It must
    // not create the schema: a list that applied would be a trap.
    assertEquals(await fixture.json("/migrations"), []);
    assertEquals(await fixture.json("/columns"), []);

    assertEquals((await fixture.d1("migrations", "apply", "widgets")).code, 0);
    const empty = await fixture.d1("migrations", "list", "widgets");
    assert(
      empty.out.includes("No migrations to apply"),
      `list after apply reported: ${empty.out}`,
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations records applied work in wrangler's table", async () => {
  // The point of matching wrangler's table name and columns is that a project
  // migrated on Cloudflare and then pointed at celld does not re-run
  // everything it has already applied.
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
      "0002_second.sql": "ALTER TABLE widgets ADD COLUMN name TEXT;",
    },
  });
  try {
    // Stand in for a database whose 0001 was applied elsewhere.
    const seeded = await fixture.d1(
      "execute",
      "widgets",
      "--command",
      "CREATE TABLE d1_migrations (id INTEGER PRIMARY KEY AUTOINCREMENT, " +
        "name TEXT UNIQUE, applied_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP); " +
        "CREATE TABLE widgets (id INTEGER PRIMARY KEY); " +
        "INSERT INTO d1_migrations (name) VALUES ('0001_first.sql');",
    );
    assertEquals(seeded.code, 0, seeded.err);

    const applied = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(applied.code, 0, applied.err);
    assert(
      !applied.out.includes("0001_first.sql"),
      `apply re-ran a migration recorded by another tool: ${applied.out}`,
    );
    assertEquals(
      await fixture.json("/migrations"),
      ["0001_first.sql", "0002_second.sql"],
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations apply stops on a failing migration", async () => {
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
      "0002_broken.sql": "ALTER TABLE widgets ADD COLUMN;",
      "0003_third.sql": "ALTER TABLE widgets ADD COLUMN name TEXT;",
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assert(applied.code !== 0, `a broken migration must fail the run: ${applied.out}`);
    assert(
      applied.err.includes("0002_broken.sql"),
      `the failure must name the file: ${applied.err}`,
    );
    // 0001 stays applied, 0002 is not recorded, and 0003 never ran: a run that
    // continued past a failure would apply migrations out of order.
    assertEquals(await fixture.json("/migrations"), ["0001_first.sql"]);
    assertEquals(await fixture.json("/columns"), ["id"]);

    // The failure is recoverable: fixing the file and re-running picks up
    // exactly where it stopped.
    fixture.write("0002_broken.sql", "ALTER TABLE widgets ADD COLUMN size INTEGER;");
    const retried = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(retried.code, 0, retried.err);
    assertEquals(
      await fixture.json("/migrations"),
      ["0001_first.sql", "0002_broken.sql", "0003_third.sql"],
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations apply records nothing when the migration fails", async () => {
  // The migration and its bookkeeping row go to the cell in one exec, so they
  // run in one turn. A migration whose later statement fails must leave no
  // d1_migrations row behind, or a re-run would skip work that never landed.
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);\n" +
        "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assert(applied.code !== 0, `a failing migration must fail the run: ${applied.out}`);
    assertEquals(await fixture.json("/migrations"), []);
    const pending = await fixture.d1("migrations", "list", "widgets");
    assert(
      pending.out.includes("0001_first.sql"),
      `a failed migration must stay pending: ${pending.out}`,
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations reads only .sql files, in the configured directory", async () => {
  const fixture = await d1Fixture({
    migrationsDir: "db/schema",
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
      // Neither of these is a migration. A tool that ran the .bak would apply
      // a superseded schema, and one that ran README.md would fail outright.
      "0002_second.sql.bak": "DROP TABLE widgets;",
      "README.md": "not SQL",
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(applied.code, 0, applied.err);
    assertEquals(await fixture.json("/migrations"), ["0001_first.sql"]);
    assertEquals(await fixture.json("/columns"), ["id"]);
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations applies to the named database only", async () => {
  // Two databases in one project. Addressing is by name, so a migration must
  // reach the cell it names and leave the other one empty.
  const fixture = await d1Fixture({
    databases: [
      { binding: "DB", database_name: "widgets" },
      { binding: "OTHER", database_name: "spare" },
    ],
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
    },
  });
  try {
    assertEquals((await fixture.d1("migrations", "apply", "widgets")).code, 0);
    assertEquals(await fixture.json("/columns"), ["id"]);
    // The other database never saw the migration, so it holds no tables at
    // all -- not even the bookkeeping one.
    assertEquals(await fixture.json("/other"), []);

    // The same migration directory applied to the other database is a
    // separate, independent run.
    const other = await fixture.d1("migrations", "apply", "spare");
    assertEquals(other.code, 0, other.err);
    assert(
      other.out.includes("Applied 0001_first.sql"),
      `the second database must start with no migrations applied: ${other.out}`,
    );
    // sqlite_sequence comes from d1_migrations' AUTOINCREMENT, so its
    // presence is more evidence that the bookkeeping table is wrangler's.
    assertEquals(await fixture.json("/other"), [
      "d1_migrations",
      "sqlite_sequence",
      "widgets",
    ]);
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 execute runs SQL from a flag and from a file", async () => {
  const fixture = await d1Fixture();
  try {
    const created = await fixture.d1(
      "execute",
      "widgets",
      "--command",
      "CREATE TABLE widgets (id INTEGER PRIMARY KEY, name TEXT); " +
        "INSERT INTO widgets (id, name) VALUES (1, 'bolt');",
    );
    assertEquals(created.code, 0, created.err);
    assert(
      created.out.includes("2 statement(s)"),
      `execute must report the statement count: ${created.out}`,
    );
    assertEquals(await fixture.json("/rows"), [{ id: 1, name: "bolt" }]);

    const path = `${fixture.project}/insert.sql`;
    await Deno.writeTextFile(
      path,
      "INSERT INTO widgets (id, name) VALUES (2, 'nut');",
    );
    const fromFile = await fixture.d1("execute", "widgets", "--file", path);
    assertEquals(fromFile.code, 0, fromFile.err);
    assertEquals(await fixture.json("/rows"), [
      { id: 1, name: "bolt" },
      { id: 2, name: "nut" },
    ]);

    // A SELECT prints its rows (celld#29 review, N4). The first version ran
    // it, discarded the result, and reported only a statement count — the
    // operator's query answered nothing.
    const selected = await fixture.d1(
      "execute",
      "widgets",
      "--command",
      "SELECT name FROM widgets ORDER BY id;",
    );
    assertEquals(selected.code, 0, selected.err);
    assert(
      selected.out.includes('"bolt"') && selected.out.includes('"nut"'),
      `execute must print the query rows: ${selected.out}`,
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 execute reports a SQL failure as a D1 exec error", async () => {
  // Upstream exec() failures carry the D1_EXEC_ERROR family, not the plain
  // D1_ERROR one (workerd d1-api.ts; nathanwhit's review of celld#29), and
  // applications distinguish the two.
  const fixture = await d1Fixture();
  try {
    const failed = await fixture.d1(
      "execute",
      "widgets",
      "--command",
      "SELECT * FROM does_not_exist;",
    );
    assert(failed.code !== 0, `bad SQL must fail the command: ${failed.out}`);
    assert(
      failed.err.includes("D1_EXEC_ERROR:") && failed.err.includes("does_not_exist"),
      `the error must carry the D1 exec family and the cause: ${failed.err}`,
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 refuses a database the project does not declare", async () => {
  // Addressing is by name, and an unknown name would otherwise reach a new,
  // empty cell: a typo would silently migrate the wrong database.
  const fixture = await d1Fixture({
    migrations: { "0001_first.sql": "CREATE TABLE widgets (id INTEGER);" },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "wigets");
    assert(applied.code !== 0, "a misspelled database must not be created");
    assert(
      applied.err.includes("wigets") && applied.err.includes("widgets"),
      `the refusal must name both the typo and the real database: ${applied.err}`,
    );
    // Nothing ran anywhere. The refusal happens before the CLI reaches a
    // node, so even the bookkeeping table the real database would have got
    // from a `list` is absent.
    assertEquals(await fixture.json("/migrations"), {
      error: "D1_ERROR: no such table: d1_migrations",
    });
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 refuses a missing migrations directory", async () => {
  const fixture = await d1Fixture();
  try {
    await Deno.remove(`${fixture.project}/migrations`, { recursive: true });
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assert(applied.code !== 0, "a missing directory must fail rather than no-op");
    assert(
      applied.err.includes("migrations_dir"),
      `the refusal must say how to move the directory: ${applied.err}`,
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 refuses malformed invocations before it reaches a fleet", async () => {
  // These refusals must not need a bucket, a node, or a deployment: an
  // operator who mistypes a command has to learn that from the message, not
  // from a connection timeout.
  const project = await Deno.makeTempDir({ prefix: "celld-d1-args-" });
  await Deno.writeTextFile(
    `${project}/wrangler.jsonc`,
    JSON.stringify({
      name: "d1-args",
      main: "index.js",
      compatibility_date: "2026-08-12",
      d1_databases: [{ binding: "DB", database_name: "widgets" }],
    }),
  );
  await Deno.writeTextFile(`${project}/index.js`, "export default {};");
  const d1 = async (...args: string[]) => {
    const output = await new Deno.Command(binary, {
      args: ["d1", ...args],
      env: { ...Deno.env.toObject(), ...D1_CREDENTIALS, CELLD_BUCKET: "" },
      stdout: "piped",
      stderr: "piped",
    }).output();
    return {
      code: output.code,
      out: new TextDecoder().decode(output.stdout),
      err: new TextDecoder().decode(output.stderr),
    };
  };
  const bucket = ["--bucket", "s3://managed-test"];
  try {
    const help = await d1("--help");
    assertEquals(help.code, 0, help.err);
    assert(
      help.out.includes("celld d1 migrations apply"),
      `help must document the migration commands: ${help.out}`,
    );
    // A bare `celld d1` is a request for help, not an error.
    assertEquals((await d1()).code, 0);

    const unknown = await d1("migrate", "widgets", ...bucket);
    assert(unknown.code !== 0, "an unknown subcommand must fail");
    assert(
      unknown.err.includes("migrate"),
      `the refusal must name the subcommand: ${unknown.err}`,
    );

    const bareMigrations = await d1("migrations", ...bucket);
    assert(bareMigrations.code !== 0, "`migrations` alone must fail");
    assert(
      bareMigrations.err.includes("apply") && bareMigrations.err.includes("list"),
      `the refusal must name both subcommands: ${bareMigrations.err}`,
    );

    const noSql = await d1("execute", "widgets", project, ...bucket);
    assert(noSql.code !== 0, "execute with no SQL must fail");
    assert(
      noSql.err.includes("--command") && noSql.err.includes("--file"),
      `the refusal must name both ways to pass SQL: ${noSql.err}`,
    );

    // Both at once is ambiguous rather than a merge, so it is refused.
    const bothSql = await d1(
      "execute",
      "widgets",
      "--command",
      "SELECT 1;",
      "--file",
      `${project}/wrangler.jsonc`,
      project,
      ...bucket,
    );
    assert(bothSql.code !== 0, "execute with both --command and --file must fail");
    assert(
      bothSql.err.includes("exactly one"),
      `the refusal must say only one is permitted: ${bothSql.err}`,
    );

    const noBucket = await d1("migrations", "list", "widgets", project);
    assert(noBucket.code !== 0, "a missing bucket must fail");
    assert(
      noBucket.err.includes("--bucket"),
      `the refusal must name the missing flag: ${noBucket.err}`,
    );

    const unknownFlag = await d1("migrations", "list", "widgets", "--nope", ...bucket);
    assert(unknownFlag.code !== 0, "an unknown option must fail");
    assert(
      unknownFlag.err.includes("--nope"),
      `the refusal must name the option: ${unknownFlag.err}`,
    );

    // No project at all: celld cannot resolve the operator-facing database
    // name to its stable identity or migration settings.
    const noProject = await d1(
      "migrations",
      "list",
      "widgets",
      `${project}/missing`,
      ...bucket,
    );
    assert(noProject.code !== 0, "a missing project must fail");
    assert(
      noProject.err.toLowerCase().includes("wrangler"),
      `the refusal must name the config it wanted: ${noProject.err}`,
    );
  } finally {
    await Deno.remove(project, { recursive: true });
  }
});

Deno.test("celld d1 refuses a fleet with no live node", async () => {
  // The CLI reaches a database through a node. With every lease expired there
  // is nothing to reach, and it must say so rather than hang or -- worse --
  // report success having done nothing.
  const fixture = await d1Fixture({
    migrations: { "0001_first.sql": "CREATE TABLE widgets (id INTEGER);" },
    node: "d1-expiring-node",
  });
  try {
    const lease = fixture.s3.read("nodes/d1-expiring-node.json");
    fixture.s3.seed("nodes/d1-expiring-node.json", {
      ...lease,
      expires_ms: Date.now() - 1,
    });
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assert(applied.code !== 0, `an expired fleet must fail: ${applied.out}`);
    assert(
      applied.err.includes("reachable") || applied.err.includes("expired"),
      `the refusal must explain that no node answered: ${applied.err}`,
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations apply rolls a failed migration back whole", async () => {
  // A migration is a file, not a statement, and a file that fails part-way
  // must leave nothing behind: the statements that did land are exactly the
  // ones a re-run would trip over, so a partial apply is unrecoverable
  // without hand-editing the database. The cell runs the file and its
  // bookkeeping row in one transaction, so this asserts the rollback and then
  // asserts the operator can recover by fixing the file.
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);\n" +
        "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
    },
  });
  try {
    const failed = await fixture.d1("migrations", "apply", "widgets");
    assert(failed.code !== 0, `a failing migration must fail the run: ${failed.out}`);
    assertEquals(await fixture.json("/migrations"), []);
    // The first CREATE ran before the second one failed. Without the
    // transaction it stays, and every later run fails on it forever.
    assertEquals(await fixture.json("/columns"), []);

    fixture.write("0001_first.sql", "CREATE TABLE widgets (id INTEGER PRIMARY KEY);");
    const retried = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(retried.code, 0, retried.err);
    assertEquals(await fixture.json("/migrations"), ["0001_first.sql"]);
    assertEquals(await fixture.json("/columns"), ["id"]);
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 refuses SQL that ends in an incomplete statement", async () => {
  // SQLite reports a trailing incomplete statement as a remainder rather than
  // as an error, so a truncated file would otherwise apply in part and report
  // success -- and then record itself as applied, making the loss permanent.
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY, name TEXT);\n" +
        "INSERT INTO widgets (id, name) VALUES (1, 'bolt",
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assert(applied.code !== 0, `a truncated migration must fail: ${applied.out}`);
    assert(
      applied.err.includes("incomplete statement"),
      `the refusal must name the cause: ${applied.err}`,
    );
    assertEquals(await fixture.json("/migrations"), []);
    assertEquals(await fixture.json("/columns"), []);

    // env.DB.exec() shares the refusal, because it is the same ingest path.
    const truncated = await fixture.d1(
      "execute",
      "widgets",
      "--command",
      "CREATE TABLE widgets (id INTEGER); INSERT INTO widgets VALUES (1",
    );
    assert(truncated.code !== 0, `a truncated exec must fail: ${truncated.out}`);
    assert(
      truncated.err.includes("incomplete statement"),
      `exec must name the cause too: ${truncated.err}`,
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 applies a migration that ends in a comment", async () => {
  // The file is sent whole and the bookkeeping row is a separate bound
  // statement, so nothing appends a terminator to the file's last line. A
  // guess there would put a `;` inside the comment and fail with an error
  // naming SQL the operator never wrote.
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);\n-- the id is the key",
      "0002_second.sql":
        "/* the display name */\nALTER TABLE widgets ADD COLUMN name TEXT;\n-- done",
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(applied.code, 0, applied.err);
    assertEquals(
      await fixture.json("/migrations"),
      ["0001_first.sql", "0002_second.sql"],
    );
    assertEquals(await fixture.json("/columns"), ["id", "name"]);
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations reads each database's own migrations_dir", async () => {
  // Wrangler scopes `migrations_dir` to the binding. Reading it from the
  // first entry that declares one would apply this database's migrations to
  // every other database in the project.
  const fixture = await d1Fixture({
    databases: [
      { binding: "DB", database_name: "widgets" },
      { binding: "OTHER", database_name: "spare" },
    ],
    perDatabaseMigrationsDir: { widgets: "db/widgets", spare: "db/spare" },
    migrationsByDir: {
      "db/widgets": {
        "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
      },
      "db/spare": {
        "0001_first.sql": "CREATE TABLE spares (id INTEGER PRIMARY KEY);",
      },
    },
  });
  try {
    assertEquals((await fixture.d1("migrations", "apply", "spare")).code, 0);
    // `spare` got its own migration, and none of `widgets`'s.
    assertEquals(await fixture.json("/other"), [
      "d1_migrations",
      "spares",
      "sqlite_sequence",
    ]);
    assertEquals(await fixture.json("/columns"), []);

    assertEquals((await fixture.d1("migrations", "apply", "widgets")).code, 0);
    assertEquals(await fixture.json("/columns"), ["id"]);
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 moves past a draining node to one that can serve", async () => {
  // A draining node keeps its lease while it refuses every operator request,
  // so the first live lease is not always a usable entrance. The command must
  // try the next one rather than fail a migration a healthy node could run.
  const fixture = await d1Fixture({
    migrations: { "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);" },
    node: "d1-drain-a",
  });
  let second;
  try {
    // A second node, then a lease for a node that is gone. Its address points
    // at a closed port, so it refuses at connect -- the same "provably did not
    // run" case as a drain, and the one a test can create deterministically.
    second = await start({
      ...D1_CREDENTIALS,
      CELLD_NODE: "d1-drain-b",
      CELLD_TEST_DATA_DIR: await Deno.makeTempDir({ prefix: "celld-d1-drain-b-" }),
    }, fixture.args);
    const alive = fixture.s3.read("nodes/d1-drain-a.json") as { addr: string };
    fixture.s3.seed("nodes/d1-drain-aaa.json", {
      ...alive,
      node: "d1-drain-aaa",
      // Sorts before both real nodes, so it is tried first.
      addr: `127.0.0.1:${freePort()}`,
      expires_ms: Date.now() + 60_000,
    });

    const applied = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(applied.code, 0, applied.err);
    assertEquals(await fixture.json("/migrations"), ["0001_first.sql"]);
  } finally {
    if (second) await stop(second.child, second.origin);
    await fixture.done();
  }
});

Deno.test("celld d1 separates trailing trivia from a dropped statement", async () => {
  // A behavior table for exec()'s tail handling, decided by SQLite's own
  // tokenizer since the adapter rework (celld#29 review): the JS remainder
  // parser that used to re-derive statement boundaries beside SQLite is
  // gone, and with it the defect that refused `exec("select 1")` -- input
  // upstream D1 accepts, because exec input is whole and a complete final
  // statement does not need its semicolon.
  //
  // Trivia must be accepted, because a file that ends in a comment is
  // ordinary. A parseable final statement must run. Only a tail SQLite
  // cannot parse into a statement is refused, because silently dropping it
  // is how a truncated migration once recorded itself as applied.
  const TRIVIA: Array<[string, string]> = [
    ["nothing at all", ""],
    ["whitespace", "   \n\t\n "],
    ["a line comment with no newline", "-- note"],
    ["a line comment with a newline", "-- note\n"],
    ["several line comments", "-- one\n-- two\n"],
    ["a block comment", "/* note */"],
    ["a block comment then whitespace", "/* note */\n\n"],
    ["an unclosed block comment", "/* note"],
    ["an unclosed block comment holding SQL", "/* SELECT 1"],
    ["a block comment then a line comment", "/* a */ -- b"],
    ["a line comment holding a block open", "-- /* not a block\n"],
    ["a comment holding a semicolon", "-- DROP TABLE t;\n"],
  ];
  // Statements without a trailing semicolon, which SQLite parses whole and
  // which therefore run (upstream tests `DB.exec("select 1")` as valid).
  const UNTERMINATED_BUT_WHOLE: Array<[string, string]> = [
    ["a bare final statement", "SELECT 1"],
    ["a final statement after a comment", "-- note\nSELECT 1"],
    ["a final statement after a block comment", "/* a */ SELECT 1"],
    ["a final statement ended by a block comment", "SELECT 1 /* end */"],
  ];
  const DROPPED: Array<[string, string]> = [
    ["an unclosed string", "INSERT INTO trivia VALUES ('bolt"],
    ["an unclosed string holding a comment", "INSERT INTO trivia VALUES ('-- x"],
    ["a statement cut mid-token", "CREATE TABL"],
    ["a bare identifier", "trivia"],
  ];

  const fixture = await d1Fixture();
  try {
    // Every case runs against the same database, so an accepted case must
    // also prove it ran its prefix rather than being accepted by doing
    // nothing. The prefix is an INSERT and the row count is the witness.
    assertEquals(
      (await fixture.d1(
        "execute",
        "widgets",
        "--command",
        "CREATE TABLE trivia (id INTEGER PRIMARY KEY AUTOINCREMENT);",
      )).code,
      0,
    );
    let expected = 0;
    for (const [label, tail] of TRIVIA) {
      const result = await fixture.d1(
        "execute",
        "widgets",
        "--command",
        `INSERT INTO trivia DEFAULT VALUES;${tail}`,
      );
      assertEquals(result.code, 0, `${label} must be accepted: ${result.err}`);
      expected++;
    }
    // The accepted cases all ran their INSERT: trivia is not silently eating
    // the statement in front of it.
    assertEquals(
      await fixture.json("/count-trivia"),
      { n: expected },
      "an accepted tail dropped the statement before it",
    );

    for (const [label, tail] of UNTERMINATED_BUT_WHOLE) {
      const result = await fixture.d1(
        "execute",
        "widgets",
        "--command",
        `INSERT INTO trivia DEFAULT VALUES;${tail}`,
      );
      assertEquals(result.code, 0, `${label} must run: ${result.err}`);
      assert(
        result.out.includes("2 statement(s)"),
        `${label} must count as a second statement: ${result.out}`,
      );
      expected++;
    }
    assertEquals(
      await fixture.json("/count-trivia"),
      { n: expected },
      "a whole final statement dropped the statement before it",
    );

    for (const [label, tail] of DROPPED) {
      const result = await fixture.d1(
        "execute",
        "widgets",
        "--command",
        `INSERT INTO trivia DEFAULT VALUES;${tail}`,
      );
      assert(result.code !== 0, `${label} must be refused: ${result.out}`);
      assert(
        result.err.includes("incomplete statement"),
        `${label} must be refused as incomplete: ${result.err}`,
      );
    }
    // A refused exec leaves nothing behind: the whole call runs in one
    // transaction, as upstream D1 runs it (verified against workerd's D1
    // under miniflare — a failing line rolls the call back whole). The first
    // celld adapter ran the prefix statements and then refused the tail, so
    // "the exec failed" and "half the exec happened" were both true at once.
    assertEquals(
      await fixture.json("/count-trivia"),
      { n: expected },
      "a refused tail must roll back the statement before it",
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld refuses D1 to an unauthenticated caller", async () => {
  // A D1 database holds application data and answers arbitrary SQL, so the
  // operator listener must not serve it without the fleet secret. The scope is
  // an HMAC over the script and database names, and both sit in the project's
  // config, so it is derivable offline and is not itself a defence.
  const fixture = await d1Fixture({
    migrations: { "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);" },
  });
  try {
    assertEquals((await fixture.d1("migrations", "apply", "widgets")).code, 0);
    const internal = childInternalOrigin.get(fixture.child);
    assert(internal, "the node did not report an internal listener");

    // The same scope the CLI just used, taken from the node's own state so the
    // test cannot pass by addressing a cell that does not exist.
    const state = await (await fetch(`${internal}/state`)).json() as {
      residents?: string[];
    };
    const scope = (state.residents ?? [])
      .find((value) => value.startsWith("__D1Database:"));
    assert(scope, `no D1 cell in ${JSON.stringify(state).slice(0, 400)}`);

    // /do/ is unauthenticated, so it must refuse a D1 scope outright.
    const viaDo = await fetch(`${internal}/do/${scope}`, {
      method: "POST",
      body: JSON.stringify({ statements: [{ sql: "SELECT 1", params: [] }] }),
    });
    assertEquals(viaDo.status, 403);
    assert(
      (await viaDo.text()).includes("celld d1"),
      "the refusal must point at the command that does work",
    );

    // /__d1/ is authenticated, so an unsigned request must not reach SQL.
    const viaD1 = await fetch(`${internal}/__d1/${scope}`, {
      method: "POST",
      body: JSON.stringify({ statements: [{ sql: "SELECT 1", params: [] }] }),
    });
    assert(
      viaD1.status === 401 || viaD1.status === 403,
      `an unsigned D1 request must be refused, got ${viaD1.status}`,
    );
    const body = await viaD1.text();
    assert(
      !body.includes('"rows"'),
      `an unsigned D1 request reached SQL: ${body}`,
    );

    // A signature with the wrong secret must not pass either.
    const forged = await fetch(`${internal}/__d1/${scope}`, {
      method: "POST",
      headers: {
        "cells-peer-source": "d1",
        "cells-peer-target": "d1-migrate-node",
        "cells-peer-timestamp": String(Date.now()),
        "cells-peer-nonce": "0".repeat(32),
        "cells-peer-body-sha256": "0".repeat(64),
        "cells-peer-signature": "0".repeat(64),
      },
      body: JSON.stringify({ statements: [{ sql: "SELECT 1", params: [] }] }),
    });
    assert(
      forged.status === 401 || forged.status === 403,
      `a forged signature must be refused, got ${forged.status}`,
    );

    // The database still works for the CLI, so the gate refuses the caller and
    // not the feature.
    const listed = await fixture.d1("migrations", "list", "widgets");
    assertEquals(listed.code, 0, listed.err);
  } finally {
    await fixture.done();
  }
});

Deno.test("celld still serves a non-D1 cell over /do/", async () => {
  // The refusal must be scoped to the D1 class. `/do/` is how an operator
  // reaches an ordinary Durable Object, and that must keep working.
  const fixture = await d1Fixture();
  try {
    const internal = childInternalOrigin.get(fixture.child);
    assert(internal, "the node did not report an internal listener");
    const response = await fetch(`${internal}/do/Counter:abc`, {
      method: "POST",
      body: "{}",
    });
    // The project declares no Counter class, so this fails on the class and
    // not on the 403 the D1 scope earns.
    assert(response.status !== 403, "an ordinary cell must not hit the D1 refusal");
  } finally {
    await fixture.done();
  }
});

Deno.test("celld keeps the bare-id /do/ default when a project adds a D1 binding", async () => {
  // magurotuna's blocker on celld#29: the runtime chose the bare-id default
  // class with `do_classes.len() == 1`, and the reserved `__D1Database`
  // class rides in that list so its namespace key is minted. One user class
  // plus any D1 binding therefore counted as two, and every `/do/<bare-id>`
  // request failed with "requires exactly one configured Durable Object
  // class" for a config that still declared exactly one.
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/d1.js", import.meta.url).pathname,
  );
  const { child, origin, internalOrigin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Probe",
    CELLD_TEST_DO_BINDINGS: "PROBE=Probe",
    CELLD_TEST_D1_BINDINGS: "DB=testdb",
    // Two cells live at once here: the Probe the bare id names, and the D1
    // database it reads.
    CELLD_MAX_RESIDENT_CELLS: "8",
  });
  try {
    const response = await fetch(`${internalOrigin}/do/bare-id-probe`);
    const body = await response.text();
    assertEquals(response.status, 200, `bare-id /do/ failed: ${body}`);
    // Probe's fetch reaches D1 and answers a count, so this also proves the
    // bare id resolved to the user's class and not to the reserved one.
    assertEquals(JSON.parse(body), { n: 1 });
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld refuses a non-D1 cell over /__d1/", async () => {
  // The mirror of the /do/ refusal (celld#29 review, M2): /__d1/ exists to
  // carry SQL to a database, so a signed caller must not be able to drive an
  // ordinary Durable Object through it. Without the check the two routes
  // together would serve every class on both, and the /do/ refusal would
  // guard only half the door.
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld/d1.js", import.meta.url).pathname,
  );
  const { child, origin, internalOrigin } = await start({
    CELLD_TEST_SCRIPT_PATH: scriptPath,
    CELLD_TEST_DO_CLASSES: "Probe",
    CELLD_TEST_DO_BINDINGS: "PROBE=Probe",
    CELLD_TEST_D1_BINDINGS: "DB=testdb",
  });
  try {
    const response = await fetch(`${internalOrigin}/__d1/Probe:abc`, {
      method: "POST",
      body: JSON.stringify({ statements: [{ sql: "SELECT 1", params: [] }] }),
    });
    assertEquals(response.status, 403);
    assert(
      (await response.text()).includes("/do/"),
      "the refusal must point at the route that serves a Durable Object",
    );
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld d1 migrations honors a configured migrations_table", async () => {
  // Wrangler scopes `migrations_table` to the binding (celld#29 review, N2).
  // Hard-coding `d1_migrations` made celld read an empty table on a project
  // that had renamed it, so every already-applied migration re-ran.
  const fixture = await d1Fixture({
    databases: [
      { binding: "DB", database_name: "widgets", migrations_table: "history" },
    ],
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(applied.code, 0, applied.err);
    assertEquals(await fixture.json("/history"), ["0001_first.sql"]);
    // The default table must not exist: rows in both would split the record.
    assertEquals(await fixture.json("/migrations"), {
      error: "D1_ERROR: no such table: d1_migrations",
    });
    // The record is read from the same table, so a re-run is a no-op.
    const again = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(again.code, 0, again.err);
    assert(
      again.out.includes("No migrations to apply"),
      `the configured table must feed the pending check: ${again.out}`,
    );
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 refuses migration config it cannot honor", async () => {
  // A knob celld reads half of is worse than one it refuses: honoring
  // `migrations_dir` while silently ignoring `migrations_table` or
  // `migrations_pattern` applies the wrong bookkeeping to the right files
  // (celld#29 review, N2/N7).
  const project = await Deno.makeTempDir({ prefix: "celld-d1-refuse-" });
  const write = (databases: unknown) =>
    Deno.writeTextFile(
      `${project}/wrangler.jsonc`,
      JSON.stringify({
        name: "d1-refuse",
        main: "index.js",
        compatibility_date: "2026-08-12",
        d1_databases: databases,
      }),
    );
  await Deno.writeTextFile(`${project}/index.js`, "export default {};");
  const d1 = async (...args: string[]) => {
    const output = await new Deno.Command(binary, {
      args: ["d1", ...args, project, "--bucket", "s3://managed-test"],
      env: { ...Deno.env.toObject(), ...D1_CREDENTIALS },
      stdout: "piped",
      stderr: "piped",
    }).output();
    return { code: output.code, err: new TextDecoder().decode(output.stderr) };
  };
  try {
    await write([
      { binding: "DB", database_name: "widgets", migrations_table: "bad-name" },
    ]);
    const badTable = await d1("migrations", "list", "widgets");
    assert(badTable.code !== 0, "a non-identifier migrations_table must fail");
    assert(
      badTable.err.includes("bad-name"),
      `the refusal must name the table: ${badTable.err}`,
    );

    await write([
      { binding: "DB", database_name: "widgets", migrations_pattern: "*.sql" },
    ]);
    const pattern = await d1("migrations", "list", "widgets");
    assert(pattern.code !== 0, "migrations_pattern must be refused, not ignored");
    assert(
      pattern.err.includes("migrations_pattern"),
      `the refusal must name the knob: ${pattern.err}`,
    );

    await write([
      {
        binding: "DB",
        database_name: "widgets",
        database_id: "first-id",
        migrations_table: "first_history",
      },
      {
        binding: "ALIAS",
        database_name: "widgets",
        database_id: "second-id",
        migrations_table: "second_history",
      },
    ]);
    const aliases = await d1("migrations", "list", "widgets");
    assert(aliases.code !== 0, "ambiguous database aliases must be refused");
    assert(
      aliases.err.includes("ambiguous aliases") && aliases.err.includes("widgets"),
      `the refusal must name the database and the ambiguity: ${aliases.err}`,
    );

    await write([
      {
        binding: "DB",
        database_name: "widgets",
        database_id: "shared-id",
        migrations_table: "first_history",
      },
      {
        binding: "ALIAS",
        database_name: "ledger",
        database_id: "shared-id",
        migrations_table: "second_history",
      },
    ]);
    const sharedIdentity = await d1("migrations", "list", "widgets");
    assert(sharedIdentity.code !== 0, "conflicting identity aliases must fail");
    assert(
      sharedIdentity.err.includes("ambiguous aliases") &&
        sharedIdentity.err.includes("shared-id"),
      `the refusal must name the stable identity: ${sharedIdentity.err}`,
    );
  } finally {
    await Deno.remove(project, { recursive: true });
  }
});

Deno.test("celld d1 accepts identical database aliases in either order", async () => {
  const aliases = [
    { binding: "DB", database_name: "widgets", database_id: "shared-id" },
    { binding: "ALIAS", database_name: "ledger", database_id: "shared-id" },
  ];
  const fixture = await d1Fixture({ databases: aliases });
  try {
    for (const name of ["widgets", "ledger"]) {
      const listed = await fixture.d1("migrations", "list", name);
      assertEquals(listed.code, 0, listed.err);
    }
    await Deno.writeTextFile(
      `${fixture.project}/wrangler.jsonc`,
      JSON.stringify({
        name: "d1-migrate",
        main: "index.js",
        compatibility_date: "2026-08-12",
        d1_databases: aliases.toReversed(),
      }),
    );
    for (const name of ["widgets", "ledger"]) {
      const listed = await fixture.d1("migrations", "list", name);
      assertEquals(listed.code, 0, listed.err);
    }
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 migrations orders by numeric prefix, not by name", async () => {
  // Wrangler sorts migrations by the number in front, so `10_` runs after
  // `9_`. A lexical sort runs `10_` first (celld#29 review, N7) — here that
  // order fails outright, because 10 alters the table 9 creates.
  const fixture = await d1Fixture({
    migrations: {
      "10_alter.sql": "ALTER TABLE widgets ADD COLUMN name TEXT;",
      "9_create.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assertEquals(applied.code, 0, applied.err);
    assertEquals(
      await fixture.json("/migrations"),
      ["9_create.sql", "10_alter.sql"],
    );
    assertEquals(await fixture.json("/columns"), ["id", "name"]);
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 refuses a migration without a numeric prefix", async () => {
  // A file with no number has no place in wrangler's order. Guessing a
  // position could run it before the schema it depends on, so the command
  // stops and names the file.
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
      "seed.sql": "INSERT INTO widgets DEFAULT VALUES;",
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assert(applied.code !== 0, "an unnumbered migration must fail the run");
    assert(
      applied.err.includes("seed.sql") && applied.err.includes("numeric prefix"),
      `the refusal must name the file and the rule: ${applied.err}`,
    );
    // Nothing ran: the order is unknowable, so no subset of it is safe.
    assertEquals(await fixture.json("/columns"), []);
  } finally {
    await fixture.done();
  }
});

Deno.test("celld d1 refuses a nested migrations layout", async () => {
  // celld reads a flat directory. Skipping a subdirectory that holds .sql
  // files would silently apply half a schema, so the nested layout is a loud
  // refusal instead (celld#29 review, N7).
  const fixture = await d1Fixture({
    migrations: {
      "0001_first.sql": "CREATE TABLE widgets (id INTEGER PRIMARY KEY);",
    },
    migrationsByDir: {
      "migrations/archive": {
        "0002_second.sql": "ALTER TABLE widgets ADD COLUMN name TEXT;",
      },
    },
  });
  try {
    const applied = await fixture.d1("migrations", "apply", "widgets");
    assert(applied.code !== 0, "a nested layout must fail rather than half-apply");
    assert(
      applied.err.includes("archive") && applied.err.includes("flat"),
      `the refusal must name the directory and the rule: ${applied.err}`,
    );
    assertEquals(await fixture.json("/columns"), []);
  } finally {
    await fixture.done();
  }
});
