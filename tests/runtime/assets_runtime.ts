import assert from "node:assert/strict";
import { Miniflare } from "npm:miniflare@4.20260721.0";
import { handleAgentRequest } from "../../control-plane/agent.ts";
import { sha256 } from "../../control-plane/crypto.ts";
import { mintDeployToken } from "../../control-plane/deploy_auth.ts";
import { handleWranglerRequest } from "../../control-plane/wrangler.ts";

Deno.env.set("NO_COLOR", "1");

const celld = Deno.args[0];
if (!celld) {
  throw new Error("usage: assets_runtime.ts /path/to/celld");
}

interface StoredObject {
  body: Uint8Array;
  etag: string;
  modified: Date;
  metadata: Record<string, string>;
}

class S3Fixture {
  readonly objects = new Map<string, StoredObject>();
  readonly requests: Array<{ method: string; key: string }> = [];
  readonly server: Deno.HttpServer;
  #etag = 0;

  constructor() {
    this.server = Deno.serve({
      hostname: "127.0.0.1",
      port: 0,
      onListen() {},
    }, (request) => this.fetch(request));
  }

  origin(): string {
    const address = this.server.addr as Deno.NetAddr;
    return `http://${address.hostname}:${address.port}`;
  }

  putText(key: string, value: string): void {
    this.put(key, new TextEncoder().encode(value));
  }

  put(key: string, body: Uint8Array, metadata: Record<string, string> = {}): void {
    this.objects.set(key, {
      body: body.slice(),
      etag: `"fixture-${++this.#etag}"`,
      modified: new Date(),
      metadata,
    });
  }

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const bucketPath = "/managed-test";
    const bucket = url.pathname === bucketPath || url.pathname === `${bucketPath}/`;
    const key = url.pathname.startsWith(`${bucketPath}/`)
      ? decodeURIComponent(url.pathname.slice(bucketPath.length + 1))
      : "";
    this.requests.push({ method: request.method, key });

    if (request.method === "HEAD" && bucket) {
      return new Response(null, { status: 200 });
    }
    if (
      request.method === "GET" && bucket &&
      url.searchParams.get("list-type") === "2"
    ) {
      return this.list(url);
    }
    if (!url.pathname.startsWith(`${bucketPath}/`)) {
      return this.error("NoSuchBucket", 404);
    }
    if (request.method === "PUT") {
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
      this.put(key, new Uint8Array(await request.arrayBuffer()), metadata);
      return new Response(null, {
        status: 200,
        headers: { ETag: this.objects.get(key)!.etag },
      });
    }
    if (request.method === "DELETE") {
      this.objects.delete(key);
      return new Response(null, { status: 204 });
    }

    const object = this.objects.get(key);
    if (!object) return this.error("NoSuchKey", 404);
    if (request.method === "HEAD") {
      return new Response(null, { headers: this.headers(object) });
    }
    if (request.method === "GET") {
      return new Response(object.body.slice().buffer as ArrayBuffer, {
        headers: this.headers(object),
      });
    }
    return this.error("MethodNotAllowed", 405);
  }

  list(url: URL): Response {
    const prefix = url.searchParams.get("prefix") ?? "";
    const delimiter = url.searchParams.get("delimiter");
    const matching = [...this.objects.keys()]
      .filter((key) => key.startsWith(prefix))
      .sort();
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
    const xml = (value: string) =>
      value.replaceAll("&", "&amp;").replaceAll("<", "&lt;")
        .replaceAll(">", "&gt;").replaceAll('"', "&quot;");
    return new Response(
      `<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">
  <Name>managed-test</Name><Prefix>${xml(prefix)}</Prefix>
  <KeyCount>${contents.length + commonPrefixes.length}</KeyCount>
  <MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated>
  ${
        contents.map((key) => {
          const object = this.objects.get(key)!;
          return `<Contents><Key>${
            xml(key)
          }</Key><LastModified>${object.modified.toISOString()}</LastModified><ETag>${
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

  headers(object: StoredObject): HeadersInit {
    const headers: Record<string, string> = {
      "Content-Length": String(object.body.byteLength),
      "Content-Type": "application/octet-stream",
      ETag: object.etag,
      "Last-Modified": object.modified.toUTCString(),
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

async function waitFor(
  check: () => Promise<boolean>,
  message: string,
  timeoutMs = 20_000,
): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      if (await check()) return;
    } catch {
      // The child or socket may still be starting.
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error(message);
}

async function stop(child: Deno.ChildProcess | undefined): Promise<void> {
  if (!child) return;
  try {
    child.kill("SIGTERM");
  } catch {
    // It may already have exited.
  }
  await child.status.catch(() => null);
}

async function database(): Promise<{ miniflare: Miniflare; db: D1Database }> {
  const miniflare = new Miniflare({
    compatibilityDate: "2026-07-24",
    modules: true,
    script: "export default { fetch() { return new Response('ok'); } }",
    d1Databases: { DB: `assets-runtime-${crypto.randomUUID()}` },
  });
  const db = await miniflare.getD1Database("DB");
  const migrations = [];
  for await (const entry of Deno.readDir(new URL("../../migrations", import.meta.url))) {
    if (entry.isFile && /^\d{4}_.+\.sql$/.test(entry.name)) {
      migrations.push(entry.name);
    }
  }
  migrations.sort();
  for (const migration of migrations) {
    const sql = await Deno.readTextFile(
      new URL(`../../migrations/${migration}`, import.meta.url),
    );
    for (
      const statement of sql.replace(/^--.*$/gm, "").split(";")
        .map((value) => value.trim()).filter(Boolean)
    ) {
      await db.prepare(statement).run();
    }
  }
  return { miniflare, db };
}

function seedBootstrap(s3: S3Fixture): void {
  const source = `export default {
    fetch() { return new Response("bootstrap"); }
  };`;
  s3.putText(
    "deploy/current.json",
    JSON.stringify({
      script_name: "bootstrap",
      version: "v1",
      prefix: "deploy/bootstrap/v1",
      rollout: { percent: 100 },
    }),
  );
  s3.putText(
    "deploy/bootstrap/v1/manifest.json",
    JSON.stringify({
      schema_version: 1,
      version: "v1",
      script_name: "bootstrap",
      main_module: "index.js",
      do_classes: [],
      sqlite_classes: [],
      modules: [{
        name: "index.js",
        bytes: new TextEncoder().encode(source).byteLength,
        sha256: "fixture",
      }],
      raw_metadata: {},
    }),
  );
  s3.putText("deploy/bootstrap/v1/index.js", source);
}

function startCelld(
  configDirectory: string,
  runtimeDirectory: string,
  cacheDirectory: string,
  port: number,
): { child: Deno.ChildProcess; output: Promise<string> } {
  const child = new Deno.Command(celld, {
    args: ["--control-plane", "--listen", `127.0.0.1:${port}`],
    env: {
      CELLD_CONFIG_DIR: configDirectory,
      TMPDIR: runtimeDirectory,
      CELLD_ASSET_CACHE_DIR: cacheDirectory,
      LITESTREAM_BIN: Deno.env.get("CELLD_TEST_LITESTREAM_BIN") ?? "true",
      CELLD_REPLICATOR: "litestream",
      CELLD_NODE: `assets-e2e-${crypto.randomUUID()}`,
      CELLD_WORKERS: "1",
      CELLD_TTL_MS: "1000",
      CELLD_CLOUD_RESTART_ON_DEPLOY: "off",
      AWS_EC2_METADATA_DISABLED: "true",
      RUST_LOG: "celld=info",
    },
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const output = Promise.all([
    new Response(child.stdout).text(),
    new Response(child.stderr).text(),
  ]).then((parts) => parts.join("\n"));
  return { child, output };
}

const s3 = new S3Fixture();
seedBootstrap(s3);
const { miniflare, db } = await database();
const installationToken = "assets-runtime-agent-token";
const sessionSecret = "assets-runtime-session-secret";
const sockets = new Set<WebSocket>();
let presenceReady!: () => void;
let nextPresence = new Promise<void>((resolve) => presenceReady = resolve);
const artifacts = new Map<string, Uint8Array>();
const env = {
  DB: db,
  SESSION_SECRET: sessionSecret,
  ARTIFACTS: {
    async put(key: string, value: unknown) {
      const bytes = value instanceof Uint8Array
        ? value.slice()
        : new Uint8Array(await new Response(value as BodyInit).arrayBuffer());
      artifacts.set(key, bytes);
      return { size: bytes.byteLength } as R2Object;
    },
    get(key: string) {
      const bytes = artifacts.get(key);
      return Promise.resolve(
        bytes
          ? {
            body: new Response(bytes.slice()).body,
            size: bytes.byteLength,
          } as R2ObjectBody
          : null,
      );
    },
    delete(key: string) {
      artifacts.delete(key);
      return Promise.resolve();
    },
  },
  FLEET_PRESENCE: {
    idFromName: () => ({}) as DurableObjectId,
    get: () => ({
      fetch(_url: string, init?: RequestInit) {
        const message = typeof init?.body === "string"
          ? init.body
          : JSON.stringify({ type: "deployment" });
        for (const socket of sockets) {
          if (socket.readyState === WebSocket.OPEN) socket.send(message);
        }
        return Response.json({ ok: true });
      },
    }),
  },
} as unknown as Env;

await db.batch([
  db.prepare(
    `INSERT INTO users (
       id, google_sub, email, email_verified, created_at, updated_at
     ) VALUES ('user-assets', 'google-assets', 'assets@example.com', 1, 1, 1)`,
  ),
  db.prepare(
    `INSERT INTO fleets (id, owner_user_id, name, created_at)
     VALUES ('fleet-assets', 'user-assets', 'Assets fleet', 1)`,
  ),
  db.prepare(
    `INSERT INTO environments (id, fleet_id, slug, created_at)
     VALUES ('environment-assets', 'fleet-assets', 'prod', 1)`,
  ),
  db.prepare(
    `INSERT INTO instances (
       id, fleet_id, environment_id, name, version, platform, token_hash,
       credential_status, credential_version, capabilities_json, created_at,
       connected_at, last_seen_at
     ) VALUES (
       'instance-assets', 'fleet-assets', 'environment-assets', 'assets node',
       'test', 'test', ?, 'active', 1, '["assets-v1"]', 1, 1, 1
     )`,
  ).bind(await sha256(installationToken)),
]);

let apiServer: Deno.HttpServer | undefined;
let child: Deno.ChildProcess | undefined;
let childOutput: Promise<string> | undefined;
let temp = "";
try {
  apiServer = Deno.serve({
    hostname: "127.0.0.1",
    port: 0,
    onListen() {},
  }, async (request) => {
    const url = new URL(request.url);
    if (
      url.pathname === "/api/agent/presence" &&
      request.headers.get("Upgrade")?.toLowerCase() === "websocket"
    ) {
      assert.equal(
        request.headers.get("Authorization"),
        `Bearer ${installationToken}`,
      );
      assert.match(request.headers.get("X-Cells-Capabilities") ?? "", /assets-v1/);
      const { socket, response } = Deno.upgradeWebSocket(request);
      socket.onopen = () => {
        sockets.add(socket);
        presenceReady();
      };
      socket.onclose = () => sockets.delete(socket);
      return response;
    }
    return await handleAgentRequest(request, env) ??
      await handleWranglerRequest(request, env) ??
      new Response("not found", { status: 404 });
  });
  const apiAddress = apiServer.addr as Deno.NetAddr;
  const apiOrigin = `http://${apiAddress.hostname}:${apiAddress.port}`;

  temp = await Deno.makeTempDir({ prefix: "celld-assets-runtime-" });
  const configDirectory = `${temp}/config`;
  const runtimeDirectory = `${temp}/runtime`;
  const cacheDirectory = `${temp}/cache`;
  const project = `${temp}/project`;
  await Deno.mkdir(`${project}/src`, { recursive: true });
  await Deno.mkdir(`${project}/dist/assets`, { recursive: true });
  await Deno.mkdir(configDirectory, { recursive: true });
  await Deno.mkdir(runtimeDirectory, { recursive: true });
  await Deno.writeTextFile(
    `${configDirectory}/cloud.json`,
    JSON.stringify({
      version: 1,
      installation_id: "instance-assets",
      installation_token: installationToken,
      credential_version: 1,
      fleet_id: "fleet-assets",
      environment_id: "environment-assets",
      control_url: apiOrigin,
      environment: "prod",
      script_name: "bootstrap",
      storage: {
        bucket: "managed-test",
        endpoint: s3.origin(),
        region: "auto",
        access_key_id: "fixture-access",
        secret_access_key: "fixture-secret",
      },
    }),
  );
  const page = "<!doctype html><main>real Wrangler to real celld</main>";
  const app = "document.querySelector('main').dataset.ready='yes';";
  await Deno.writeTextFile(`${project}/dist/index.html`, page);
  await Deno.writeTextFile(`${project}/dist/assets/app.js`, app);
  await Deno.writeTextFile(
    `${project}/dist/_headers`,
    `/*
  X-Site: celld
/assets/*
  Cache-Control: public, max-age=31536000, immutable
  X-Asset-Path: :splat
`,
  );
  await Deno.writeTextFile(
    `${project}/dist/_redirects`,
    `/old/:name /assets/:name 302
/proxy /index.html 200
`,
  );
  await Deno.writeTextFile(
    `${project}/src/index.js`,
    `export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/api/name") return Response.json({ name: "celld" });
        if (url.pathname === "/bound") {
          return env.STATIC.fetch(new URL("/", request.url));
        }
        return new Response("worker:" + url.pathname, { status: 418 });
      }
    };`,
  );
  await Deno.writeTextFile(
    `${project}/wrangler.jsonc`,
    JSON.stringify({
      name: "vite-assets-e2e",
      main: "./src/index.js",
      compatibility_date: "2026-07-27",
      workers_dev: false,
      preview_urls: false,
      assets: {
        directory: "./dist",
        binding: "STATIC",
        not_found_handling: "single-page-application",
        run_worker_first: ["/api/*", "/bound"],
      },
    }),
  );

  const port = availablePort();
  ({ child, output: childOutput } = startCelld(
    configDirectory,
    runtimeDirectory,
    cacheDirectory,
    port,
  ));
  await waitFor(async () => {
    const response = await fetch(`http://127.0.0.1:${port}/`);
    return response.status === 200 && await response.text() === "bootstrap";
  }, "bootstrap celld did not become ready");
  await Promise.race([
    nextPresence,
    new Promise<never>((_, reject) =>
      setTimeout(() => reject(new Error("celld presence did not connect")), 10_000)
    ),
  ]);

  const token = await mintDeployToken(
    "user-assets",
    "fleet-assets",
    1,
    sessionSecret,
  );
  const deployment = await new Deno.Command(Deno.execPath(), {
    cwd: new URL("../..", import.meta.url),
    args: [
      "run",
      "-A",
      "npm:wrangler@4.113.0",
      "deploy",
      "--config",
      `${project}/wrangler.jsonc`,
    ],
    env: {
      CLOUDFLARE_API_TOKEN: token,
      CLOUDFLARE_ACCOUNT_ID: "environment-assets",
      CLOUDFLARE_API_BASE_URL: `${apiOrigin}/client/v4`,
      WRANGLER_SEND_METRICS: "false",
      NO_COLOR: "1",
    },
    stdout: "piped",
    stderr: "piped",
  }).output();
  const wranglerOutput = new TextDecoder().decode(deployment.stdout) +
    new TextDecoder().decode(deployment.stderr);
  assert.equal(
    deployment.success,
    true,
    `real Wrangler/CMCP/celld deployment failed:\n${wranglerOutput}`,
  );
  assert.match(wranglerOutput, /Uploaded 2 of 2 assets/);
  assert.ok(
    [...s3.objects.keys()].some((key) => key.startsWith("deploy-blobs/assets/sha256/")),
  );
  assert.ok(
    [...s3.objects.keys()].some((key) =>
      key.startsWith("deploy/vite-assets-e2e/") && key.endsWith("/assets.json")
    ),
  );

  await stop(child);
  const firstLogs = await childOutput;
  child = undefined;
  childOutput = undefined;
  assert.match(firstLogs, /control_plane_deployment_applied/);
  nextPresence = new Promise<void>((resolve) => presenceReady = resolve);
  ({ child, output: childOutput } = startCelld(
    configDirectory,
    runtimeDirectory,
    cacheDirectory,
    port,
  ));

  await waitFor(async () => {
    const response = await fetch(`http://127.0.0.1:${port}/`);
    return response.status === 200 && await response.text() === page;
  }, "asset deployment did not become active after restart");
  await Promise.race([
    nextPresence,
    new Promise<never>((_, reject) =>
      setTimeout(() => reject(new Error("restarted celld presence did not connect")), 10_000)
    ),
  ]);

  const index = await fetch(`http://127.0.0.1:${port}/`);
  assert.equal(index.status, 200);
  assert.equal(await index.text(), page);
  assert.equal(index.headers.get("content-type"), "text/html; charset=utf-8");
  assert.equal(index.headers.get("x-site"), "celld");
  assert.match(index.headers.get("etag") ?? "", /^"[0-9a-f]{64}"$/);
  const notModified = await fetch(`http://127.0.0.1:${port}/`, {
    headers: { "If-None-Match": index.headers.get("etag")! },
  });
  assert.equal(notModified.status, 304);
  assert.equal(await notModified.text(), "");

  const assetGetsBefore = s3.requests.filter((request) =>
    request.method === "GET" &&
    request.key.startsWith("deploy-blobs/assets/sha256/")
  ).length;
  const firstAsset = await fetch(`http://127.0.0.1:${port}/assets/app.js`);
  assert.equal(await firstAsset.text(), app);
  assert.equal(
    firstAsset.headers.get("cache-control"),
    "public, max-age=31536000, immutable",
  );
  assert.equal(firstAsset.headers.get("x-asset-path"), "app.js");
  assert.equal(await fetch(`http://127.0.0.1:${port}/assets/app.js`).then((r) => r.text()), app);
  const assetGetsAfter = s3.requests.filter((request) =>
    request.method === "GET" &&
    request.key.startsWith("deploy-blobs/assets/sha256/")
  ).length;
  assert.equal(
    assetGetsAfter - assetGetsBefore,
    1,
    "two hot requests must cause one lazy bucket body read",
  );
  const range = await fetch(`http://127.0.0.1:${port}/assets/app.js`, {
    headers: { Range: "bytes=0-7" },
  });
  assert.equal(range.status, 206);
  assert.equal(range.headers.get("content-range"), `bytes 0-7/${app.length}`);
  assert.equal(range.headers.get("accept-ranges"), "bytes");
  assert.equal(await range.text(), app.slice(0, 8));
  const unsatisfiableRange = await fetch(`http://127.0.0.1:${port}/assets/app.js`, {
    headers: { Range: `bytes=${app.length}-` },
  });
  assert.equal(unsatisfiableRange.status, 416);
  assert.equal(
    unsatisfiableRange.headers.get("content-range"),
    `bytes */${app.length}`,
  );
  const redirected = await fetch(`http://127.0.0.1:${port}/old/app.js`, {
    redirect: "manual",
  });
  assert.equal(redirected.status, 302);
  assert.equal(redirected.headers.get("location"), "/assets/app.js");
  const proxied = await fetch(`http://127.0.0.1:${port}/proxy`);
  assert.equal(proxied.status, 200);
  assert.equal(await proxied.text(), page);

  const api = await fetch(`http://127.0.0.1:${port}/api/name`);
  assert.deepEqual(await api.json(), { name: "celld" });
  const binding = await fetch(`http://127.0.0.1:${port}/bound`);
  assert.equal(binding.status, 200);
  assert.equal(await binding.text(), page);
  const ordinaryMissing = await fetch(`http://127.0.0.1:${port}/client-route`);
  assert.equal(ordinaryMissing.status, 418);
  assert.equal(await ordinaryMissing.text(), "worker:/client-route");
  const navigationMissing = await fetch(`http://127.0.0.1:${port}/client-route`, {
    headers: { "Sec-Fetch-Mode": "navigate" },
  });
  assert.equal(navigationMissing.status, 200);
  assert.equal(await navigationMissing.text(), page);
  const head = await fetch(`http://127.0.0.1:${port}/assets/app.js`, {
    method: "HEAD",
  });
  assert.equal(head.status, 200);
  assert.equal(head.headers.get("content-length"), String(app.length));
  assert.equal(await head.text(), "");

  const assetOnlyPage = "<!doctype html><main>asset only</main>";
  await Deno.mkdir(`${project}/asset-only`, { recursive: true });
  await Deno.writeTextFile(`${project}/asset-only/index.html`, assetOnlyPage);
  await Deno.writeTextFile(
    `${project}/wrangler-asset-only.jsonc`,
    JSON.stringify({
      name: "asset-only-e2e",
      compatibility_date: "2026-07-27",
      workers_dev: false,
      preview_urls: false,
      assets: {
        directory: "./asset-only",
        not_found_handling: "single-page-application",
      },
    }),
  );
  const assetOnlyDeployment = await new Deno.Command(Deno.execPath(), {
    cwd: new URL("../..", import.meta.url),
    args: [
      "run",
      "-A",
      "npm:wrangler@4.113.0",
      "deploy",
      "--config",
      `${project}/wrangler-asset-only.jsonc`,
    ],
    env: {
      CLOUDFLARE_API_TOKEN: token,
      CLOUDFLARE_ACCOUNT_ID: "environment-assets",
      CLOUDFLARE_API_BASE_URL: `${apiOrigin}/client/v4`,
      WRANGLER_SEND_METRICS: "false",
      NO_COLOR: "1",
    },
    stdout: "piped",
    stderr: "piped",
  }).output();
  const assetOnlyOutput = new TextDecoder().decode(assetOnlyDeployment.stdout) +
    new TextDecoder().decode(assetOnlyDeployment.stderr);
  assert.equal(
    assetOnlyDeployment.success,
    true,
    `real Wrangler asset-only deployment failed:\n${assetOnlyOutput}`,
  );

  await stop(child);
  await childOutput;
  child = undefined;
  childOutput = undefined;
  nextPresence = new Promise<void>((resolve) => presenceReady = resolve);
  ({ child, output: childOutput } = startCelld(
    configDirectory,
    runtimeDirectory,
    cacheDirectory,
    port,
  ));
  await waitFor(async () => {
    const response = await fetch(`http://127.0.0.1:${port}/any/client/route`);
    return response.status === 200 && await response.text() === assetOnlyPage;
  }, "asset-only deployment did not serve its SPA fallback");
  const assetOnlyPointer = JSON.parse(
    new TextDecoder().decode(s3.objects.get("deploy/current.json")!.body),
  );
  const assetOnlyManifest = JSON.parse(
    new TextDecoder().decode(
      s3.objects.get(`${assetOnlyPointer.prefix}/manifest.json`)!.body,
    ),
  );
  assert.equal(assetOnlyManifest.main_module, null);
  assert.deepEqual(assetOnlyManifest.required_features, ["assets-v1"]);

  console.log("real Wrangler -> CMCP -> celld static assets passed");
} finally {
  await stop(child);
  if (childOutput) await childOutput.catch(() => "");
  for (const socket of sockets) socket.close();
  await apiServer?.shutdown().catch(() => {});
  await s3.server.shutdown().catch(() => {});
  await miniflare.dispose();
  if (temp) await Deno.remove(temp, { recursive: true }).catch(() => {});
}
