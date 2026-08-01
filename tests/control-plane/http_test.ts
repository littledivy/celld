import assert from "node:assert/strict";
import { html } from "../../control-plane/http.ts";

Deno.test("dynamic pages allow only same-origin scripts", () => {
  const response = html("<p>ok</p>");
  const policy = response.headers.get("Content-Security-Policy");
  assert.match(policy ?? "", /script-src 'self'/);
  assert.doesNotMatch(policy ?? "", /script-src[^;]*'unsafe-inline'/);
  // Background revocation needs fetch; keep it same-origin only.
  assert.match(policy ?? "", /connect-src 'self'/);
  assert.doesNotMatch(policy ?? "", /connect-src[^;]*\*/);
});

Deno.test("control copy handler has synchronous and modern clipboard paths", async () => {
  const source = await Deno.readTextFile(
    new URL("../../landing/public/control.js", import.meta.url),
  );
  assert.match(source, /document\.execCommand\("copy"\)/);
  assert.match(source, /navigator\.clipboard\.writeText/);
});
