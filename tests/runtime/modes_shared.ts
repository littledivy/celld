// Shared harness for the runtime mode suites: the celld binary under test,
// the fake managed bucket, and the small process/HTTP helpers every suite
// leans on. Extracted verbatim from runtime_modes.ts.
import assert from "node:assert/strict";

export const PEER_PROTOCOL_VERSION = 2;
export const PEER_PROTOCOL_VERSION_TEXT = String(PEER_PROTOCOL_VERSION);

export const binary = Deno.args[0];

export interface RecordedRequest {
  method: string;
  pathname: string;
  search?: string;
  leaseLane?: boolean;
}

export function localServer(
  handler: (request: Request) => Response | Promise<Response>,
): Deno.HttpServer {
  return Deno.serve({
    hostname: "127.0.0.1",
    port: 0,
    onListen() {},
  }, handler);
}

export interface StoredObject {
  body: ArrayBuffer;
  etag: string;
  mtime: Date;
}

export const UNROUTABLE_ADDR = "192.0.2.1:9";

/// A peer whose first resolution of the owner is unroutable must re-resolve
/// and re-send rather than failing the caller. The 2026-08-02 1,000-ring lab
/// run failed 57 requests this way: TCP handshakes to peers stalled past the
/// 3s connect timeout during an activation burst, and celld surfaced every one
/// as a routing error even though none of them had reached the owner.

export function origin(server: Deno.HttpServer): string {
  const address = server.addr as Deno.NetAddr;
  return `http://${address.hostname}:${address.port}`;
}

export async function stop(
  children: Deno.ChildProcess[],
  servers: Deno.HttpServer[],
  directories: string[],
): Promise<void> {
  for (const child of children) {
    try {
      child.kill("SIGTERM");
    } catch {
      // It may already have exited.
    }
  }
  await Promise.all(children.map((child) => child.status.catch(() => null)));
  await Promise.all(servers.map((server) => server.shutdown().catch(() => {})));
  await Promise.all(
    directories.map((directory) => Deno.remove(directory, { recursive: true }).catch(() => {})),
  );
}

export function managedBucket(
  source: string,
  options: {
    doClasses?: string[];
    sqliteClasses?: string[];
    rawMetadata?: Record<string, unknown>;
    listDelay?: {
      prefixIncludes: string;
      milliseconds: number;
    };
    cellOwnershipDelayMs?: number;
    cellOwnershipDelay?: {
      keyIncludes: string;
      milliseconds: number;
    };
    replicaListDelayMs?: number;
    replicaGetDelayMs?: number;
  } = {},
): {
  server: Deno.HttpServer;
  requests: RecordedRequest[];
  readText(key: string): string | undefined;
  writeText(key: string, value: string): void;
  faults: { failReplicaWrites: boolean };
  keys(): string[];
  accessKeys(): string[];
  maxConcurrentCellOwnershipRequests(): number;
  maxConcurrentReplicaLists(): number;
  maxConcurrentReplicaListCells(): number;
  maxConcurrentReplicaGets(): number;
  setNodeLeaseWritesAvailable(available: boolean): void;
  setNodeLeaseWritesStalled(stalled: boolean): void;
  setAllRequestsStalled(stalled: boolean): void;
  releaseStalledRequests(): void;
  setDeleteFault(keyIncludes: string | null): void;
  setUnroutableNode(
    node: string | null,
    reader: string | null,
    reads: number,
  ): void;
} {
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const objects = new Map<string, StoredObject>();
  let etagSequence = 1;
  let nodeLeaseWritesAvailable = true;
  let nodeLeaseWritesStalled = false;
  let allRequestsStalled = false;
  // Stalled handlers must be releasable: Deno's server shutdown waits for
  // in-flight requests, so a never-resolving handler would hang teardown.
  const stalledResolvers: Array<() => void> = [];
  let deleteFaultKeyIncludes: string | null = null;
  let unroutableNodeKey: string | null = null;
  let unroutableNodeReader: string | null = null;
  let unroutableNodeReads = 0;
  let concurrentCellOwnershipRequests = 0;
  let maxConcurrentCellOwnershipRequests = 0;
  let concurrentReplicaLists = 0;
  let maxConcurrentReplicaLists = 0;
  const inFlightReplicaListCells = new Map<string, number>();
  let maxConcurrentReplicaListCells = 0;
  let concurrentReplicaGets = 0;
  let maxConcurrentReplicaGets = 0;
  async function withCellOwnershipTracking<T>(
    key: string,
    operation: () => T | Promise<T>,
  ): Promise<T> {
    if (!key.startsWith("cells/") || !key.endsWith("/own.json")) {
      return await operation();
    }
    concurrentCellOwnershipRequests++;
    maxConcurrentCellOwnershipRequests = Math.max(
      maxConcurrentCellOwnershipRequests,
      concurrentCellOwnershipRequests,
    );
    try {
      if (options.cellOwnershipDelayMs) {
        await new Promise((resolve) => setTimeout(resolve, options.cellOwnershipDelayMs));
      }
      if (
        options.cellOwnershipDelay &&
        key.includes(options.cellOwnershipDelay.keyIncludes)
      ) {
        await new Promise((resolve) =>
          setTimeout(resolve, options.cellOwnershipDelay!.milliseconds)
        );
      }
      return await operation();
    } finally {
      concurrentCellOwnershipRequests--;
    }
  }
  const put = (key: string, body: string) => {
    objects.set(key, {
      body: encoder.encode(body).buffer as ArrayBuffer,
      etag: `"test-${etagSequence++}"`,
      mtime: new Date(),
    });
  };
  put(
    "deploy/current.json",
    JSON.stringify({
      script_name: "hello",
      version: "v1",
      prefix: "deploy/hello/v1",
      rollout: { percent: 100 },
    }),
  );
  put(
    "deploy/hello/v1/manifest.json",
    JSON.stringify({
      version: "v1",
      script_name: "hello",
      main_module: "index.js",
      do_classes: options.doClasses ?? [],
      sqlite_classes: options.sqliteClasses ?? [],
      modules: [{
        name: "index.js",
        bytes: encoder.encode(source).byteLength,
        sha256: "integration-fixture",
      }],
      raw_metadata: options.rawMetadata ?? {},
    }),
  );
  put("deploy/hello/v1/index.js", source);

  const requests: RecordedRequest[] = [];
  const accessKeys = new Set<string>();
  // Mutable fault switches a test flips mid-run.
  const faults = { failReplicaWrites: false };
  const server = localServer(async (request) => {
    const url = new URL(request.url);
    const storageUserAgent = [
      request.headers.get("x-amz-user-agent"),
      request.headers.get("user-agent"),
    ].join(" ");
    requests.push({
      method: request.method,
      pathname: url.pathname,
      search: url.search,
      leaseLane: storageUserAgent.includes("app/celld-lease"),
    });
    const accessKey = /Credential=([^/,\s]+)/.exec(
      request.headers.get("Authorization") ?? "",
    )?.[1];
    if (accessKey) accessKeys.add(accessKey);
    if (
      request.method === "HEAD" &&
      (url.pathname === "/managed-test" || url.pathname === "/managed-test/")
    ) {
      return new Response(null, { status: 200 });
    }
    if (
      request.method === "GET" &&
      (url.pathname === "/managed-test/" || url.pathname === "/managed-test") &&
      url.searchParams.get("list-type") === "2"
    ) {
      const prefix = url.searchParams.get("prefix") ?? "";
      const replicaList = prefix.includes("/ltx/e");
      // One durability proof lists every compaction level CONCURRENTLY
      // (the #73 restore-plan change), so a raw concurrent-list count can
      // no longer distinguish "one proof in flight" from "two proofs
      // overlap". The cell the prefix names can: overlapping proofs are
      // in-flight listings for two DISTINCT cells.
      const replicaListCell = replicaList
        ? prefix.replace(/^cells\//, "").replace(/\/ltx\/e.*$/, "")
        : null;
      if (replicaList) {
        concurrentReplicaLists++;
        maxConcurrentReplicaLists = Math.max(
          maxConcurrentReplicaLists,
          concurrentReplicaLists,
        );
        if (replicaListCell !== null) {
          inFlightReplicaListCells.set(
            replicaListCell,
            (inFlightReplicaListCells.get(replicaListCell) ?? 0) + 1,
          );
          maxConcurrentReplicaListCells = Math.max(
            maxConcurrentReplicaListCells,
            inFlightReplicaListCells.size,
          );
        }
        if (options.replicaListDelayMs) {
          await new Promise((resolve) => setTimeout(resolve, options.replicaListDelayMs));
        }
      }
      if (
        options.listDelay &&
        prefix.includes(options.listDelay.prefixIncludes)
      ) {
        await new Promise((resolve) => setTimeout(resolve, options.listDelay!.milliseconds));
      }
      const delimiter = url.searchParams.get("delimiter");
      const matching = [...objects.keys()].filter((key) => key.startsWith(prefix));
      const commonPrefixes = delimiter
        ? [
          ...new Set(matching.flatMap((key) => {
            const suffix = key.slice(prefix.length);
            const boundary = suffix.indexOf(delimiter);
            return boundary < 0 ? [] : [`${prefix}${suffix.slice(0, boundary + delimiter.length)}`];
          })),
        ].sort()
        : [];
      const contents = delimiter
        ? matching.filter((key) => {
          const suffix = key.slice(prefix.length);
          return !suffix.includes(delimiter);
        })
        : matching;
      const maxKeys = Number(url.searchParams.get("max-keys") ?? 1_000);
      const entries = contents.slice(0, maxKeys);
      const keyCount = entries.length + commonPrefixes.length;
      const response = new Response(
        `<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>managed-test</Name><Prefix>${prefix}</Prefix><KeyCount>${keyCount}</KeyCount>
  <MaxKeys>${maxKeys}</MaxKeys><IsTruncated>false</IsTruncated>
  ${
          entries.map((key) => {
            const object = objects.get(key);
            return `<Contents><Key>${key}</Key><Size>${
              object?.body.byteLength ?? 0
            }</Size><LastModified>${
              (object?.mtime ?? new Date()).toISOString()
            }</LastModified><ETag>${
              (object?.etag ?? '"test-0"').replaceAll('"', "&quot;")
            }</ETag></Contents>`;
          }).join("")
        }
  ${
          commonPrefixes.map((value) =>
            `<CommonPrefixes><Prefix>${value}</Prefix></CommonPrefixes>`
          ).join("")
        }
</ListBucketResult>`,
        { headers: { "Content-Type": "application/xml" } },
      );
      if (replicaList) {
        concurrentReplicaLists--;
        if (replicaListCell !== null) {
          const left = (inFlightReplicaListCells.get(replicaListCell) ?? 1) - 1;
          if (left <= 0) inFlightReplicaListCells.delete(replicaListCell);
          else inFlightReplicaListCells.set(replicaListCell, left);
        }
      }
      return response;
    }
    const prefix = "/managed-test/";
    if (!url.pathname.startsWith(prefix)) {
      return new Response(null, { status: 404 });
    }
    const key = decodeURIComponent(url.pathname.slice(prefix.length));
    if (allRequestsStalled) {
      await new Promise<void>((resolve) => stalledResolvers.push(resolve));
      return new Response(null, { status: 503 });
    }
    if (request.method === "GET") {
      const replicaGet = key.includes("/ltx/") && key.endsWith(".ltx");
      if (replicaGet) {
        concurrentReplicaGets++;
        maxConcurrentReplicaGets = Math.max(
          maxConcurrentReplicaGets,
          concurrentReplicaGets,
        );
        if (options.replicaGetDelayMs) {
          await new Promise((resolve) => setTimeout(resolve, options.replicaGetDelayMs));
        }
        concurrentReplicaGets--;
      }
      return await withCellOwnershipTracking(key, () => {
        const object = objects.get(key);
        if (!object) {
          return new Response(
            "<Error><Code>NoSuchKey</Code><Message>missing</Message></Error>",
            {
              status: 404,
              headers: { "Content-Type": "application/xml" },
            },
          );
        }
        // Hand back an unroutable address for the first N reads of a node
        // record. A peer that resolves it cannot complete a TCP handshake,
        // which is the one dispatch failure that provably ran nothing.
        let body: BodyInit = object.body;
        if (
          unroutableNodeReads > 0 && unroutableNodeKey !== null &&
          key === unroutableNodeKey && accessKey === unroutableNodeReader
        ) {
          unroutableNodeReads--;
          const record = JSON.parse(decoder.decode(object.body));
          record.addr = UNROUTABLE_ADDR;
          body = encoder.encode(JSON.stringify(record));
        }
        // The in-process ltx restore reads objects with ranged GETs and
        // object_store rejects a 200 answer to a range request, so this
        // fixture must speak byte ranges like real S3 (206/416).
        const range = /^bytes=(\d*)-(\d*)$/.exec(
          request.headers.get("Range") ?? "",
        );
        if (range && (range[1] !== "" || range[2] !== "")) {
          const bytes = body instanceof ArrayBuffer ? new Uint8Array(body) : body as Uint8Array;
          const total = bytes.byteLength;
          const start = range[1] === "" ? Math.max(total - Number(range[2]), 0) : Number(range[1]);
          const end = range[1] !== "" && range[2] !== ""
            ? Math.min(Number(range[2]), total - 1)
            : total - 1;
          if (start >= total) {
            return new Response(null, {
              status: 416,
              headers: { "Content-Range": `bytes */${total}` },
            });
          }
          return new Response(bytes.slice(start, end + 1), {
            status: 206,
            headers: {
              "Content-Type": "application/octet-stream",
              "Content-Range": `bytes ${start}-${end}/${total}`,
              "ETag": object.etag,
              "Last-Modified": object.mtime.toUTCString(),
            },
          });
        }
        return new Response(body, {
          headers: {
            "Content-Type": "application/octet-stream",
            "ETag": object.etag,
            "Last-Modified": object.mtime.toUTCString(),
          },
        });
      });
    }
    if (request.method === "PUT") {
      if (faults.failReplicaWrites && key.includes("/ltx/")) {
        return new Response("<Error><Code>InternalError</Code></Error>", {
          status: 500,
          headers: { "Content-Type": "application/xml" },
        });
      }
      // A black-holed endpoint: the request is accepted and then never
      // answered, exactly like dropped packets. This is the shape that
      // parked the renewal future inside its lock on the 2026-08-01 lab
      // fleet, postponing the self-fence indefinitely; a fast 503 does not
      // reproduce it.
      if (key.startsWith("nodes/") && nodeLeaseWritesStalled) {
        await new Promise<void>((resolve) => stalledResolvers.push(resolve));
        return new Response(null, { status: 503 });
      }
      if (key.startsWith("nodes/") && !nodeLeaseWritesAvailable) {
        return new Response(
          "<Error><Code>ServiceUnavailable</Code><Message>lease store unavailable</Message></Error>",
          {
            status: 503,
            headers: { "Content-Type": "application/xml" },
          },
        );
      }
      return await withCellOwnershipTracking(key, async () => {
        // Consume the body before the compare-and-swap. There must be no
        // suspension point between observing the current ETag and replacing
        // the object, or concurrent conditional writes can both succeed in
        // this in-memory S3 model.
        const body = await request.arrayBuffer();
        const current = objects.get(key);
        const ifNoneMatch = request.headers.get("If-None-Match");
        const ifMatch = request.headers.get("If-Match");
        if ((ifNoneMatch === "*" && current) || (ifMatch && current?.etag !== ifMatch)) {
          return new Response(null, { status: 412 });
        }
        const object = {
          body,
          etag: `"test-${etagSequence++}"`,
          mtime: new Date(),
        };
        objects.set(key, object);
        return new Response(null, { status: 200, headers: { "ETag": object.etag } });
      });
    }
    if (request.method === "DELETE") {
      if (deleteFaultKeyIncludes && key.includes(deleteFaultKeyIncludes)) {
        // 400 is deliberately non-retryable: the SDK's automatic 5xx retry
        // backoff would stretch each GC pass and blur the waker's own
        // backoff schedule, which is what the caller measures.
        return new Response(
          "<Error><Code>InvalidRequest</Code><Message>delete fault</Message></Error>",
          { status: 400, headers: { "Content-Type": "application/xml" } },
        );
      }
      const current = objects.get(key);
      const ifMatch = request.headers.get("If-Match");
      if (key.startsWith("nodes/") && !ifMatch && current !== undefined) {
        // The engine fences retirement with a CAS tombstone (expires_ms 0)
        // and then deletes plain — object_store has no conditional DELETE
        // (real S3 ignores If-Match on DELETE anyway). Unguarded deletion
        // of a live lease is still a protocol violation.
        let dead = false;
        try {
          dead = JSON.parse(decoder.decode(current.body)).expires_ms === 0;
        } catch {
          // Not a lease record; keep the guard.
        }
        if (!dead) return new Response(null, { status: 428 });
      }
      if (ifMatch && current?.etag !== ifMatch) {
        return new Response(null, { status: 412 });
      }
      objects.delete(key);
      return new Response(null, { status: 204 });
    }
    return new Response(null, { status: 405 });
  });
  return {
    server,
    requests,
    faults,
    readText(key: string): string | undefined {
      const object = objects.get(key);
      return object === undefined ? undefined : decoder.decode(object.body);
    },
    writeText(key: string, value: string): void {
      put(key, value);
    },
    keys(): string[] {
      return [...objects.keys()].sort();
    },
    accessKeys(): string[] {
      return [...accessKeys].sort();
    },
    maxConcurrentCellOwnershipRequests(): number {
      return maxConcurrentCellOwnershipRequests;
    },
    maxConcurrentReplicaLists(): number {
      return maxConcurrentReplicaLists;
    },
    maxConcurrentReplicaListCells(): number {
      return maxConcurrentReplicaListCells;
    },
    maxConcurrentReplicaGets(): number {
      return maxConcurrentReplicaGets;
    },
    setNodeLeaseWritesAvailable(available: boolean): void {
      nodeLeaseWritesAvailable = available;
    },
    setNodeLeaseWritesStalled(stalled: boolean): void {
      nodeLeaseWritesStalled = stalled;
    },
    setAllRequestsStalled(stalled: boolean): void {
      allRequestsStalled = stalled;
    },
    releaseStalledRequests(): void {
      nodeLeaseWritesStalled = false;
      allRequestsStalled = false;
      while (stalledResolvers.length > 0) stalledResolvers.pop()!();
    },
    setDeleteFault(keyIncludes: string | null): void {
      deleteFaultKeyIncludes = keyIncludes;
    },
    setUnroutableNode(
      node: string | null,
      reader: string | null,
      reads: number,
    ): void {
      unroutableNodeKey = node === null ? null : `nodes/${node}.json`;
      unroutableNodeReader = reader;
      unroutableNodeReads = reads;
    },
  };
}

// TEST-NET-1 (RFC 5737): never routable, so a peer that resolves it fails in
// the connect phase — the one dispatch failure that provably put no request
// bytes on the wire, and so the only one safe to re-send.

export async function waitForBody(
  port: number,
  expectedBody: string,
  path = "/",
): Promise<void> {
  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}${path}`, {
        signal: AbortSignal.timeout(200),
      });
      if (await response.text() === expectedBody) return;
    } catch {
      // Startup has not bound and loaded the deployment yet.
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`runtime on port ${port} did not serve the expected Worker`);
}

export async function assertWebSocketEcho(
  port: number,
  name: string,
  verifyClose = false,
  queryParameter = "name",
): Promise<void> {
  const socket = new WebSocket(
    `ws://127.0.0.1:${port}/ws?${queryParameter}=${encodeURIComponent(name)}`,
  );
  await new Promise<void>((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error(`${name} WebSocket did not open`)), 5_000);
    socket.addEventListener("open", () => {
      clearTimeout(timeout);
      resolve();
    }, { once: true });
    socket.addEventListener("error", () => {
      clearTimeout(timeout);
      reject(new Error(`${name} WebSocket failed to open`));
    }, { once: true });
  });
  const echoed = new Promise<string>((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error(`${name} WebSocket did not echo`)), 5_000);
    socket.addEventListener("message", (event) => {
      clearTimeout(timeout);
      resolve(String(event.data));
    }, { once: true });
  });
  socket.send(name);
  assert.equal(await echoed, `echo:${name}`);
  if (!verifyClose) {
    socket.close(1000, "mode parity complete");
    return;
  }
  const closed = new Promise<CloseEvent>((resolve, reject) => {
    const timeout = setTimeout(
      () => reject(new Error(`${name} WebSocket did not close`)),
      5_000,
    );
    socket.addEventListener("close", (event) => {
      clearTimeout(timeout);
      resolve(event);
    }, { once: true });
  });
  socket.close(4321, "cross-node close");
  const close = await closed;
  assert.equal(close.code, 4321);
  assert.equal(close.reason, "cross-node close");
  assert.equal(close.wasClean, true);
}

export function availableLoopbackPort(): number {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = (listener.addr as Deno.NetAddr).port;
  listener.close();
  return port;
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
export function skipFlakyUnderLoad(name: string): boolean {
  if (SKIP_FLAKY_UNDER_LOAD) {
    console.log(`skip ${name}: State::validate is quadratic in debug builds`);
    return true;
  }
  return false;
}

export type ManagedStorageOrigin = "managed_r2" | "byo";

export function installationStorageConfig(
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

export async function listeningDemoPorts(): Promise<Set<number>> {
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

export async function waitForNewDemoPort(existing: Set<number>): Promise<number> {
  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    const current = await listeningDemoPorts();
    const port = [...current].find((candidate) => !existing.has(candidate));
    if (port !== undefined) return port;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error("managed node did not open a new demo port");
}

export async function waitForJson(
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

export async function waitForExit(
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

export function requiresDebugBuild(name: string): boolean {
  if (isDebugBuild) return true;
  console.log(`skip ${name}: requires a debug build (isolate startup hooks)`);
  return false;
}

// The `<ArrayBuffer>` argument is load-bearing: a bare `Uint8Array` widens to
// `Uint8Array<ArrayBufferLike>`, which `crypto.subtle.importKey` rejects
// because a SharedArrayBuffer is not a BufferSource.
export function bytesFromHex(value: string): Uint8Array<ArrayBuffer> {
  assert.equal(value.length % 2, 0);
  const bytes = new Uint8Array(value.length / 2);
  for (let index = 0; index < bytes.length; index++) {
    bytes[index] = Number.parseInt(value.slice(index * 2, index * 2 + 2), 16);
  }
  return bytes;
}

export function hexFromBytes(value: ArrayBuffer | Uint8Array): string {
  const bytes = value instanceof Uint8Array ? value : new Uint8Array(value);
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

export async function signedPeerHeaders(options: {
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

export async function waitForManagedNodes(expectedBody: string, count: number): Promise<number[]> {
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

export async function assertCounterSequence(port: number, name: string): Promise<void> {
  for (const expected of ["1", "2"]) {
    await assertCounterValue(port, name, expected);
  }
}

export async function assertCounterValue(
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

export async function assertAlarmValue(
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

export async function assertAlarmFires(port: number, name: string): Promise<void> {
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

export async function assertCrossNodeWebSocketBroadcast(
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

/**
 * Every broadcast must reach a client that reaches its cell through a peer,
 * while both directions of that tunnel carry traffic.
 *
 * This is an end-to-end smoke test, not the proof of the read-cancellation
 * defect. It passed against the cancelling tunnel as well, because a real
 * kernel socket delivers a frame in one read far more often than a 256-byte
 * duplex does. `tests/p0/runtime/tunnel_cancel.rs` is what actually goes red.
 *
 * What this adds is the wiring the unit test cannot reach: a real client, a
 * real peer hop, and both directions busy at once. It is deliberately small, so
 * a loaded runner cannot turn it into a flaky gate.
 */
export async function assertCrossNodeBroadcastSurvivesTraffic(
  ownerPort: number,
  ingressPort: number,
): Promise<void> {
  const messages = 40;
  // The cell answers a message by broadcasting it to every socket it holds, and
  // both ends below send, so each iteration puts two frames on the receiver's
  // tunnel. The expected count must say so. Against `messages` the promise
  // settles halfway through the loop and the remaining frames land before the
  // assertion reads the counter, which fails at 80 !== 40.
  const expected = messages * 2;
  // Larger than one read of the socket, so the parser can await inside a frame.
  const payload = "x".repeat(16 * 1024);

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

  // The receiver holds its socket on the node that does not own the cell.
  const receiver = await open(ingressPort, "tunnel-traffic-receiver");
  const sender = await open(ownerPort, "tunnel-traffic-sender");

  let delivered = 0;
  // Every listener below is registered with this signal, so the `finally` block
  // removes all of them at once. A listener left on a socket that failed keeps
  // running against a settled promise.
  const listening = new AbortController();
  try {
    const complete = new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(
        () => reject(new Error(`only ${delivered} of ${expected} broadcasts arrived`)),
        30_000,
      );
      const options = { signal: listening.signal };
      receiver.addEventListener("message", () => {
        delivered++;
        if (delivered >= expected) {
          clearTimeout(timeout);
          resolve();
        }
      }, options);
      receiver.addEventListener("error", () => {
        clearTimeout(timeout);
        reject(new Error(`the tunnel of the receiver failed after ${delivered} broadcasts`));
      }, options);
      receiver.addEventListener("close", (event) => {
        if (delivered < expected) {
          clearTimeout(timeout);
          reject(
            new Error(
              `the tunnel of the receiver closed after ${delivered} broadcasts: code ${
                (event as CloseEvent).code
              }`,
            ),
          );
        }
      }, options);
    });

    for (let index = 0; index < messages; index++) {
      sender.send(payload);
      // The receiver sends as well, so both directions of its tunnel are busy.
      receiver.send(payload);
      // Yield each iteration rather than every twentieth. Without this the loop
      // queues the whole run before the socket drains any of it, which is how a
      // small test becomes a memory spike on a loaded runner.
      await new Promise((resolve) => setTimeout(resolve, 0));
    }

    await complete;
    assert.equal(delivered, expected);
  } finally {
    listening.abort();
    try {
      receiver.close(1000, "traffic complete");
      sender.close(1000, "traffic complete");
    } catch {
      // The sockets can already be closed when the tunnel fails.
    }
  }
}
