/// <reference path="../worker-configuration.d.ts" />

import { releaseRoute } from "./release_route.ts";

export async function handleReleaseRequest(
  request: Request,
  env: Env,
): Promise<Response | null> {
  if (request.method !== "GET" && request.method !== "HEAD") return null;
  const url = new URL(request.url);
  const route = releaseRoute(url.pathname);
  if (!route) return null;

  const object = await env.ARTIFACTS.get(route.key);
  if (!object) return new Response("Release not found.\n", { status: 404 });
  const headers = new Headers();
  object.writeHttpMetadata(headers);
  headers.set("Cache-Control", route.cacheControl);
  headers.set("Content-Type", route.contentType);
  headers.set("X-Content-Type-Options", "nosniff");
  headers.set("ETag", object.httpEtag);
  if (route.downloadName) {
    headers.set("Content-Disposition", `attachment; filename="${route.downloadName}"`);
  }
  return new Response(request.method === "HEAD" ? null : object.body, { headers });
}
