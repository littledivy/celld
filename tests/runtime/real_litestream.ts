import assert from "node:assert/strict";

Deno.env.set("NO_COLOR", "1");

const celld = Deno.args[0];
const litestream = Deno.args[1];
if (!celld || !litestream) {
  throw new Error("usage: real_litestream.ts /path/to/celld /path/to/litestream");
}
const expectedLitestreamVersion = "v0.5.15";

interface StoredObject {
  body: Uint8Array;
  etag: string;
  lastModified: Date;
  metadata: Record<string, string>;
}

function xml(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&apos;");
}

function localServer(
  handler: (request: Request) => Response | Promise<Response>,
): Deno.HttpServer {
  return Deno.serve({
    hostname: "127.0.0.1",
    port: 0,
    onListen() {},
  }, handler);
}

function origin(server: Deno.HttpServer): string {
  const address = server.addr as Deno.NetAddr;
  return `http://${address.hostname}:${address.port}`;
}

class S3Fixture {
  readonly objects = new Map<string, StoredObject>();
  readonly requests: Array<{ method: string; key: string; search: string }> = [];
  readonly server: Deno.HttpServer;
  replicationPutAttempts = 0;
  failedReplicationPuts = 0;
  replicationFailuresRemaining = 0;
  corruptReplicationPuts = false;
  #etag = 0;
  #delayNextReplicationPut = false;
  #delayedKey: Promise<string> | undefined;
  #resolveDelayedKey: ((key: string) => void) | undefined;
  #releaseDelayedPut: (() => void) | undefined;
  #delayedPutRelease: Promise<void> | undefined;

  constructor() {
    this.server = localServer((request) => this.fetch(request));
  }

  putText(key: string, value: string): void {
    this.put(key, new TextEncoder().encode(value));
  }

  put(key: string, body: Uint8Array, metadata: Record<string, string> = {}): void {
    this.objects.set(key, {
      body,
      etag: `"fixture-${++this.#etag}"`,
      lastModified: new Date(),
      metadata,
    });
  }

  replicationKeys(): string[] {
    return [...this.objects.keys()].filter((key) =>
      key.includes("/ltx/") && /\/\d{4}\/[0-9a-f]+-[0-9a-f]+\.ltx$/.test(key)
    ).sort();
  }

  delayNextReplicationPut(): void {
    assert.equal(this.#delayedKey, undefined, "only one delayed PUT may be armed");
    this.#delayNextReplicationPut = true;
    this.#delayedKey = new Promise((resolve) => {
      this.#resolveDelayedKey = resolve;
    });
    this.#delayedPutRelease = new Promise((resolve) => {
      this.#releaseDelayedPut = resolve;
    });
  }

  waitForDelayedReplicationPut(): Promise<string> {
    assert.ok(this.#delayedKey, "a delayed PUT must be armed first");
    return this.#delayedKey;
  }

  releaseDelayedReplicationPut(): void {
    this.#releaseDelayedPut?.();
    this.#releaseDelayedPut = undefined;
  }

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const bucketPath = "/managed-test";
    const isBucket = url.pathname === bucketPath || url.pathname === `${bucketPath}/`;
    const key = url.pathname.startsWith(`${bucketPath}/`)
      ? decodeURIComponent(url.pathname.slice(bucketPath.length + 1))
      : "";
    this.requests.push({ method: request.method, key, search: url.search });

    if (request.method === "HEAD" && isBucket) {
      return new Response(null, { status: 200 });
    }
    if (request.method === "GET" && isBucket && url.searchParams.get("list-type") === "2") {
      return this.list(url);
    }
    if (!url.pathname.startsWith(`${bucketPath}/`)) {
      return this.error("NoSuchBucket", 404);
    }

    if (request.method === "PUT") {
      const isReplication = this.isReplicationKey(key);
      if (isReplication) {
        this.replicationPutAttempts++;
        if (this.replicationFailuresRemaining > 0) {
          this.replicationFailuresRemaining--;
          this.failedReplicationPuts++;
          return this.error("ServiceUnavailable", 503);
        }
      }
      const current = this.objects.get(key);
      if (
        (request.headers.get("If-None-Match") === "*" && current) ||
        (request.headers.has("If-Match") &&
          request.headers.get("If-Match") !== current?.etag)
      ) {
        return this.error("PreconditionFailed", 412);
      }
      const metadata: Record<string, string> = {};
      for (const [name, value] of request.headers) {
        if (name.startsWith("x-amz-meta-")) {
          metadata[name.slice("x-amz-meta-".length)] = value;
        }
      }
      let body = new Uint8Array(await request.arrayBuffer());
      if (isReplication && this.#delayNextReplicationPut) {
        this.#delayNextReplicationPut = false;
        this.#resolveDelayedKey?.(key);
        this.#resolveDelayedKey = undefined;
        await this.#delayedPutRelease;
        this.#delayedPutRelease = undefined;
      }
      if (isReplication && this.corruptReplicationPuts) {
        body = body.slice(0, Math.floor(body.byteLength / 2));
      }
      this.put(key, body, metadata);
      return new Response(null, {
        status: 200,
        headers: { ETag: this.objects.get(key)!.etag },
      });
    }

    const object = this.objects.get(key);
    if (!object) return this.error("NoSuchKey", 404);

    if (request.method === "HEAD") {
      return new Response(null, { headers: this.objectHeaders(object) });
    }
    if (request.method === "GET") {
      const range = request.headers.get("Range");
      if (!range) {
        return new Response(object.body.slice().buffer as ArrayBuffer, {
          headers: this.objectHeaders(object),
        });
      }
      const match = /^bytes=(\d+)-(\d*)$/.exec(range);
      if (!match) return this.error("InvalidRange", 416);
      const start = Number(match[1]);
      const end = match[2] === ""
        ? object.body.byteLength - 1
        : Math.min(Number(match[2]), object.body.byteLength - 1);
      if (start > end || start >= object.body.byteLength) {
        return this.error("InvalidRange", 416);
      }
      const body = object.body.slice(start, end + 1);
      return new Response(body.buffer as ArrayBuffer, {
        status: 206,
        headers: {
          ...this.objectHeaders(object),
          "Content-Length": String(body.byteLength),
          "Content-Range": `bytes ${start}-${end}/${object.body.byteLength}`,
        },
      });
    }
    return this.error("MethodNotAllowed", 405);
  }

  isReplicationKey(key: string): boolean {
    return key.includes("/ltx/") && /\/\d{4}\/[0-9a-f]+-[0-9a-f]+\.ltx$/.test(key);
  }

  list(url: URL): Response {
    const prefix = url.searchParams.get("prefix") ?? "";
    const delimiter = url.searchParams.get("delimiter");
    const matching = [...this.objects.keys()].filter((key) => key.startsWith(prefix)).sort();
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
      ? matching.filter((key) => !key.slice(prefix.length).includes(delimiter))
      : matching;
    return new Response(
      `<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>managed-test</Name>
  <Prefix>${xml(prefix)}</Prefix>
  <KeyCount>${contents.length + commonPrefixes.length}</KeyCount>
  <MaxKeys>1000</MaxKeys>
  <IsTruncated>false</IsTruncated>
  ${
        contents.map((key) => {
          const object = this.objects.get(key)!;
          return `<Contents><Key>${
            xml(key)
          }</Key><LastModified>${object.lastModified.toISOString()}</LastModified><ETag>${
            xml(object.etag)
          }</ETag><Size>${object.body.byteLength}</Size><StorageClass>STANDARD</StorageClass></Contents>`;
        }).join("")
      }
  ${
        commonPrefixes.map((value) =>
          `<CommonPrefixes><Prefix>${xml(value)}</Prefix></CommonPrefixes>`
        ).join("")
      }
</ListBucketResult>`,
      { headers: { "Content-Type": "application/xml" } },
    );
  }

  objectHeaders(object: StoredObject): HeadersInit {
    const headers: Record<string, string> = {
      "Accept-Ranges": "bytes",
      "Content-Length": String(object.body.byteLength),
      "Content-Type": "application/octet-stream",
      ETag: object.etag,
      "Last-Modified": object.lastModified.toUTCString(),
    };
    for (const [name, value] of Object.entries(object.metadata)) {
      headers[`x-amz-meta-${name}`] = value;
    }
    return headers;
  }

  error(code: string, status: number): Response {
    return new Response(
      `<Error><Code>${code}</Code><Message>${code}</Message></Error>`,
      { status, headers: { "Content-Type": "application/xml" } },
    );
  }
}

function availablePort(): number {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = (listener.addr as Deno.NetAddr).port;
  listener.close();
  return port;
}

async function waitForBody(port: number, path: string, expected: string): Promise<void> {
  // CI-generous: real Litestream restore under load is far slower than local,
  // and a too-tight budget reads as a wrong-value failure once the last poll
  // lands on a transient body. The per-request timeout is loose for the same
  // reason. On failure, report BOTH status and body — a bare body is ambiguous.
  const deadline = Date.now() + 45_000;
  let observed = "";
  let status = 0;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}${path}`, {
        signal: AbortSignal.timeout(4_000),
      });
      status = response.status;
      observed = await response.text();
      if (status === 200 && observed === expected) return;
    } catch {
      // The process may still be starting.
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(
    `runtime did not return ${JSON.stringify(expected)} at ${path}; ` +
      `last status ${status} body ${JSON.stringify(observed)}`,
  );
}

async function waitForReplication(
  s3: S3Fixture,
  predicate: (key: string) => boolean = () => true,
): Promise<string> {
  const deadline = Date.now() + 45_000;
  while (Date.now() < deadline) {
    const key = s3.replicationKeys().find(predicate);
    if (key) return key;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error("real Litestream did not commit an LTX object");
}

async function within<T>(promise: Promise<T>, milliseconds: number, message: string): Promise<T> {
  let timeout: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_, reject) => {
        timeout = setTimeout(() => reject(new Error(message)), milliseconds);
      }),
    ]);
  } finally {
    if (timeout !== undefined) clearTimeout(timeout);
  }
}

function startCelld(
  s3: S3Fixture,
  runtime: string,
  node: string,
  port: number,
): Deno.ChildProcess {
  return new Deno.Command(celld, {
    args: [
      "--bucket",
      "s3://managed-test",
      "--endpoint",
      origin(s3.server),
      "--listen",
      `127.0.0.1:${port}`,
    ],
    env: {
      TMPDIR: runtime,
      LITESTREAM_BIN: litestream,
      CELLD_REPLICATOR: "litestream",
      CELLD_NODE: node,
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "1000",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
      AWS_ACCESS_KEY_ID: "fixture-access",
      AWS_SECRET_ACCESS_KEY: "fixture-secret",
      AWS_REGION: "auto",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "info",
    },
    stdout: "null",
    stderr: "inherit",
  }).spawn();
}

async function stopChild(child: Deno.ChildProcess): Promise<void> {
  try {
    child.kill("SIGKILL");
  } catch {
    // It may already have exited.
  }
  await child.status.catch(() => null);
}

function replicationFixture(): S3Fixture {
  const source = `
    export class Counter {
      constructor(state) { this.storage = state.storage; }
      async fetch() {
        const value = (await this.storage.get("value") ?? 0) + 1;
        await this.storage.put("value", value);
        return new Response(String(value));
      }
    }
    export default {
      fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/counter") {
          const id = env.COUNTER.idFromName(url.searchParams.get("name") ?? "default");
          return env.COUNTER.get(id).fetch(request);
        }
        return new Response("ready");
      }
    };`;
  const s3 = new S3Fixture();
  const encoder = new TextEncoder();
  s3.putText(
    "deploy/current.json",
    JSON.stringify({
      script_name: "hello",
      version: "v1",
      prefix: "deploy/hello/v1",
      rollout: { percent: 100 },
    }),
  );
  s3.putText(
    "deploy/hello/v1/manifest.json",
    JSON.stringify({
      version: "v1",
      script_name: "hello",
      main_module: "index.js",
      do_classes: ["Counter"],
      sqlite_classes: ["Counter"],
      modules: [{
        name: "index.js",
        bytes: encoder.encode(source).byteLength,
        sha256: "real-litestream-fixture",
      }],
      raw_metadata: {
        bindings: [{
          type: "durable_object_namespace",
          name: "COUNTER",
          class_name: "Counter",
        }],
      },
    }),
  );
  s3.putText("deploy/hello/v1/index.js", source);
  return s3;
}

async function realReplicationRestoresFreshNode(): Promise<void> {
  const s3 = replicationFixture();
  s3.replicationFailuresRemaining = 2;
  const firstRuntime = await Deno.makeTempDir({ prefix: "cells-real-litestream-first-" });
  const secondRuntime = await Deno.makeTempDir({ prefix: "cells-real-litestream-second-" });
  const port = availablePort();
  const first = startCelld(s3, firstRuntime, "real-litestream-first", port);
  let second: Deno.ChildProcess | undefined;
  try {
    await waitForBody(port, "/", "ready");
    await waitForBody(port, "/counter?name=real", "1");
    await waitForBody(port, "/counter?name=real", "2");
    await waitForReplication(s3);
    assert.equal(s3.failedReplicationPuts, 2);
    assert.ok(
      s3.replicationPutAttempts >= 3,
      "real Litestream must retry transient upload failures",
    );
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    await stopChild(first);
    await new Promise((resolve) => setTimeout(resolve, 1_200));

    second = startCelld(s3, secondRuntime, "real-litestream-second", port);
    await waitForBody(port, "/", "ready");
    await waitForBody(port, "/counter?name=real", "3");
    assert.ok(s3.replicationKeys().length > 0);
  } finally {
    await stopChild(first);
    if (second) await stopChild(second);
    await s3.server.shutdown().catch(() => {});
    await Deno.remove(firstRuntime, { recursive: true }).catch(() => {});
    await Deno.remove(secondRuntime, { recursive: true }).catch(() => {});
  }
}

async function delayedStaleUploadCannotOverrideNewEpoch(): Promise<void> {
  const s3 = replicationFixture();
  s3.delayNextReplicationPut();
  const firstRuntime = await Deno.makeTempDir({ prefix: "cells-real-delay-first-" });
  const secondRuntime = await Deno.makeTempDir({ prefix: "cells-real-delay-second-" });
  const thirdRuntime = await Deno.makeTempDir({ prefix: "cells-real-delay-third-" });
  const port = availablePort();
  const first = startCelld(s3, firstRuntime, "real-delay-first", port);
  let second: Deno.ChildProcess | undefined;
  let third: Deno.ChildProcess | undefined;
  try {
    await waitForBody(port, "/", "ready");
    for (const expected of ["1", "2", "3", "4", "5"]) {
      await waitForBody(port, "/counter?name=delayed", expected);
    }
    const delayedKey = await within(
      s3.waitForDelayedReplicationPut(),
      10_000,
      "real Litestream did not begin the delayed upload",
    );
    assert.match(delayedKey, /\/e1\/db\.sqlite\//);
    await stopChild(first);
    await new Promise((resolve) => setTimeout(resolve, 1_200));

    second = startCelld(s3, secondRuntime, "real-delay-second", port);
    await waitForBody(port, "/", "ready");
    await waitForBody(port, "/counter?name=delayed", "1");

    s3.releaseDelayedReplicationPut();
    await waitForReplication(s3, (key) => key === delayedKey);
    const secondEpochKey = await waitForReplication(
      s3,
      (key) => key.includes("/e2/db.sqlite/"),
    );
    assert.notEqual(secondEpochKey, delayedKey);
    await stopChild(second);
    await new Promise((resolve) => setTimeout(resolve, 1_200));

    third = startCelld(s3, thirdRuntime, "real-delay-third", port);
    await waitForBody(port, "/", "ready");
    await waitForBody(port, "/counter?name=delayed", "2");
  } finally {
    s3.releaseDelayedReplicationPut();
    await stopChild(first);
    if (second) await stopChild(second);
    if (third) await stopChild(third);
    await s3.server.shutdown().catch(() => {});
    for (const runtime of [firstRuntime, secondRuntime, thirdRuntime]) {
      await Deno.remove(runtime, { recursive: true }).catch(() => {});
    }
  }
}

async function corruptUploadFailsClosedOnRestore(): Promise<void> {
  const s3 = replicationFixture();
  s3.corruptReplicationPuts = true;
  const firstRuntime = await Deno.makeTempDir({ prefix: "cells-real-corrupt-first-" });
  const secondRuntime = await Deno.makeTempDir({ prefix: "cells-real-corrupt-second-" });
  const port = availablePort();
  const first = startCelld(s3, firstRuntime, "real-corrupt-first", port);
  let second: Deno.ChildProcess | undefined;
  try {
    await waitForBody(port, "/", "ready");
    for (const expected of ["1", "2", "3"]) {
      await waitForBody(port, "/counter?name=corrupt", expected);
    }
    const corruptKey = await waitForReplication(s3);
    assert.ok(
      (s3.objects.get(corruptKey)?.body.byteLength ?? 0) > 0,
      "the fixture must store a non-empty truncated object",
    );
    await stopChild(first);
    await new Promise((resolve) => setTimeout(resolve, 1_200));

    second = startCelld(s3, secondRuntime, "real-corrupt-second", port);
    await waitForBody(port, "/", "ready");
    const response = await fetch(`http://127.0.0.1:${port}/counter?name=corrupt`, {
      signal: AbortSignal.timeout(10_000),
    });
    const body = await response.text();
    assert.equal(response.status, 500, body);
    assert.notEqual(body, "1", "corrupt replication must never activate empty state");
  } finally {
    await stopChild(first);
    if (second) await stopChild(second);
    await s3.server.shutdown().catch(() => {});
    await Deno.remove(firstRuntime, { recursive: true }).catch(() => {});
    await Deno.remove(secondRuntime, { recursive: true }).catch(() => {});
  }
}

async function assertPinnedLitestream(): Promise<void> {
  const result = await new Deno.Command(litestream, {
    args: ["version"],
    stdout: "piped",
    stderr: "piped",
  }).output();
  const output = new TextDecoder().decode(result.stdout).trim();
  assert.equal(result.success, true, new TextDecoder().decode(result.stderr));
  assert.equal(
    output,
    expectedLitestreamVersion,
    "the release gate must exercise the pinned production Litestream version",
  );
}

await assertPinnedLitestream();
await realReplicationRestoresFreshNode();
await delayedStaleUploadCannotOverrideNewEpoch();
await corruptUploadFailsClosedOnRestore();
console.log("real Litestream replication fault matrix passed");
