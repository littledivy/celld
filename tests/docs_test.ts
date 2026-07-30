import assert from "node:assert/strict";
import { renderDocumentation } from "../landing/docs.ts";

Deno.test("public documentation renders from GitHub-browsable Markdown", () => {
  const pages = renderDocumentation([
    {
      filename: "README.md",
      markdown: `# Cells documentation

## Contents

- [Install](#install)
- [Support](support.md)
- [Security](../SECURITY.md)

## Install

\`\`\`sh
celld --bucket s3://fleet
\`\`\`
`,
    },
    {
      filename: "support.md",
      markdown: "# Support matrix\n",
    },
  ], '<link rel="stylesheet" href="/assets/index.css">');

  assert.deepEqual(
    pages.map((page) => page.outputPath),
    ["docs/index.html", "docs/support/index.html"],
  );
  const index = pages[0].html;
  assert.match(index, /<h2 id="install">Install<\/h2>/);
  assert.match(index, /href="\/docs\/support"/);
  assert.match(
    index,
    /href="https:\/\/github\.com\/denoland\/cells\/blob\/main\/SECURITY\.md"/,
  );
  assert.match(index, /href="\/assets\/index\.css"/);
  assert.match(index, /aria-current="page"/);
});

Deno.test("checked-in docs provide a table of contents and standalone multinode path", async () => {
  const docs = await Deno.readTextFile(
    new URL("../cells/docs/README.md", import.meta.url),
  );
  assert.match(docs, /^## Contents$/m);
  assert.match(docs, /\[Add nodes\]\(#add-nodes\)/);
  assert.match(docs, /there\s+is no join command/i);
  assert.match(docs, /WireGuard or\s+Tailscale/);
  assert.doesNotMatch(docs, /managed control plane|CMCP/i);
});
