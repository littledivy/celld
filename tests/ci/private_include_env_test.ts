import assert from "node:assert/strict";

const root = decodeURIComponent(new URL("../..", import.meta.url).pathname);

function conformanceVariables(source: string): string[] {
  return [...new Set(source.match(/CELLD_CONFORMANCE_[A-Z0-9_]+/g) ?? [])].sort();
}

Deno.test("the private runner and push-only type-check register the same includes", async () => {
  const [runner, workflow] = await Promise.all([
    Deno.readTextFile(`${root}/tests/run.ts`),
    Deno.readTextFile(`${root}/.github/workflows/ci.yml`),
  ]);

  assert.deepEqual(conformanceVariables(workflow), conformanceVariables(runner));
});
