import { Marked, Renderer } from "npm:marked@18.0.7";
// @ts-types="./hljs.d.ts"
import hljs from "npm:highlight.js@11.11.1/lib/core";
// @ts-types="./hljs-language.d.ts"
import langBash from "npm:highlight.js@11.11.1/lib/languages/bash";
// @ts-types="./hljs-language.d.ts"
import langSql from "npm:highlight.js@11.11.1/lib/languages/sql";
// @ts-types="./hljs-language.d.ts"
import langJs from "npm:highlight.js@11.11.1/lib/languages/javascript";
// @ts-types="./hljs-language.d.ts"
import langJson from "npm:highlight.js@11.11.1/lib/languages/json";

// Build-time syntax highlighting: the site ships no client JS beyond
// enhance.js, so tokens are baked into the prerendered HTML. Only the
// languages the docs actually use are registered.
hljs.registerLanguage("bash", langBash);
hljs.registerLanguage("sh", langBash);
hljs.registerLanguage("sql", langSql);
hljs.registerLanguage("js", langJs);
hljs.registerLanguage("javascript", langJs);
hljs.registerLanguage("json", langJson);
hljs.registerLanguage("jsonc", langJson);

export interface DocumentationSource {
  filename: string;
  markdown: string;
}

export interface RenderedDocumentation {
  outputPath: string;
  html: string;
}

interface DocumentationPage {
  filename: string;
  slug: string;
  title: string;
  markdown: string;
}

export function renderDocumentation(
  sources: DocumentationSource[],
  stylesheetTags: string,
): RenderedDocumentation[] {
  const pages = sources.map((source) => ({
    ...source,
    slug: source.filename === "README.md"
      ? ""
      : source.filename.replace(/\.md$/i, ""),
    title: firstHeading(source.markdown) ?? source.filename.replace(/\.md$/i, ""),
  })).sort((left, right) => {
    if (left.filename === "README.md") return -1;
    if (right.filename === "README.md") return 1;
    return left.title.localeCompare(right.title);
  });

  if (!pages.some((page) => page.filename === "README.md")) {
    throw new Error("celld/docs/README.md is required");
  }

  return pages.map((page) => {
    const body = renderMarkdown(page);
    const outputPath = page.slug
      ? `docs/${page.slug}/index.html`
      : "docs/index.html";
    return {
      outputPath,
      html: pageTemplate(page, pages, body, stylesheetTags),
    };
  });
}

function renderMarkdown(page: DocumentationPage): string {
  const renderer = new Renderer();
  const headingCounts = new Map<string, number>();

  renderer.heading = function ({ tokens, depth, text }) {
    const base = headingSlug(text) || "section";
    const count = headingCounts.get(base) ?? 0;
    headingCounts.set(base, count + 1);
    const id = count === 0 ? base : `${base}-${count + 1}`;
    return `<h${depth} id="${id}">${this.parser.parseInline(tokens)}</h${depth}>\n`;
  };

  renderer.code = function ({ text, lang }) {
    const language = (lang ?? "").trim().toLowerCase();
    if (language && hljs.getLanguage(language)) {
      const { value } = hljs.highlight(text, { language });
      return `<pre><code class="hljs language-${language}">${value}</code></pre>\n`;
    }
    return `<pre><code>${escapeHtml(text)}</code></pre>\n`;
  };

  renderer.link = function ({ href, title, tokens }) {
    const resolved = documentationHref(href);
    const titleAttribute = title ? ` title="${escapeAttribute(title)}"` : "";
    return `<a href="${escapeAttribute(resolved)}"${titleAttribute}>${
      this.parser.parseInline(tokens)
    }</a>`;
  };

  return new Marked({ gfm: true, renderer }).parse(page.markdown) as string;
}

function pageTemplate(
  page: DocumentationPage,
  pages: DocumentationPage[],
  body: string,
  stylesheetTags: string,
): string {
  const navigation = pages.map((candidate) => {
    const href = candidate.slug ? `/docs/${candidate.slug}` : "/docs";
    const current = candidate.filename === page.filename ? ' aria-current="page"' : "";
    return `<a href="${href}"${current}>${escapeHtml(candidate.title)}</a>`;
  }).join("");
  return shell({
    title: escapeHtml(page.title),
    canonicalPath: page.slug ? `/docs/${page.slug}` : "/docs",
    stylesheetTags,
    main: `<main class="wrap docs-layout">
    <aside class="docs-nav" aria-label="Documentation">${navigation}</aside>
    <article class="docs-content">${body}
    </article>
  </main>`,
  });
}

// A missing page used to answer with a JSON error object, which tells a
// reader nothing and offers no way back.
export function renderNotFound(stylesheetTags: string): string {
  return shell({
    title: "Not found",
    canonicalPath: null,
    stylesheetTags,
    main: `<main class="wrap docs-layout one-column">
    <article class="docs-content">
      <h1>Page not found</h1>
      <p>That address does not exist on celld.dev.</p>
      <p><a href="/">Start at the home page</a>, read the
      <a href="/docs">documentation</a>, or browse the
      <a href="https://github.com/denoland/celld">source</a>.</p>
    </article>
  </main>`,
  });
}

function shell(
  { title, canonicalPath, main, stylesheetTags }: {
    title: string;
    canonicalPath: string | null;
    main: string;
    stylesheetTags: string;
  },
): string {
  const canonical = canonicalPath
    ? `\n  <link rel="canonical" href="https://celld.dev${canonicalPath}" />`
    : "";
  return `<!doctype html>
<html lang="en" data-theme="light">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>${title} · celld</title>
  <meta name="description" content="Documentation for the self-hosted celld runtime." />${canonical}
  <link rel="icon" href="/cells-mark.svg" />
  ${stylesheetTags}
</head>
<body class="docs-body">
  <header class="docs-header">
    <div class="wrap docs-header-inner">
      <a class="docs-brand mono" href="/"><span class="mark docs-mark"></span>celld</a>
      <nav aria-label="Documentation links">
        <a href="https://github.com/denoland/celld">source</a>
        <a href="/">celld.dev</a>
      </nav>
    </div>
  </header>
  ${main}
  <footer class="docs-footer">
    <div class="wrap">celld is Apache-2.0 licensed. Documentation is generated from
      <code>celld/docs/</code>.</div>
  </footer>
</body>
</html>
`;
}

function firstHeading(markdown: string): string | null {
  return markdown.match(/^#\s+(.+)$/m)?.[1].trim() ?? null;
}

function headingSlug(value: string): string {
  return value
    .toLowerCase()
    .replace(/<[^>]+>/g, "")
    .replace(/[`*_~]/g, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
}

function documentationHref(href: string): string {
  if (
    href.startsWith("#") ||
    href.startsWith("/") ||
    /^[a-z][a-z0-9+.-]*:/i.test(href)
  ) {
    return href;
  }

  const [path, fragment] = href.split("#", 2);
  if (!path.toLowerCase().endsWith(".md")) return href;

  const suffix = fragment ? `#${fragment}` : "";
  const normalized = path.replace(/^\.\//, "");
  if (normalized === "README.md") return `/docs${suffix}`;
  if (normalized.startsWith("../")) {
    return `https://github.com/denoland/celld/blob/main/${
      normalized.slice(3)
    }${suffix}`;
  }
  return `/docs/${normalized.replace(/\.md$/i, "")}${suffix}`;
}

function escapeAttribute(value: string): string {
  return escapeHtml(value).replaceAll("`", "&#96;");
}

function escapeHtml(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
}
