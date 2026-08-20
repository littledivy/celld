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
  metadata: Record<string, string>;
}

class S3Fixture {
  readonly objects = new Map<string, StoredObject>();
  readonly preconditions: Array<
    { key: string; ifMatch: string | null; ifNoneMatch: string | null }
  > = [];
  readonly writes: string[] = [];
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
      const metadata = Object.fromEntries(
        [...request.headers.entries()]
          .filter(([name]) => name.startsWith("x-amz-meta-"))
          .map(([name, value]) => [name.slice("x-amz-meta-".length), value]),
      );
      this.objects.set(key, {
        body: new Uint8Array(await request.arrayBuffer()),
        etag: `"fixture-${++this.#etag}"`,
        modified: new Date(),
        metadata,
      });
      this.writes.push(key);
      return new Response(null, { status: 200, headers: { ETag: this.objects.get(key)!.etag } });
    }
    const object = this.objects.get(key);
    if (!object) return new Response("<Error><Code>NoSuchKey</Code></Error>", { status: 404 });
    if (request.method === "HEAD") {
      const headers = new Headers({
        ETag: object.etag,
        "Content-Length": String(object.body.byteLength),
      });
      for (const [name, value] of Object.entries(object.metadata)) {
        headers.set(`x-amz-meta-${name}`, value);
      }
      return new Response(null, { headers });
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
  if (esbuild) environment.CELLD_ESBUILD = esbuild;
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

// `no_bundle` uploads the entry as written, so a broken esbuild path is not
// reached at all -- the point of the flag for a Vite build that is already
// bundled. denoland/celld#127.
const noBundle = `${workspace}/no-bundle`;
await Deno.mkdir(noBundle, { recursive: true });
await Deno.writeTextFile(
  `${noBundle}/index.js`,
  'export default { fetch() { return new Response("no_bundle"); } };\n',
);
await Deno.writeTextFile(
  `${noBundle}/wrangler.jsonc`,
  `{
    "name": "no-bundle",
    "main": "index.js",
    "compatibility_date": "2026-01-01",
    "compatibility_flags": ["sqlite_vec"],
    "no_bundle": true
  }`,
);
const unbundled = await deploy(noBundle, `${workspace}/absent-esbuild`, s3.origin());
assert.equal(unbundled.code, 0, `no_bundle deploy failed:\n${unbundled.output}`);
const unbundledVersion = unbundled.output.match(/Current Version ID: ([0-9a-f]{16})/)?.[1];
assert.ok(unbundledVersion, `no version in output:\n${unbundled.output}`);
assert.match(
  s3.text(`deploy/no-bundle/${unbundledVersion}/index.js`),
  /return new Response\("no_bundle"\)/,
  "the entry file should be uploaded verbatim",
);
const unbundledManifest = JSON.parse(
  s3.text(`deploy/no-bundle/${unbundledVersion}/manifest.json`),
);
assert.deepEqual(unbundledManifest.required_features, ["sqlite-vec-v1"]);
for (const key of [...s3.objects.keys()]) s3.objects.delete(key);
s3.preconditions.length = 0;

// Node dependencies use both bare and `node:` builtin specifiers. The
// bundler must leave bare builtins external, including their subpaths, so a
// dependency's spelling does not decide whether the Worker can deploy.
const bareBuiltins = `${workspace}/bare-builtins`;
await Deno.mkdir(bareBuiltins, { recursive: true });
await Deno.writeTextFile(
  `${bareBuiltins}/index.js`,
  `import os from "os";
   import { readFile } from "fs/promises";
   export default { fetch() { return new Response(os.platform() + readFile.name); } };\n`,
);
await Deno.writeTextFile(
  `${bareBuiltins}/wrangler.jsonc`,
  `{
    "name": "bare-builtins",
    "main": "index.js",
    "compatibility_date": "2026-08-19"
  }`,
);
const bare = await deploy(bareBuiltins, esbuild, s3.origin());
assert.equal(bare.code, 0, `bare builtin deploy failed:\n${bare.output}`);
const bareVersion = bare.output.match(/Current Version ID: ([0-9a-f]{16})/)?.[1];
assert.ok(bareVersion, `no version in output:\n${bare.output}`);
const bareBundle = s3.text(`deploy/bare-builtins/${bareVersion}/index.js`);
assert.match(bareBundle, /from "os"/);
assert.match(bareBundle, /from "fs\/promises"/);
for (const key of [...s3.objects.keys()]) s3.objects.delete(key);
s3.preconditions.length = 0;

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

// Unsupported config keys are refused rather than silently dropped. Use
// routes rather than vars: celld intentionally supports string vars, while
// native route publication remains outside both engines.
await Deno.writeTextFile(
  `${project}/wrangler.jsonc`,
  `{
    "name": "counter",
    "main": "./src/index.ts",
    "compatibility_date": "2026-07-27",
    "assets": { "directory": "./dist" },
    "routes": ["example.com/*"]
  }`,
);
const refused = await deploy(project, esbuild, s3.origin());
assert.equal(refused.code, 1);
assert.match(refused.output, /does not support these config keys/);
assert.match(refused.output, /routes/);

// Migration history is part of persisted actor identity, not inert Wrangler
// metadata. Until rename/delete semantics exist, accepting them would publish
// a deployment that cannot honor the requested state transition.
const writesBeforeMigrationRefusals = s3.writes.length;
const invalidMigrations: Array<{
  label: string;
  migrations: unknown;
  error: RegExp;
}> = [
  {
    label: "unsupported rename",
    migrations: [
      { tag: "v1", new_sqlite_classes: ["Counter"] },
      { tag: "v2", renamed_classes: [{ from: "Counter", to: "RenamedCounter" }] },
    ],
    error: /does not support these migration keys: renamed_classes/,
  },
  {
    label: "non-array history",
    migrations: { tag: "v1", new_sqlite_classes: ["Counter"] },
    error: /config `migrations` must be an array/,
  },
  {
    label: "malformed class name",
    migrations: [{ tag: "v1", new_sqlite_classes: ["Counter", 7] }],
    error: /new_sqlite_classes\[1\]` must be a non-empty string/,
  },
];
for (const invalid of invalidMigrations) {
  await Deno.writeTextFile(
    `${project}/wrangler.jsonc`,
    JSON.stringify({
      name: "counter",
      main: "./src/index.ts",
      compatibility_date: "2026-07-27",
      durable_objects: {
        bindings: [{ name: "COUNTER", class_name: "Counter" }],
      },
      migrations: invalid.migrations,
    }),
  );
  const result = await deploy(project, esbuild, s3.origin());
  assert.equal(result.code, 1, `${invalid.label} was accepted:\n${result.output}`);
  assert.match(result.output, invalid.error);
}
assert.equal(
  s3.writes.length,
  writesBeforeMigrationRefusals,
  "refused migrations must not publish any bucket object",
);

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

// Asset-only projects do not invoke esbuild. Their manifest uses the same
// schema and content-addressed body layout as a Wrangler/CMCP deployment.
const assetOnly = `${workspace}/asset-only`;
await Deno.mkdir(`${assetOnly}/dist`, { recursive: true });
const page = "<!doctype html><main>native celld assets</main>";
await Deno.writeTextFile(`${assetOnly}/dist/index.html`, page);
await Deno.writeTextFile(
  `${assetOnly}/wrangler.jsonc`,
  JSON.stringify({
    name: "asset-only",
    compatibility_date: "2026-07-30",
    assets: {
      directory: "./dist",
      not_found_handling: "single-page-application",
    },
  }),
);
const assetOnlyDeploy = await deploy(assetOnly, null, s3.origin());
assert.equal(assetOnlyDeploy.code, 0, assetOnlyDeploy.output);
assert.match(assetOnlyDeploy.output, /Static Assets: 1 files/);
const assetOnlyVersion = assetOnlyDeploy.output.match(
  /Current Version ID: ([0-9a-f]{16})/,
)?.[1];
assert.ok(assetOnlyVersion, assetOnlyDeploy.output);
const assetOnlyManifest = JSON.parse(
  s3.text(`deploy/asset-only/${assetOnlyVersion}/manifest.json`),
);
assert.equal(assetOnlyManifest.schema_version, 2);
assert.equal(assetOnlyManifest.main_module, null);
assert.deepEqual(assetOnlyManifest.modules, []);
assert.deepEqual(assetOnlyManifest.required_features, ["assets-v1"]);

// The engine must actually run a combined Worker+assets deployment. Restore
// the original counter source and add worker-first and assets-binding routes.
await Deno.writeTextFile(
  `${project}/src/counter.ts`,
  (await Deno.readTextFile(`${project}/src/counter.ts`)).replace("total:", "count:"),
);
await Deno.writeTextFile(
  `${project}/src/index.ts`,
  `import { Counter } from "./counter.ts";
   export { Counter };
   export default {
     async fetch(request, env) {
       const url = new URL(request.url);
       if (url.pathname === "/bound") return env.STATIC.fetch(new URL("/", request.url));
       return env.COUNTER.get(env.COUNTER.idFromName("only")).fetch(request);
     },
   };`,
);
await Deno.mkdir(`${project}/dist/assets`, { recursive: true });
const app = "document.querySelector('main').dataset.ready='yes';";
await Deno.writeTextFile(`${project}/dist/index.html`, page);
await Deno.writeTextFile(`${project}/dist/assets/app.js`, app);
await Deno.writeTextFile(
  `${project}/dist/_headers`,
  `/*
  X-Native-Deploy: celld
/assets/*
  Cache-Control: public, max-age=31536000, immutable
`,
);
await Deno.writeTextFile(`${project}/dist/_redirects`, `/old /assets/app.js 302\n`);
await Deno.writeTextFile(
  `${project}/wrangler.jsonc`,
  JSON.stringify({
    name: "counter",
    main: "./src/index.ts",
    compatibility_date: "2026-07-30",
    durable_objects: {
      bindings: [{ name: "COUNTER", class_name: "Counter" }],
    },
    migrations: [{ tag: "v1", new_sqlite_classes: ["Counter"] }],
    assets: {
      directory: "./dist",
      binding: "STATIC",
      not_found_handling: "single-page-application",
      run_worker_first: ["/api/*", "/bound"],
    },
  }),
);
const writesBeforeAssets = s3.writes.length;
const final = await deploy(project, esbuild, s3.origin());
assert.equal(final.code, 0, final.output);
assert.match(final.output, /Static Assets: 2 files/);
assert.match(final.output, /env\.STATIC \(Assets\)\s+Static Assets/);
const finalVersion = final.output.match(/Current Version ID: ([0-9a-f]{16})/)?.[1];
assert.ok(finalVersion, final.output);
const finalPrefix = `deploy/counter/${finalVersion}`;
const finalManifest = JSON.parse(s3.text(`${finalPrefix}/manifest.json`));
assert.equal(finalManifest.schema_version, 2);
assert.equal(finalManifest.main_module, "index.js");
assert.deepEqual(finalManifest.required_features, ["assets-v1"]);
assert.deepEqual(finalManifest.raw_metadata.bindings, [
  { type: "durable_object_namespace", name: "COUNTER", class_name: "Counter" },
  { type: "assets", name: "STATIC" },
]);
assert.deepEqual(finalManifest.raw_metadata.assets, {
  config: {
    not_found_handling: "single-page-application",
    run_worker_first: ["/api/*", "/bound"],
    _headers: await Deno.readTextFile(`${project}/dist/_headers`),
    _redirects: "/old /assets/app.js 302\n",
  },
});
const assetIndex = JSON.parse(s3.text(`${finalPrefix}/assets.json`));
assert.deepEqual(Object.keys(assetIndex.entries), ["/assets/app.js", "/index.html"]);
assert.equal(assetIndex.entries["/index.html"].content_type, "text/html; charset=utf-8");
assert.equal(
  assetIndex.entries["/assets/app.js"].content_type,
  "text/javascript; charset=utf-8",
);
assert.equal(assetIndex.config.binding, "STATIC");
assert.equal(assetIndex.config.html_handling, "auto-trailing-slash");
assert.equal(assetIndex.config.not_found_handling, "single-page-application");
assert.deepEqual(assetIndex.config.run_worker_first, ["/api/*", "/bound"]);
assert.match(assetIndex.config.headers, /X-Native-Deploy: celld/);
assert.equal(assetIndex.config.redirects, "/old /assets/app.js 302\n");
assert.equal(assetIndex.config.compatibility_date, "2026-07-30");

const appDigest = assetIndex.entries["/assets/app.js"].sha256;
const appBlob = `deploy-blobs/assets/sha256/${appDigest.slice(0, 2)}/${appDigest}`;
assert.deepEqual(s3.objects.get(appBlob)?.metadata, { sha256: appDigest });
const deploymentWrites = s3.writes.slice(writesBeforeAssets);
assert.ok(
  deploymentWrites.indexOf(appBlob) < deploymentWrites.indexOf(`${finalPrefix}/assets.json`),
  "new asset bodies must be written before the asset index",
);
assert.ok(
  deploymentWrites.indexOf(`${finalPrefix}/assets.json`) <
    deploymentWrites.indexOf(`${finalPrefix}/manifest.json`),
  "the asset index must be written before the deployment manifest",
);
assert.ok(
  deploymentWrites.indexOf(`${finalPrefix}/manifest.json`) <
    deploymentWrites.indexOf("deploy/current.json"),
  "the deployment manifest must be written before the fleet pointer",
);

// An unchanged redeploy reuses verified global asset blobs.
const assetBlobWrites = () =>
  s3.writes.filter((key) => key.startsWith("deploy-blobs/assets/")).length;
const bodyWritesBefore = assetBlobWrites();
const finalAgain = await deploy(project, esbuild, s3.origin());
assert.equal(finalAgain.code, 0, finalAgain.output);
assert.match(finalAgain.output, new RegExp(`Current Version ID: ${finalVersion}`));
assert.equal(assetBlobWrites(), bodyWritesBefore, "valid asset blobs must be reused");

// Asset bytes participate in deployment identity even when the Worker bundle
// and metadata are unchanged.
await Deno.writeTextFile(`${project}/dist/assets/app.js`, `${app}\n`);
const changedAsset = await deploy(project, esbuild, s3.origin(), ["--dry-run"]);
assert.equal(changedAsset.code, 0, changedAsset.output);
assert.doesNotMatch(changedAsset.output, new RegExp(`Current Version ID: ${finalVersion}`));
await Deno.writeTextFile(`${project}/dist/assets/app.js`, app);

// A blob with invalid checksum metadata is repaired before any deployment
// object is published.
const validAppBlob = s3.objects.get(appBlob)!;
validAppBlob.metadata.sha256 = "0".repeat(64);
const writesBeforeRepair = s3.writes.length;
const repaired = await deploy(project, esbuild, s3.origin());
assert.equal(repaired.code, 0, repaired.output);
assert.deepEqual(s3.objects.get(appBlob)?.metadata, { sha256: appDigest });
const repairWrites = s3.writes.slice(writesBeforeRepair);
assert.equal(repairWrites[0], appBlob, "the invalid body must be repaired first");
assert.ok(
  repairWrites.indexOf(appBlob) < repairWrites.indexOf(`${finalPrefix}/assets.json`),
  "the repaired body must land before the asset index",
);

const runtime = await Deno.makeTempDir();
const child = new Deno.Command(celld, {
  args: [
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
    CELLD_NODE: `native-deploy-${crypto.randomUUID()}`,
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
for (let attempt = 0; attempt < 60 && served !== page; attempt++) {
  try {
    served = await (await fetch(`http://127.0.0.1:${port}/`)).text();
  } catch { /* not listening yet */ }
  if (served !== page) {
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}
if (served !== page) {
  try {
    child.kill();
  } catch { /* already exited */ }
  log += `\n--- stderr ---\n${await errors}`;
}
assert.equal(served, page, `celld did not serve the native asset deployment:\n${log}`);

const staticScript = await fetch(`http://127.0.0.1:${port}/assets/app.js`);
assert.equal(staticScript.status, 200);
assert.equal(await staticScript.text(), app);
assert.equal(
  staticScript.headers.get("cache-control"),
  "public, max-age=31536000, immutable",
);
assert.match(staticScript.headers.get("etag") ?? "", /^"[0-9a-f]{64}"$/);
const redirect = await fetch(`http://127.0.0.1:${port}/old`, { redirect: "manual" });
assert.equal(redirect.status, 302);
assert.equal(redirect.headers.get("location"), "/assets/app.js");
assert.equal(
  await fetch(`http://127.0.0.1:${port}/bound`).then((response) => response.text()),
  page,
  "the native assets binding must resolve against the same immutable index",
);
assert.equal(
  await fetch(`http://127.0.0.1:${port}/api/count`).then((response) => response.text()),
  "count:1",
  "worker-first routing must still activate the Durable Object",
);

child.kill();
await child.status;

// A bundle that imports wasm: esbuild's copy loader ships the file as a
// sibling module, the manifest tags it `kind: wasm`, and the deployment
// declares the wasm-v1 feature so an older node refuses it up front.
// (module (func (export "add") (param i32 i32) (result i32)
//   local.get 0 local.get 1 i32.add)) — hand-assembled, 41 bytes.
const addWasm = Uint8Array.from([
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
const wasmProject = `${workspace}/wasm-project`;
await Deno.mkdir(wasmProject, { recursive: true });
await Deno.writeFile(`${wasmProject}/add.wasm`, addWasm);
await Deno.writeTextFile(
  `${wasmProject}/index.js`,
  `import addModule from "./add.wasm";
   const { exports } = new WebAssembly.Instance(addModule);
   export default {
     fetch() { return new Response("sum:" + exports.add(2, 3)); },
   };`,
);
await Deno.writeTextFile(
  `${wasmProject}/wrangler.jsonc`,
  `{
    "name": "wasm-demo",
    "main": "index.js",
    "compatibility_date": "2026-01-01"
  }`,
);
const wasmDeploy = await deploy(wasmProject, esbuild, s3.origin());
assert.equal(wasmDeploy.code, 0, `wasm deploy failed:\n${wasmDeploy.output}`);
const wasmVersion = wasmDeploy.output.match(/Current Version ID: ([0-9a-f]{16})/)?.[1];
assert.ok(wasmVersion, wasmDeploy.output);
const wasmManifest = JSON.parse(
  s3.text(`deploy/wasm-demo/${wasmVersion}/manifest.json`),
);
assert.deepEqual(wasmManifest.required_features, ["wasm-v1"]);
const wasmModule = wasmManifest.modules.find(
  (module: { kind?: string }) => module.kind === "wasm",
);
assert.ok(wasmModule, "the manifest must carry a kind: wasm module row");
assert.match(wasmModule.name, /\.wasm$/);
assert.equal(wasmModule.bytes, addWasm.length);
const uploaded = s3.objects.get(
  `deploy/wasm-demo/${wasmVersion}/${wasmModule.name}`,
);
assert.ok(uploaded, "the wasm module bytes must be uploaded beside the bundle");
assert.deepEqual([...uploaded.body], [...addWasm], "wasm must upload byte-exact");
const wasmBundle = s3.text(`deploy/wasm-demo/${wasmVersion}/index.js`);
assert.match(
  wasmBundle,
  new RegExp(`from\\s*"\\./${wasmModule.name.replace(".", "\\.")}"`),
  "the bundle's rewritten import must name the shipped sibling",
);
// Identity: the same project redeploys as the same version.
const wasmAgain = await deploy(wasmProject, esbuild, s3.origin());
assert.equal(wasmAgain.code, 0, wasmAgain.output);
assert.match(wasmAgain.output, new RegExp(`Current Version ID: ${wasmVersion}`));

// ---- D1 -----------------------------------------------------------------
// A D1 database is a cell of the runtime-supplied __D1Database class, so
// declaring the binding is the whole configuration: no durable_objects entry
// and no migrations. The deploy side has to synthesize both.
const d1Project = `${workspace}/d1-project`;
await Deno.mkdir(d1Project, { recursive: true });
await Deno.writeTextFile(
  `${d1Project}/index.js`,
  `export default {
     async fetch(_request, env) {
       return Response.json(await env.DB.prepare("SELECT 1 AS n").first());
     },
   };`,
);
const writeD1Config = (config: unknown) =>
  Deno.writeTextFile(
    `${d1Project}/wrangler.jsonc`,
    JSON.stringify({
      name: "d1-demo",
      main: "index.js",
      compatibility_date: "2026-08-12",
      ...(config as Record<string, unknown>),
    }),
  );

await writeD1Config({
  d1_databases: [
    {
      binding: "DB",
      database_name: "ledger",
      database_id: "00000000-0000-0000-0000-000000000000",
    },
    // A second binding onto the same database must not duplicate the class.
    {
      binding: "ALIAS",
      database_name: "ledger",
      database_id: "00000000-0000-0000-0000-000000000000",
    },
    { binding: "OTHER", database_name: "audit" },
  ],
});
const d1Deploy = await deploy(d1Project, esbuild, s3.origin());
assert.equal(d1Deploy.code, 0, d1Deploy.output);
const d1Version = d1Deploy.output.match(/Current Version ID: ([0-9a-f]{16})/)?.[1];
assert.ok(d1Version, d1Deploy.output);
const d1Manifest = JSON.parse(s3.text(`deploy/d1-demo/${d1Version}/manifest.json`));

// The reserved class is declared exactly once however many bindings there
// are, and it is SQLite-backed so the cell gets a database.
assert.deepEqual(d1Manifest.do_classes, ["__D1Database"]);
assert.deepEqual(d1Manifest.sqlite_classes, ["__D1Database"]);

// A D1 deployment names its capability (celld#29 review, N3), the cron-v1
// pattern: a node without the reserved class must reject the manifest at
// deploy rather than fail every env.DB call at request time.
assert.ok(
  (d1Manifest.required_features as string[]).includes("d1-v1"),
  `required_features must carry d1-v1: ${JSON.stringify(d1Manifest.required_features)}`,
);
assert.deepEqual(d1Manifest.raw_metadata.migrations, {
  new_sqlite_classes: ["__D1Database"],
});

// The binding metadata keeps the stable Cloudflare resource identity. The
// database name remains the operator-facing selector for `celld d1`.
const d1Bindings = (d1Manifest.raw_metadata.bindings as Array<
  Record<string, string>
>).filter((binding) => binding.type === "d1");
assert.deepEqual(d1Bindings, [
  {
    type: "d1",
    name: "DB",
    database_name: "ledger",
    database_id: "00000000-0000-0000-0000-000000000000",
  },
  {
    type: "d1",
    name: "ALIAS",
    database_name: "ledger",
    database_id: "00000000-0000-0000-0000-000000000000",
  },
  { type: "d1", name: "OTHER", database_name: "audit" },
]);

// A malformed D1 config must be refused before anything reaches the bucket.
const writesBeforeD1Refusals = s3.writes.length;
const invalidD1: Array<{ label: string; config: unknown; error: RegExp }> = [
  {
    label: "non-array",
    config: { d1_databases: { binding: "DB", database_name: "ledger" } },
    error: /config `d1_databases` must be an array/,
  },
  {
    label: "no binding",
    config: { d1_databases: [{ database_name: "ledger" }] },
    error: /d1 database has no `binding`/,
  },
  {
    label: "invalid binding name",
    config: { d1_databases: [{ binding: "9bad", database_name: "ledger" }] },
    error: /invalid d1 binding name: "9bad"/,
  },
  {
    // The CLI still needs the human-facing name to select a declaration.
    label: "database_id without database_name",
    config: {
      d1_databases: [{ binding: "DB", database_id: "abc-123" }],
    },
    error: /has no `database_name`.*select the database from the CLI/s,
  },
  {
    label: "empty database_name",
    config: { d1_databases: [{ binding: "DB", database_name: "" }] },
    error: /has an empty `database_name`/,
  },
  {
    label: "reserved class in durable_objects",
    config: {
      d1_databases: [{ binding: "DB", database_name: "ledger" }],
      durable_objects: {
        bindings: [{ name: "SHADOW", class_name: "__D1Database" }],
      },
    },
    error: /`__D1Database` is reserved for D1/,
  },
  {
    label: "reserved class in migrations",
    config: {
      d1_databases: [{ binding: "DB", database_name: "ledger" }],
      migrations: [{ tag: "v1", new_sqlite_classes: ["__D1Database"] }],
    },
    error: /`__D1Database` is reserved for D1/,
  },
  {
    // The refusal must not depend on `d1_databases` being present: the
    // harness registers the reserved class in every isolate, so this binding
    // would silently resolve to a D1 database cell, not to SHADOW.
    label: "reserved class in durable_objects without d1_databases",
    config: {
      durable_objects: {
        bindings: [{ name: "SHADOW", class_name: "__D1Database" }],
      },
    },
    error: /`__D1Database` is reserved for D1/,
  },
  {
    // Configs get copied and hand-edited; the second DB would otherwise win
    // silently by env assignment order.
    label: "duplicate d1 binding name",
    config: {
      d1_databases: [
        { binding: "DB", database_name: "ledger" },
        { binding: "DB", database_name: "audit" },
      ],
    },
    error: /duplicate d1 binding name: "DB"/,
  },
  {
    // A name in both d1_databases and another binding table deployed
    // cleanly, and env assignment order decided which object the Worker got
    // (celld#29 review follow-up, S1). Cross-type collisions among the
    // other binding types are still unchecked; wiki/designs/d1.md records
    // the gap.
    label: "d1 binding name shared with a durable object binding",
    config: {
      d1_databases: [{ binding: "DB", database_name: "ledger" }],
      durable_objects: {
        bindings: [{ name: "DB", class_name: "Counter" }],
      },
    },
    error: /binding name "DB" is declared both in `d1_databases`/,
  },
];
for (const invalid of invalidD1) {
  await writeD1Config(invalid.config);
  const result = await deploy(d1Project, esbuild, s3.origin());
  assert.equal(result.code, 1, `${invalid.label} was accepted:\n${result.output}`);
  assert.match(result.output, invalid.error, invalid.label);
}
assert.equal(
  s3.writes.length,
  writesBeforeD1Refusals,
  "a refused D1 config must not write to the bucket",
);

await s3.server.shutdown();
await Deno.remove(workspace, { recursive: true });
await Deno.remove(runtime, { recursive: true });
console.log("native deploy: ok");
