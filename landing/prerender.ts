// Static prerender: render the React page to HTML and inject it into the
// index.html that `vite build` produced. Runs under Deno, which compiles the
// .tsx natively — no server bundle, no hydration. Output is pure static HTML.
import { renderToStaticMarkup } from "react-dom/server";
import { createElement } from "react";
import App from "./src/App.tsx";

const file = "dist/client/index.html";
const tpl = await Deno.readTextFile(file);
const html = renderToStaticMarkup(createElement(App));
await Deno.writeTextFile(file, tpl.replace("<!--app-html-->", html));
console.log(`prerendered ${html.length} bytes → ${file}`);
Deno.exit(0);
