import assert from "node:assert/strict";

const root = new URL("../../landing/public/starters/vite-chat/", import.meta.url);

Deno.test("Vite chat starter is honest about standalone asset deployment", async () => {
  const expected = [
    "init.sh",
    "package.json",
    "tsconfig.json",
    "vite.config.ts",
    "wrangler.jsonc",
    "worker.ts",
    "index.html",
    "src/main.ts",
    "src/style.css",
  ];
  const files = await Promise.all(
    expected.map(async (path) => [path, await Deno.readTextFile(new URL(path, root))] as const),
  );
  const source = new Map(files);
  const initializer = source.get("init.sh")!;
  for (const path of expected.slice(1)) {
    assert.match(initializer, new RegExp(path.replace(".", "\\.")));
  }
  assert.match(initializer, /does not support asset-bearing projects yet/);
  assert.doesNotMatch(initializer, /celld token|control\?view=deploy/);

  const packageJson = JSON.parse(source.get("package.json")!);
  assert.equal(packageJson.scripts.build, "tsc && vite build");
  assert.match(packageJson.scripts.deploy, /wrangler deploy/);
  assert.equal(packageJson.devDependencies["vite-plugin-singlefile"], undefined);

  const wrangler = JSON.parse(source.get("wrangler.jsonc")!);
  assert.deepEqual(wrangler.assets, {
    directory: "./dist",
    binding: "ASSETS",
    not_found_handling: "single-page-application",
    run_worker_first: ["/api/*"],
  });
  assert.equal(wrangler.rules, undefined);
  assert.equal(wrangler.durable_objects.bindings[0].class_name, "ChatRoom");

  const worker = source.get("worker.ts")!;
  assert.doesNotMatch(worker, /import page from/);
  assert.match(worker, /env\.ASSETS\.fetch\(request\)/);
  assert.match(worker, /acceptWebSocket/);
  assert.match(worker, /storage\.put/);
});
