import assert from "node:assert/strict";

const root = new URL("../landing/public/starters/vite-chat/", import.meta.url);

Deno.test("Vite chat starter is complete and avoids the unsupported assets protocol", async () => {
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
    "src/html.d.ts",
  ];
  const files = await Promise.all(
    expected.map(async (path) => [path, await Deno.readTextFile(new URL(path, root))] as const),
  );
  const source = new Map(files);
  const initializer = source.get("init.sh")!;
  for (const path of expected.slice(1)) {
    assert.match(initializer, new RegExp(path.replace(".", "\\.")));
  }
  assert.match(initializer, /control\?view=deployments/);

  const packageJson = JSON.parse(source.get("package.json")!);
  assert.equal(packageJson.scripts.build, "tsc && vite build");
  assert.match(packageJson.scripts.deploy, /wrangler deploy/);

  const wrangler = JSON.parse(source.get("wrangler.jsonc")!);
  assert.equal(wrangler.assets, undefined);
  assert.deepEqual(wrangler.rules, [{
    type: "Text",
    globs: ["**/*.html"],
    fallthrough: true,
  }]);
  assert.equal(wrangler.durable_objects.bindings[0].class_name, "ChatRoom");

  const worker = source.get("worker.ts")!;
  assert.match(worker, /import page from "\.\/dist\/index\.html"/);
  assert.match(worker, /acceptWebSocket/);
  assert.match(worker, /storage\.put/);
});
