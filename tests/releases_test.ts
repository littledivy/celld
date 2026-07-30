import assert from "node:assert/strict";
import { releaseRoute } from "../control-plane/release_route.ts";

Deno.test("release routes distinguish immutable artifacts from mutable channels", () => {
  const sha = "a".repeat(40);
  assert.deepEqual(releaseRoute(`/releases/${sha}/celld-aarch64-apple-darwin.gz`), {
    key: `public/releases/${sha}/celld-aarch64-apple-darwin.gz`,
    cacheControl: "public, max-age=31536000, immutable",
    contentType: "application/gzip",
    downloadName: "celld-aarch64-apple-darwin.gz",
  });
  assert.deepEqual(releaseRoute(`/releases/${sha}/litestream-aarch64-apple-darwin.gz`), {
    key: `public/releases/${sha}/litestream-aarch64-apple-darwin.gz`,
    cacheControl: "public, max-age=31536000, immutable",
    contentType: "application/gzip",
    downloadName: "litestream-aarch64-apple-darwin.gz",
  });
  assert.deepEqual(releaseRoute(`/releases/${sha}/third-party-notices.md`), {
    key: `public/releases/${sha}/third-party-notices.md`,
    cacheControl: "public, max-age=31536000, immutable",
    contentType: "text/markdown; charset=utf-8",
    downloadName: undefined,
  });
  assert.deepEqual(releaseRoute("/releases/channels/stable"), {
    key: "public/releases/channels/stable",
    cacheControl: "no-store",
    contentType: "text/plain; charset=utf-8",
  });
});

Deno.test("release routes preserve the pinned legacy artifact", () => {
  assert.deepEqual(releaseRoute("/releases/celld-old-linux-x86_64.gz"), {
    key: "public/releases/celld-old-linux-x86_64.gz",
    cacheControl: "public, max-age=31536000, immutable",
    contentType: "application/gzip",
    downloadName: "celld-old-linux-x86_64.gz",
  });
});

Deno.test("release routes reject traversal and unknown nested paths", () => {
  const sha = "b".repeat(40);
  assert.equal(releaseRoute("/releases/../secret"), null);
  assert.equal(releaseRoute(`/releases/${sha}/nested/celld.gz`), null);
  assert.equal(releaseRoute("/releases/channels/nightly"), null);
  assert.equal(releaseRoute(`/releases/${sha}/celld%2Fsecret.gz`), null);
});
