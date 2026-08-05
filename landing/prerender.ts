// Static prerender: render the React page to HTML and inject it into the
// index.html that `vite build` produced. Runs under Deno, which compiles the
// .tsx natively — no server bundle, no hydration. Output is pure static HTML.
import { renderToStaticMarkup } from "react-dom/server";
import { createElement } from "react";
import App from "./src/App.tsx";
import { type DocumentationSource, renderDocumentation, renderNotFound } from "./docs.ts";

const file = "dist/client/index.html";
const tpl = await Deno.readTextFile(file);
const html = renderToStaticMarkup(createElement(App));
await Deno.writeTextFile(file, tpl.replace("<!--app-html-->", html));
console.log(`prerendered ${html.length} bytes → ${file}`);

const documentationSources: DocumentationSource[] = [];
for await (const entry of Deno.readDir("../celld/docs")) {
  if (!entry.isFile || !entry.name.endsWith(".md")) continue;
  documentationSources.push({
    filename: entry.name,
    markdown: await Deno.readTextFile(`../celld/docs/${entry.name}`),
  });
}
const stylesheetTags = tpl.match(/<link\b[^>]*\brel="stylesheet"[^>]*>/g)?.join("\n  ") ?? "";
if (!stylesheetTags) throw new Error("built landing page has no stylesheet");
for (const page of renderDocumentation(documentationSources, stylesheetTags)) {
  const output = `dist/client/${page.outputPath}`;
  await Deno.mkdir(output.slice(0, output.lastIndexOf("/")), { recursive: true });
  await Deno.writeTextFile(output, page.html);
  console.log(`prerendered docs → ${output}`);
}

await Deno.writeTextFile("dist/client/404.html", renderNotFound(stylesheetTags));
console.log("prerendered 404 → dist/client/404.html");
Deno.exit(0);
