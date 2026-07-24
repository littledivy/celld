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
