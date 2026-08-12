// Minimal types for the build-time highlighter. highlight.js's own
// declarations reference DOM libs, which leak into the repo-wide check
// program and re-type web streams for unrelated files; these shims keep
// the graph DOM-free.
export interface MinimalHighlighter {
  registerLanguage(name: string, language: unknown): void;
  getLanguage(name: string): unknown;
  highlight(code: string, options: { language: string }): { value: string };
}
declare const hljs: MinimalHighlighter;
export default hljs;
