// `celld deploy` end to end: real esbuild, real bucket objects, real celld
// serving the result. Proves the native sender writes a deployment the engine
// can load, without wrangler or the control plane anywhere in the path.
import assert from "node:assert/strict";

if (!Deno.args[0]) throw new Error("usage: native_deploy.ts <celld>");
// Resolved because deploys run with the project as the working directory.
const celld = await Deno.realPath(Deno.args[0]);

interface StoredObject {
  body: Uint8Array;
  etag: string;
  modified: Date;
}

class S3Fixture {
  readonly objects = new Map<string, StoredObject>();
  readonly preconditions: Array<
    { key: string; ifMatch: string | null; ifNoneMatch: string | null }
  > = [];
  readonly server: Deno.HttpServer;
  #etag = 0;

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

  text(key: string): string {
    const object = this.objects.get(key);
    if (!object) throw new Error(`missing object ${key}`);
    return new TextDecoder().decode(object.body);
  }

  list(url: URL): Response {
    const prefix = url.searchParams.get("prefix") ?? "";
    const keys = [...this.objects.keys()].filter((key) => key.startsWith(prefix)).sort();
    const contents = keys
      .map((key) =>
        `<Contents><Key>${key}</Key><Size>${this.objects.get(key)!.body.length}</Size>` +
        `<ETag>${this.objects.get(key)!.etag.replaceAll('"', "&quot;")}</ETag>` +
        `<LastModified>${this.objects.get(key)!.modified.toISOString()}</LastModified></Contents>`
      )
      .join("");
    return new Response(
      `<?xml version="1.0" encoding="UTF-8"?><ListBucketResult>` +
        `<Name>managed-test</Name><KeyCount>${keys.length}</KeyCount>` +
        `<IsTruncated>false</IsTruncated>${contents}</ListBucketResult>`,
      { headers: { "Content-Type": "application/xml" } },
    );
  }

  async fetch(request: Request): Promise<Response> {
    const url = new URL(request.url);
    const prefix = "/managed-test";
    if (request.method === "HEAD" && (url.pathname === prefix || url.pathname === `${prefix}/`)) {
      return new Response(null, { status: 200 });
    }
    if (
      request.method === "GET" && url.searchParams.get("list-type") === "2" &&
      (url.pathname === prefix || url.pathname === `${prefix}/`)
    ) {
      return this.list(url);
    }
    if (!url.pathname.startsWith(`${prefix}/`)) {
      return new Response("<Error><Code>NoSuchBucket</Code></Error>", { status: 404 });
    }
    const key = decodeURIComponent(url.pathname.slice(prefix.length + 1));
    if (request.method === "PUT") {
      const current = this.objects.get(key);
      const ifMatch = request.headers.get("If-Match");
      const ifNoneMatch = request.headers.get("If-None-Match");
      this.preconditions.push({ key, ifMatch, ifNoneMatch });
      if ((ifNoneMatch === "*" && current) || (ifMatch && ifMatch !== current?.etag)) {
        return new Response("<Error><Code>PreconditionFailed</Code></Error>", {
          status: 412,
        });
      }
      this.objects.set(key, {
        body: new Uint8Array(await request.arrayBuffer()),
        etag: `"fixture-${++this.#etag}"`,
        modified: new Date(),
      });
      return new Response(null, { status: 200, headers: { ETag: this.objects.get(key)!.etag } });
    }
    const object = this.objects.get(key);
    if (!object) return new Response("<Error><Code>NoSuchKey</Code></Error>", { status: 404 });
    if (request.method === "HEAD") {
      return new Response(null, { headers: { ETag: object.etag } });
    }
    return new Response(object.body.slice().buffer as ArrayBuffer, {
      headers: { ETag: object.etag },
    });
  }
}

// esbuild through Deno's npm cache, so the test needs no global install.
async function esbuildShim(directory: string): Promise<string> {
  const path = `${directory}/esbuild`;
  await Deno.writeTextFile(
    path,
    `#!/bin/sh\nexec ${Deno.execPath()} run -A --quiet npm:esbuild@0.28.1 "$@"\n`,
  );
  await Deno.chmod(path, 0o755);
  return path;
}

async function deploy(
  project: string,
  esbuild: string | null,
  origin: string,
  extra: string[] = [],
): Promise<{ code: number; output: string }> {
  const environment: Record<string, string> = {
    PATH: "/usr/bin:/bin",
    HOME: Deno.env.get("HOME") ?? "",
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_EC2_METADATA_DISABLED: "true",
  };
  if (esbuild) environment.CELLS_ESBUILD = esbuild;
  const result = await new Deno.Command(celld, {
    args: [
      "deploy",
      "--bucket",
      "managed-test",
      "--endpoint",
      origin,
      "--region",
      "auto",
      ...extra,
    ],
    cwd: project,
    env: environment,
    stdout: "piped",
    stderr: "piped",
  }).output();
  return {
    code: result.code,
    output: new TextDecoder().decode(result.stdout) +
      new TextDecoder().decode(result.stderr),
  };
}

const s3 = new S3Fixture();
const workspace = await Deno.makeTempDir();
const project = `${workspace}/project`;
await Deno.mkdir(`${project}/src`, { recursive: true });
const esbuild = await esbuildShim(workspace);

await Deno.writeTextFile(
  `${project}/src/counter.ts`,
  `export class Counter {
    constructor(ctx) { this.ctx = ctx; }
    async fetch() {
      const n = ((await this.ctx.storage.get("n")) ?? 0) + 1;
      await this.ctx.storage.put("n", n);
      return new Response("count:" + n);
    }
  }`,
);
await Deno.writeTextFile(
  `${project}/src/index.ts`,
  `import { Counter } from "./counter.ts";
   export { Counter };
   export default {
     async fetch(request, env) {
       return env.COUNTER.get(env.COUNTER.idFromName("only")).fetch(request);
     },
   };`,
);
await Deno.writeTextFile(
  `${project}/wrangler.jsonc`,
  `{
    // comments and trailing commas are part of the format
    "name": "counter",
    "main": "./src/index.ts",
    "compatibility_date": "2026-07-27",
    "durable_objects": {
      "bindings": [{ "name": "COUNTER", "class_name": "Counter" }],
    },
    "migrations": [{ "tag": "v1", "new_sqlite_classes": ["Counter"] }]
  }`,
);

// Missing esbuild is a hard error naming the tool, not a silent fallback.
const missing = await deploy(project, `${workspace}/absent-esbuild`, s3.origin());
assert.equal(missing.code, 1);
assert.match(missing.output, /esbuild not found/);
assert.equal(s3.objects.size, 0, "a failed build must not write objects");

const first = await deploy(project, esbuild, s3.origin());
assert.equal(first.code, 0, `deploy failed:\n${first.output}`);
const version = first.output.match(/Current Version ID: ([0-9a-f]{16})/)?.[1];
assert.ok(version, `no version in output:\n${first.output}`);

// The report carries what Wrangler's does, minus what we cannot stand
// behind: no URL, because celld routes nothing.
assert.match(first.output, /Total Upload: \d+\.\d\d KiB \/ gzip: \d+\.\d\d KiB/);
assert.match(first.output, /Your Worker has access to the following bindings:/);
assert.match(first.output, /env\.COUNTER \(Counter\)\s+Durable Object \(SQLite\)/);
assert.match(first.output, /Uploaded counter \(\d+\.\d\d sec\)/);
assert.doesNotMatch(first.output, /workers\.dev|https:\/\//);

const pointer = JSON.parse(s3.text("deploy/current.json"));
assert.deepEqual(pointer, {
  script_name: "counter",
  version,
  prefix: `deploy/counter/${version}`,
  rollout: { percent: 100 },
});
assert.deepEqual(
  JSON.parse(s3.text(`deploy/counter/current.json`)),
  pointer,
  "the named pointer must match the fleet-wide one",
);

// Pointers move by compare-and-swap, so a concurrent deploy loses rather than
// silently overwriting. Module and manifest objects are content-addressed and
// need no precondition.
const pointerWrites = s3.preconditions.filter((write) => write.key.endsWith("current.json"));
assert.equal(pointerWrites.length, 2, "both pointers must be written");
for (const write of pointerWrites) {
  assert.ok(
    write.ifNoneMatch === "*" || write.ifMatch,
    `pointer ${write.key} was written without a precondition`,
  );
}

const manifest = JSON.parse(s3.text(`deploy/counter/${version}/manifest.json`));
assert.equal(manifest.script_name, "counter");
assert.equal(manifest.version, version);
assert.equal(manifest.main_module, "index.js");
assert.deepEqual(manifest.do_classes, ["Counter"]);
assert.deepEqual(manifest.sqlite_classes, ["Counter"]);
assert.equal(manifest.modules.length, 1);
assert.equal(manifest.raw_metadata.compatibility_date, "2026-07-27");
assert.deepEqual(manifest.raw_metadata.bindings, [
  { type: "durable_object_namespace", name: "COUNTER", class_name: "Counter" },
]);

const bundle = s3.text(`deploy/counter/${version}/index.js`);
assert.match(bundle, /export\s*\{[\s\S]*Counter/, "the DO class must be exported");
assert.match(bundle, /count:/, "the module body must survive bundling");
assert.doesNotMatch(bundle, /import .* from "\.\//, "relative imports must be bundled away");

// Identity is content-addressed: an unchanged project redeploys as the same
// version, and a changed one does not.
const again = await deploy(project, esbuild, s3.origin());
assert.equal(again.code, 0, again.output);
assert.match(again.output, new RegExp(`Current Version ID: ${version}`));

// ...and identity must not depend on how the project was named. esbuild
// stamps the entry path into the bundle, so invoking from elsewhere with a
// path argument once produced a different version for identical source.
for (
  const [label, cwd, argument] of [
    ["path argument", workspace, project],
    ["trailing slash", workspace, `${project}/`],
    ["config file", workspace, `${project}/wrangler.jsonc`],
    ["parent directory", `${project}/src`, project],
  ] as const
) {
  const elsewhere = await deploy(cwd, esbuild, s3.origin(), ["--dry-run", argument]);
  assert.equal(elsewhere.code, 0, `${label}:\n${elsewhere.output}`);
  assert.match(
    elsewhere.output,
    new RegExp(`Current Version ID: ${version}`),
    `${label} produced a different version for identical source`,
  );
}

await Deno.writeTextFile(
  `${project}/src/counter.ts`,
  (await Deno.readTextFile(`${project}/src/counter.ts`)).replace("count:", "total:"),
);
const changed = await deploy(project, esbuild, s3.origin());
assert.equal(changed.code, 0, changed.output);
const changedVersion = changed.output.match(/Current Version ID: ([0-9a-f]{16})/)?.[1];
assert.notEqual(changedVersion, version, "changed source must produce a new version");

// Unsupported config keys are refused rather than silently dropped.
await Deno.writeTextFile(
  `${project}/wrangler.jsonc`,
  `{
    "name": "counter",
    "main": "./src/index.ts",
    "compatibility_date": "2026-07-27",
    "assets": { "directory": "./dist" },
    "vars": { "MODE": "production" }
  }`,
);
const refused = await deploy(project, esbuild, s3.origin());
assert.equal(refused.code, 1);
assert.match(refused.output, /does not support these config keys/);
assert.match(refused.output, /assets/);
assert.match(refused.output, /vars/);

// --dry-run bundles and reports without touching the bucket.
await Deno.writeTextFile(
  `${project}/wrangler.jsonc`,
  `{
    "name": "counter",
    "main": "./src/index.ts",
    "compatibility_date": "2026-07-27",
    "durable_objects": { "bindings": [{ "name": "COUNTER", "class_name": "Counter" }] },
    "migrations": [{ "tag": "v1", "new_sqlite_classes": ["Counter"] }]
  }`,
);
const before = s3.objects.size;
const dry = await deploy(project, esbuild, s3.origin(), ["--dry-run"]);
assert.equal(dry.code, 0, dry.output);
assert.match(dry.output, /Bundled counter \(/);
assert.match(dry.output, /dry run; nothing written/);
assert.equal(s3.objects.size, before, "--dry-run must not write");

// The engine must actually run what was written. Restore the original source
// so the pointer names a deployment whose behaviour we know.
await Deno.writeTextFile(
  `${project}/src/counter.ts`,
  (await Deno.readTextFile(`${project}/src/counter.ts`)).replace("total:", "count:"),
);
const final = await deploy(project, esbuild, s3.origin());
assert.equal(final.code, 0, final.output);

const runtime = await Deno.makeTempDir();
const child = new Deno.Command(celld, {
  args: [
    "--no-control-plane",
    "--bucket",
    "s3://managed-test",
    "--endpoint",
    s3.origin(),
    "--region",
    "auto",
    "--listen",
    "127.0.0.1:0",
  ],
  env: {
    PATH: "/usr/bin:/bin",
    TMPDIR: runtime,
    AWS_ACCESS_KEY_ID: "fixture-access",
    AWS_SECRET_ACCESS_KEY: "fixture-secret",
    AWS_EC2_METADATA_DISABLED: "true",
    LITESTREAM_BIN: Deno.env.get("CELLS_TEST_LITESTREAM_BIN") ?? "true",
    CELLS_NODE: `native-deploy-${crypto.randomUUID()}`,
    CELLS_WORKERS: "1",
    RUST_LOG: "celld=info",
  },
  stdout: "piped",
  stderr: "piped",
}).spawn();

const decoder = new TextDecoder();
let log = "";
const reader = child.stdout.getReader();
let port = 0;
const deadline = Date.now() + 30_000;
while (Date.now() < deadline && port === 0) {
  const chunk = await reader.read();
  if (chunk.done) break;
  log += decoder.decode(chunk.value);
  port = Number(log.match(/127\.0\.0\.1:(\d+)/)?.[1] ?? 0);
}
reader.releaseLock();
assert.ok(port, `celld never reported a listener:\n${log}`);

const errors = new Response(child.stderr).text();
let served = "";
for (let attempt = 0; attempt < 60 && !served.startsWith("count:"); attempt++) {
  try {
    served = await (await fetch(`http://127.0.0.1:${port}/`)).text();
  } catch { /* not listening yet */ }
  if (!served.startsWith("count:")) {
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}
if (!served.startsWith("count:")) {
  try {
    child.kill();
  } catch { /* already exited */ }
  log += `\n--- stderr ---\n${await errors}`;
}
assert.equal(served, "count:1", `celld did not serve the native deployment:\n${log}`);

child.kill();
await child.status;
await s3.server.shutdown();
await Deno.remove(workspace, { recursive: true });
await Deno.remove(runtime, { recursive: true });
console.log("native deploy: ok");
