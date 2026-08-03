import { assert, assertEquals } from "jsr:@std/assert@1.0.19";

const binary = Deno.args[0];
if (!binary) throw new Error("usage: celld2.ts /path/to/celld2");

function freePort(): number {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = (listener.addr as Deno.NetAddr).port;
  listener.close();
  return port;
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
      CELLD2_ADDR: `127.0.0.1:${port}`,
      CELLD2_MAX_RESIDENT: "1",
      ...extraEnv,
    },
    stdout: "null",
    stderr: "piped",
  }).spawn();
  const origin = `http://127.0.0.1:${port}`;
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    try {
      if ((await fetch(`${origin}/health`)).ok) return { child, origin };
    } catch {
      // Still starting.
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  child.kill("SIGKILL");
  const stderr = await new Response(child.stderr).text();
  throw new Error(`celld2 did not become ready: ${stderr}`);
}

async function stop(child: Deno.ChildProcess, origin: string) {
  await fetch(`${origin}/shutdown`).catch(() => {});
  const status = await child.status;
  if (!status.success) {
    const stderr = await new Response(child.stderr).text();
    throw new Error(`celld2 exited ${status.code}: ${stderr}`);
  }
}

async function json(origin: string, path: string) {
  const response = await fetch(`${origin}${path}`, { redirect: "manual" });
  return { response, body: await response.json() };
}

interface StoredObject {
  body: string;
  etag: string;
}

class S3Fixture {
  readonly objects = new Map<string, StoredObject>();
  readonly preconditions: Array<{
    key: string;
    ifMatch: string | null;
    ifNoneMatch: string | null;
  }> = [];
  readonly requests: Array<{ method: string; key: string }> = [];
  readonly server: Deno.HttpServer;
  failAfterCommitKey: string | null = null;
  delayedGet: { key: string; milliseconds: number } | null = null;
  stallNodeLeaseWrites = false;
  readonly stalledNodeLeaseWrites: Array<() => void> = [];
  #etag = 1;

  constructor() {
    this.server = Deno.serve(
      { hostname: "127.0.0.1", port: 0, onListen() {} },
      (request) => this.fetch(request),
    );
  }

  origin(): string {
    const address = this.server.addr as Deno.NetAddr;
    return `http://${address.hostname}:${address.port}`;
  }

  seed(key: string, value: unknown): void {
    this.objects.set(key, {
      body: JSON.stringify(value),
      etag: `"seed-${this.#etag++}"`,
    });
  }

  read(key: string): Record<string, unknown> {
    const object = this.objects.get(key);
    if (!object) throw new Error(`missing ${key}`);
    return JSON.parse(object.body);
  }

  releaseStalledNodeLeaseWrites(): void {
    for (const release of this.stalledNodeLeaseWrites.splice(0)) release();
  }

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const prefix = "/managed-test/";
    if (!url.pathname.startsWith(prefix)) return new Response(null, { status: 404 });
    const key = decodeURIComponent(url.pathname.slice(prefix.length));
    this.requests.push({ method: request.method, key });
    if (request.method === "GET" && url.searchParams.get("list-type") === "2") {
      const requestedPrefix = url.searchParams.get("prefix") ?? "";
      const contents = [...this.objects.keys()]
        .filter((storedKey) => storedKey.startsWith(requestedPrefix))
        .map((storedKey) => `<Contents><Key>${storedKey}</Key></Contents>`)
        .join("");
      return new Response(
        `<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>managed-test</Name><IsTruncated>false</IsTruncated>${contents}</ListBucketResult>`,
        { headers: { "Content-Type": "application/xml" } },
      );
    }
    if (request.method === "HEAD") {
      if (key === "") return new Response(null);
      const object = this.objects.get(key);
      if (!object) {
        return new Response("<Error><Code>NoSuchKey</Code></Error>", {
          status: 404,
          headers: { "Content-Type": "application/xml" },
        });
      }
      return new Response(null, {
        headers: {
          ETag: object.etag,
          "Content-Length": String(new TextEncoder().encode(object.body).length),
        },
      });
    }
    if (request.method === "GET") {
      if (this.delayedGet?.key === key) {
        await new Promise((resolve) => setTimeout(resolve, this.delayedGet!.milliseconds));
      }
      const object = this.objects.get(key);
      if (!object) {
        return new Response("<Error><Code>NoSuchKey</Code></Error>", {
          status: 404,
          headers: { "Content-Type": "application/xml" },
        });
      }
      return new Response(object.body, { headers: { ETag: object.etag } });
    }
    if (request.method === "PUT") {
      if (this.stallNodeLeaseWrites && key.startsWith("nodes/")) {
        await new Promise<void>((resolve) => this.stalledNodeLeaseWrites.push(resolve));
        return new Response("<Error><Code>ServiceUnavailable</Code></Error>", {
          status: 503,
          headers: { "Content-Type": "application/xml" },
        });
      }
      const current = this.objects.get(key);
      const ifMatch = request.headers.get("If-Match");
      const ifNoneMatch = request.headers.get("If-None-Match");
      this.preconditions.push({ key, ifMatch, ifNoneMatch });
      if ((ifNoneMatch === "*" && current) || (ifMatch && ifMatch !== current?.etag)) {
        return new Response("<Error><Code>PreconditionFailed</Code></Error>", {
          status: 412,
          headers: { "Content-Type": "application/xml" },
        });
      }
      const stored = { body: await request.text(), etag: `"put-${this.#etag++}"` };
      this.objects.set(key, stored);
      if (this.failAfterCommitKey === key) {
        this.failAfterCommitKey = null;
        return new Response("<Error><Code>InternalError</Code></Error>", {
          status: 500,
          headers: { "Content-Type": "application/xml" },
        });
      }
      return new Response(null, { headers: { ETag: stored.etag } });
    }
    return new Response(null, { status: 405 });
  }
}

function s3Environment(s3: S3Fixture, node: string): Record<string, string> {
  return {
    CELLD2_BUCKET: "managed-test",
    CELLD2_NODE: node,
    CELLD2_S3_ENDPOINT: s3.origin(),
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    AWS_MAX_ATTEMPTS: "1",
  };
}

Deno.test("celld2 deploys and serves the existing lab Worker through the fleet CLI", async () => {
  const s3 = new S3Fixture();
  const project = decodeURIComponent(
    new URL("../lab/worker-bench", import.meta.url).pathname,
  );
  const credentials = {
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_REGION: "auto",
    AWS_EC2_METADATA_DISABLED: "true",
    AWS_MAX_ATTEMPTS: "1",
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
    { ...credentials, CELLD2_NODE: "node-a" },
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

Deno.test("celld2 serves a response from the production V8 adapter", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld2/hello.js", import.meta.url).pathname,
  );
  const { child, origin } = await start({
    CELLD2_SCRIPT_PATH: scriptPath,
    CELLD2_WORKERS: "2",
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

Deno.test("celld2 materializes and evicts a SQLite-backed cell runtime", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld2/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld2-cell-runtime-" });
  const { child, origin } = await start({
    CELLD2_SCRIPT_PATH: scriptPath,
    CELLD2_DO_CLASSES: "Counter",
    CELLD2_WORKERS: "2",
    CELLD2_DATA_DIR: dataDir,
    CELLD2_FAIL_PUBLISH_ONCE: "1",
  });
  try {
    const denied = await json(origin, "/do/counter-a");
    assertEquals(denied.response.status, 503);
    assertEquals(denied.body, { error: "PublishFailed" });
    assertEquals((await json(origin, "/state")).body, {
      ownership: "memory",
      occupied: 0,
      residents: [],
      published: [],
      publishes: 1,
      stops: 1,
    });

    assertEquals(await (await fetch(`${origin}/do/counter-a`)).text(), "1");
    assertEquals(await (await fetch(`${origin}/do/counter-a`)).text(), "2");
    assertEquals((await json(origin, "/state")).body, {
      ownership: "memory",
      occupied: 1,
      residents: ["Counter:counter-a"],
      published: ["Counter:counter-a"],
      publishes: 2,
      stops: 1,
    });

    assert((await fetch(`${origin}/evict/Counter:counter-a`)).ok);
    assertEquals((await json(origin, "/state")).body.occupied, 0);
    assertEquals(await (await fetch(`${origin}/do/counter-a`)).text(), "3");
    assertEquals((await json(origin, "/state")).body.publishes, 3);
    assertEquals((await json(origin, "/state")).body.stops, 2);
  } finally {
    await stop(child, origin);
    await Deno.remove(dataDir, { recursive: true });
  }
});

Deno.test("celld2 releases residency when cell storage cannot open", async () => {
  const scriptPath = decodeURIComponent(
    new URL("../fixtures/celld2/counter.js", import.meta.url).pathname,
  );
  const dataDir = await Deno.makeTempDir({ prefix: "celld2-cell-start-failure-" });
  await Deno.mkdir(`${dataDir}/Counter:broken/ltx/e1/db.sqlite`, { recursive: true });
  const { child, origin } = await start({
    CELLD2_SCRIPT_PATH: scriptPath,
    CELLD2_DO_CLASSES: "Counter",
    CELLD2_WORKERS: "2",
    CELLD2_DATA_DIR: dataDir,
  });
  try {
    const failed = await json(origin, "/do/broken");
    assertEquals(failed.response.status, 503);
    assertEquals(failed.body, { error: "RuntimeFailed" });
    assertEquals((await json(origin, "/state")).body, {
      ownership: "memory",
      occupied: 0,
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

Deno.test("celld2 publishes before routing and cleanup releases residency", async () => {
  const { child, origin } = await start();
  try {
    const first = await json(origin, "/cell/a");
    assert(first.response.ok);
    assertEquals(first.body, { route: "local", cell: "a" });

    const activated = await json(origin, "/state");
    assertEquals(activated.body, {
      ownership: "memory",
      occupied: 1,
      residents: ["a"],
      published: ["a"],
      publishes: 1,
      stops: 0,
    });

    const warm = await json(origin, "/cell/a");
    assert(warm.response.ok);
    assertEquals((await json(origin, "/state")).body.publishes, 1);

    assert((await fetch(`${origin}/evict/a`)).ok);
    assertEquals((await json(origin, "/state")).body, {
      ownership: "memory",
      occupied: 0,
      residents: [],
      published: [],
      publishes: 1,
      stops: 1,
    });

    const second = await json(origin, "/cell/b");
    assert(second.response.ok);
    assertEquals(second.body, { route: "local", cell: "b" });
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld2 publish failure never leaks a resident route and retries cleanly", async () => {
  const { child, origin } = await start({ CELLD2_FAIL_PUBLISH_ONCE: "1" });
  try {
    const failed = await json(origin, "/cell/x");
    assertEquals(failed.response.status, 503);
    assertEquals(failed.body, { error: "PublishFailed" });
    assertEquals((await json(origin, "/state")).body, {
      ownership: "memory",
      occupied: 0,
      residents: [],
      published: [],
      publishes: 1,
      stops: 1,
    });

    const retried = await json(origin, "/cell/x");
    assert(retried.response.ok);
    assertEquals(retried.body, { route: "local", cell: "x" });
    assertEquals((await json(origin, "/state")).body, {
      ownership: "memory",
      occupied: 1,
      residents: ["x"],
      published: ["x"],
      publishes: 2,
      stops: 1,
    });
  } finally {
    await stop(child, origin);
  }
});

Deno.test("celld2 drives conditional ownership through the real S3 adapter", async () => {
  const s3 = new S3Fixture();
  const { child, origin } = await start(s3Environment(s3, "node-a"));
  try {
    const activated = await json(origin, "/cell/new-cell");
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
    assertEquals((await json(origin, "/state")).body.ownership, "s3");
  } finally {
    await stop(child, origin);
    await s3.server.shutdown();
  }
});

Deno.test("celld2 reconciles a self-node lease create that committed before error", async () => {
  const s3 = new S3Fixture();
  s3.failAfterCommitKey = "nodes/node-a.json";
  const { child, origin } = await start(s3Environment(s3, "node-a"));
  try {
    assertEquals((await json(origin, "/state")).body.ownership, "s3");
    const lease = s3.read("nodes/node-a.json");
    const { load, ...leaseFields } = lease;
    assertEquals(leaseFields, {
      node: "node-a",
      expires_ms: lease.expires_ms,
      addr: lease.addr,
      peer_protocol: 2,
      ownership_index_generation: "node-a-generation",
    });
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

Deno.test("celld2 routes a live S3 owner and conditionally takes over an expired one", async () => {
  const s3 = new S3Fixture();
  s3.seed("cells/live-cell/own.json", { node: "node-b", epoch: 7 });
  s3.seed("cells/stale-cell/own.json", { node: "node-b", epoch: 11 });
  s3.seed("nodes/node-b.json", {
    node: "node-b",
    addr: "10.0.0.2:8787",
    expires_ms: Date.now() + 60_000,
    peer_protocol: 2,
  });
  const staleEtag = s3.objects.get("cells/stale-cell/own.json")!.etag;
  const { child, origin } = await start(s3Environment(s3, "node-a"));
  try {
    const live = await json(origin, "/cell/live-cell");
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
    const stale = await json(origin, "/cell/stale-cell");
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

Deno.test("celld2 reconciles an S3 CAS whose error arrives after commit", async () => {
  const s3 = new S3Fixture();
  s3.failAfterCommitKey = "cells/ambiguous/own.json";
  const { child, origin } = await start(s3Environment(s3, "node-a"));
  try {
    const activated = await json(origin, "/cell/ambiguous");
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

Deno.test("celld2 processes another request while an ownership effect is in flight", async () => {
  const s3 = new S3Fixture();
  s3.delayedGet = { key: "cells/slow/own.json", milliseconds: 750 };
  const { child, origin } = await start({
    ...s3Environment(s3, "node-a"),
    CELLD2_MAX_RESIDENT: "2",
  });
  try {
    const slow = json(origin, "/cell/slow");
    while (
      !s3.requests.some((request) =>
        request.method === "GET" && request.key === "cells/slow/own.json"
      )
    ) {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    const fast = await Promise.race([
      json(origin, "/cell/fast"),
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

Deno.test("celld2 self-fences while an S3 lease renewal remains hung", async () => {
  const s3 = new S3Fixture();
  const started = Date.now();
  const { child, origin } = await start({
    ...s3Environment(s3, "node-a"),
    CELLD2_TTL_MS: "300",
  });
  let exited = false;
  try {
    const activated = await json(origin, "/cell/fenced-cell");
    assertEquals(activated.response.status, 200);
    s3.stallNodeLeaseWrites = true;

    const status = await Promise.race([
      child.status,
      new Promise<never>((_, reject) =>
        setTimeout(() => reject(new Error("celld2 did not self-fence")), 2_000)
      ),
    ]);
    exited = true;
    assertEquals(status.code, 3);
    assert(Date.now() - started < 1_500);
    assert(
      s3.requests.filter((request) =>
        request.method === "PUT" && request.key === "nodes/node-a.json"
      ).length >= 2,
    );
  } finally {
    if (!exited) child.kill("SIGKILL");
    s3.releaseStalledNodeLeaseWrites();
    await s3.server.shutdown();
  }
});
