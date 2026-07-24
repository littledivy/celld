import assert from "node:assert/strict";

const binary = Deno.args[0];
if (!binary) throw new Error("usage: runtime_modes.ts /path/to/celld");

interface RecordedRequest {
  method: string;
  pathname: string;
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

async function stop(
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
  const child = new Deno.Command(binary, {
    args: [
      "--no-control-plane",
      "--bucket",
      "s3://standalone-test",
      "--endpoint",
      origin(bucket),
      "--script",
      "hello",
      "--listen",
      "127.0.0.1:0",
    ],
    env: {
      CELLD_CONFIG_DIR: configDirectory,
      CELLD_CONTROL_URL: origin(control),
      AWS_ACCESS_KEY_ID: "standalone-access",
      AWS_SECRET_ACCESS_KEY: "standalone-secret",
      AWS_REGION: "us-east-1",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "error",
    },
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
      "--no-control-plane must never contact the configured control origin",
    );
  } finally {
    await stop([child], [control, bucket], [configDirectory]);
  }
}

interface StoredObject {
  body: ArrayBuffer;
  etag: string;
}

function managedBucket(source: string): {
  server: Deno.HttpServer;
  requests: RecordedRequest[];
} {
  const encoder = new TextEncoder();
  const objects = new Map<string, StoredObject>();
  let etagSequence = 1;
  const put = (key: string, body: string) => {
    objects.set(key, {
      body: encoder.encode(body).buffer as ArrayBuffer,
      etag: `"test-${etagSequence++}"`,
    });
  };
  put(
    "deploy/hello/current.json",
    JSON.stringify({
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
      do_classes: [],
      sqlite_classes: [],
      modules: [{
        name: "index.js",
        bytes: encoder.encode(source).byteLength,
        sha256: "integration-fixture",
      }],
      raw_metadata: {},
    }),
  );
  put("deploy/hello/v1/index.js", source);

  const requests: RecordedRequest[] = [];
  const server = localServer(async (request) => {
    const url = new URL(request.url);
    requests.push({ method: request.method, pathname: url.pathname });
    if (
      request.method === "HEAD" &&
      (url.pathname === "/managed-test" || url.pathname === "/managed-test/")
    ) {
      return new Response(null, { status: 200 });
    }
    const prefix = "/managed-test/";
    if (!url.pathname.startsWith(prefix)) {
      return new Response(null, { status: 404 });
    }
    const key = decodeURIComponent(url.pathname.slice(prefix.length));
    if (request.method === "GET") {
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
      return new Response(object.body, {
        headers: {
          "Content-Type": "application/octet-stream",
          "ETag": object.etag,
        },
      });
    }
    if (request.method === "PUT") {
      const current = objects.get(key);
      const ifNoneMatch = request.headers.get("If-None-Match");
      const ifMatch = request.headers.get("If-Match");
      if ((ifNoneMatch === "*" && current) || (ifMatch && current?.etag !== ifMatch)) {
        return new Response(null, { status: 412 });
      }
      const object = {
        body: await request.arrayBuffer(),
        etag: `"test-${etagSequence++}"`,
      };
      objects.set(key, object);
      return new Response(null, { status: 200, headers: { "ETag": object.etag } });
    }
    return new Response(null, { status: 405 });
  });
  return { server, requests };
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
    LITESTREAM_BIN: "true",
    CELLS_WORKERS: "1",
    CELLS_TTL_MS: "60000",
    CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
    AWS_EC2_METADATA_DISABLED: "true",
    RUST_LOG: "error",
  };
  const children: Deno.ChildProcess[] = [];
  try {
    children.push(
      new Deno.Command(binary, {
        env: environment,
        stdout: "null",
        stderr: "inherit",
      }).spawn(),
    );
    const first = await waitForManagedNodes(uniqueBody, 1);
    children.push(
      new Deno.Command(binary, {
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
        request.pathname.endsWith("/deploy/hello/current.json")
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

await standaloneNeverContactsControlPlane();
await twoCachedManagedNodesStartWhileControlIsUnavailable();
console.log("CMCP/standalone runtime mode matrix passed");
