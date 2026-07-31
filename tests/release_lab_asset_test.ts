import assert from "node:assert/strict";
import { expectedAssets } from "./release-lab/asset-probe.ts";

Deno.test("static asset generator stays synchronized with the probe oracle", async () => {
  const output = await Deno.makeTempDir({ prefix: "celld-release-lab-assets-" });
  try {
    for (const version of ["A", "B"] as const) {
      const generated = `${output}/${version}`;
      const result = await new Deno.Command("bash", {
        args: ["tests/release-lab/static-assets/prepare.sh", version],
        env: { ASSET_OUTPUT_DIR: generated },
        stdout: "null",
        stderr: "piped",
      }).output();
      assert.equal(
        result.code,
        0,
        new TextDecoder().decode(result.stderr),
      );
      for (const asset of expectedAssets(version)) {
        const file = asset.path === "/" ? "/index.html" : asset.path;
        assert.deepEqual(
          await Deno.readFile(`${generated}${file}`),
          asset.body,
          `${version}${file} diverged from the probe oracle`,
        );
      }
      const headers = await Deno.readTextFile(`${generated}/_headers`);
      assert.equal(
        headers.match(new RegExp(`X-Celld-Asset-Version: ${version}`, "g"))?.length,
        2,
      );
      assert.match(headers, /^\/\n/);
      assert.doesNotMatch(headers, /^\/\*\n/);
      assert.equal(
        await Deno.readTextFile(`${generated}/_redirects`),
        "/legacy-app /assets/app.js 302\n",
      );
    }
  } finally {
    await Deno.remove(output, { recursive: true });
  }
});
