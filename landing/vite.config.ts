import { defineConfig, type Plugin } from "vite";
import { cloudflare } from "@cloudflare/vite-plugin";

// The page is authored in React (src/App.tsx) but shipped as fully static HTML:
// no client-side React, no hydration. Vite owns the asset pipeline — it hashes
// src/style.css and src/enhance.js and emits the index.html template. The React
// tree is rendered to static markup by prerender.ts (Deno, native JSX) after the
// Vite build and injected in place of <!--app-html-->.
//
// In dev, this plugin does the same injection on the fly (through Vite's SSR
// module pipeline, so HMR/JSX transform apply) — `deno task dev` shows the real
// page with hot reload of the template, styles, and copy.
function ssg(): Plugin {
  return {
    name: "cells-ssg",
    apply: "serve",
    // Serve /docs/* in dev by rendering ../celld/docs markdown per request —
    // in production these pages exist only as prerender.ts build output. The
    // specifier is assembled so esbuild leaves the import for Deno, which
    // resolves docs.ts's npm: imports natively.
    configureServer(server) {
      server.middlewares.use(async (req, res, next) => {
        const path = (req.url ?? "").split("?")[0];
        if (path !== "/docs" && !path.startsWith("/docs/")) return next();
        const { renderDocumentation } = await import(
          /* @vite-ignore */ "./docs" + ".ts"
        );
        const sources = [];
        for await (const e of Deno.readDir("../celld/docs")) {
          if (!e.isFile || !e.name.endsWith(".md")) continue;
          sources.push({
            filename: e.name,
            markdown: await Deno.readTextFile(`../celld/docs/${e.name}`),
          });
        }
        const want = path.replace(/\/+$/, "");
        const page = renderDocumentation(
          sources,
          '<link rel="stylesheet" href="/src/style.css">',
        ).find((p: { outputPath: string }) =>
          "/" + p.outputPath.replace(/\/?index\.html$/, "") === want
        );
        if (!page) return next();
        res.setHeader("content-type", "text/html; charset=utf-8");
        res.end(page.html);
      });
    },
    transformIndexHtml: {
      order: "pre",
      async handler(html, ctx) {
        const { renderToStaticMarkup } = await import("react-dom/server");
        const { createElement } = await import("react");
        const mod = await ctx.server!.ssrLoadModule("/src/App.tsx");
        return html.replace(
          "<!--app-html-->",
          renderToStaticMarkup(createElement(mod.default)),
        );
      },
    },
  };
}

export default defineConfig({
  plugins: [ssg(), cloudflare({ configPath: "../wrangler.jsonc" })],
  esbuild: { jsx: "automatic", jsxImportSource: "react" },
  build: { outDir: "dist", emptyOutDir: true },
});
