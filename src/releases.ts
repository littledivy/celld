/// <reference path="../worker-configuration.d.ts" />

export async function handleReleaseRequest(
  request: Request,
  env: Env,
): Promise<Response | null> {
  if (request.method !== "GET" && request.method !== "HEAD") return null;
  const url = new URL(request.url);
  if (!/^\/releases\/[A-Za-z0-9._-]+$/.test(url.pathname)) return null;

  const object = await env.ARTIFACTS.get(`public${url.pathname}`);
  if (!object) return new Response("Release not found.\n", { status: 404 });
  const headers = new Headers({
    "Cache-Control": "public, max-age=31536000, immutable",
    "Content-Type": "application/octet-stream",
    "Content-Disposition": `attachment; filename="${url.pathname.split("/").at(-1)}"`,
    "X-Content-Type-Options": "nosniff",
  });
  object.writeHttpMetadata(headers);
  headers.set("ETag", object.httpEtag);
  return new Response(request.method === "HEAD" ? null : object.body, { headers });
}
