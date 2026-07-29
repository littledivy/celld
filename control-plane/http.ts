/** The `waitUntil` half of an ExecutionContext, for deferred background work. */
export interface BackgroundTasks {
  waitUntil(promise: Promise<unknown>): void;
}

export function parseCookies(header: string | null): Map<string, string> {
  const cookies = new Map<string, string>();
  if (!header) return cookies;

  for (const pair of header.split(";")) {
    const separator = pair.indexOf("=");
    if (separator < 0) continue;
    const name = pair.slice(0, separator).trim();
    const value = pair.slice(separator + 1).trim();
    if (name) cookies.set(name, value);
  }
  return cookies;
}

export function cookie(
  name: string,
  value: string,
  options: {
    maxAge: number;
    secure: boolean;
  },
): string {
  const attributes = [
    `${name}=${value}`,
    "Path=/",
    "HttpOnly",
    "SameSite=Lax",
    `Max-Age=${Math.max(0, Math.floor(options.maxAge))}`,
  ];
  if (options.secure) attributes.push("Secure");
  return attributes.join("; ");
}

export function normalizeReturnTo(value: string | null): string {
  if (
    !value ||
    !value.startsWith("/") ||
    value.startsWith("//") ||
    value.includes("\\")
  ) {
    return "/";
  }

  const base = new URL("https://console.invalid");
  const target = new URL(value, base);
  if (target.origin !== base.origin) return "/";
  return `${target.pathname}${target.search}${target.hash}`;
}

export function sameOriginForm(request: Request): boolean {
  const requestOrigin = new URL(request.url).origin;
  const origin = request.headers.get("Origin");
  if (origin !== null && origin !== "null") return origin === requestOrigin;

  // Some browsers omit Origin or privacy-reduce it to the literal `null` on
  // same-origin navigational form POSTs under `Referrer-Policy: no-referrer`.
  // Fetch Metadata is browser-controlled and preserves the CSRF boundary
  // even though our no-referrer policy deliberately suppresses Referer.
  return request.headers.get("Sec-Fetch-Site") === "same-origin";
}

export function json(value: unknown, init: ResponseInit = {}): Response {
  const headers = new Headers(init.headers);
  headers.set("Content-Type", "application/json; charset=utf-8");
  headers.set("Cache-Control", "no-store");
  return new Response(JSON.stringify(value), { ...init, headers });
}

export function html(value: string, init: ResponseInit = {}): Response {
  const headers = new Headers(init.headers);
  headers.set("Content-Type", "text/html; charset=utf-8");
  headers.set("Cache-Control", "no-store");
  headers.set(
    "Content-Security-Policy",
    "default-src 'none'; img-src https://lh3.googleusercontent.com; " +
      "style-src 'unsafe-inline'; script-src 'self'; connect-src 'self'; " +
      "form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
  );
  headers.set("Referrer-Policy", "no-referrer");
  headers.set("X-Content-Type-Options", "nosniff");
  return new Response(value, { ...init, headers });
}

/** Structured log line. One JSON object per event, for wrangler tail. */
export function logEvent(event: string, fields: Record<string, unknown>): void {
  console.log(JSON.stringify({ event, ...fields }));
}

/** Error text safe to persist or log: bearer tokens stripped, length capped. */
export function safeError(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  return message.replace(/Bearer\s+\S+/gi, "Bearer [redacted]").slice(0, 500);
}
