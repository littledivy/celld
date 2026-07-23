import { defineConfig } from "vite";

// Static marketing site. Vite processes index.html, hashes the CSS/JS assets,
// and emits a fully static bundle to dist/ that the control plane (or any
// static host / Deno Deploy) can serve. The page renders without JavaScript;
// the one script is progressive enhancement (theme toggle + copy button).
export default defineConfig({
  build: { outDir: "dist", emptyOutDir: true },
});
