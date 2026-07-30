import assert from "node:assert/strict";
import { createReleaseFiles, validateCommit } from "../scripts/release_manifest.ts";

Deno.test("release manifests cover every supported platform with verified hashes", async () => {
  const directory = await Deno.makeTempDir();
  try {
    const targets = [
      "aarch64-apple-darwin",
      "x86_64-apple-darwin",
      "aarch64-unknown-linux-gnu",
      "x86_64-unknown-linux-gnu",
    ];
    for (const component of ["celld", "litestream"]) {
      for (const target of targets) {
        await Deno.writeTextFile(
          `${directory}/${component}-${target}.gz`,
          `${component}-${target}`,
        );
      }
    }
    const documents = [
      "LICENSE",
      "LITESTREAM_LICENSE",
      "third-party-notices.md",
      "SECURITY.md",
      "support.md",
      "limitations.md",
    ];
    for (const document of documents) {
      await Deno.writeTextFile(`${directory}/${document}`, document);
    }

    const commit = "c".repeat(40);
    const manifest = await createReleaseFiles(
      directory,
      commit,
      "2026-07-24T00:00:00.000Z",
    );
    assert.equal(manifest.commit, commit);
    assert.equal(manifest.schema, 3);
    assert.deepEqual(
      manifest.artifacts.map((artifact) => [artifact.component, artifact.target]),
      ["celld", "litestream"].flatMap((component) => targets.map((target) => [component, target])),
    );
    assert.ok(manifest.artifacts.every((artifact) => /^[0-9a-f]{64}$/.test(artifact.sha256)));
    assert.deepEqual(manifest.documents.map((document) => document.name), documents);
    assert.ok(manifest.documents.every((document) => /^[0-9a-f]{64}$/.test(document.sha256)));

    const checksums = await Deno.readTextFile(`${directory}/SHA256SUMS`);
    assert.equal(checksums.trim().split("\n").length, 14);
    assert.deepEqual(
      JSON.parse(await Deno.readTextFile(`${directory}/release.json`)),
      manifest,
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

Deno.test("release manifests reject non-SHA release identifiers", () => {
  assert.throws(() => validateCommit("main"), /invalid commit SHA/);
  assert.equal(validateCommit("d".repeat(40)), "d".repeat(40));
});
