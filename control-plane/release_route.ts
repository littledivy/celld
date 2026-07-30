export interface ReleaseRoute {
  key: string;
  cacheControl: string;
  contentType: string;
  downloadName?: string;
}

const IMMUTABLE_CACHE = "public, max-age=31536000, immutable";
const CHANNEL_CACHE = "no-store";

export function releaseRoute(pathname: string): ReleaseRoute | null {
  const channel = pathname.match(/^\/releases\/channels\/(edge|stable)$/);
  if (channel) {
    return {
      key: `public${pathname}`,
      cacheControl: CHANNEL_CACHE,
      contentType: "text/plain; charset=utf-8",
    };
  }

  const release = pathname.match(
    /^\/releases\/([0-9a-f]{40}|[0-9a-f]{64})\/([A-Za-z0-9._-]+)$/,
  );
  if (release) {
    const name = release[2];
    return {
      key: `public${pathname}`,
      cacheControl: IMMUTABLE_CACHE,
      contentType: contentType(name),
      downloadName: name.endsWith(".gz") ? name : undefined,
    };
  }

  // Transitional compatibility for the first pinned Linux artifact.
  const legacy = pathname.match(/^\/releases\/([A-Za-z0-9._-]+)$/);
  if (legacy) {
    return {
      key: `public${pathname}`,
      cacheControl: IMMUTABLE_CACHE,
      contentType: contentType(legacy[1]),
      downloadName: legacy[1].endsWith(".gz") ? legacy[1] : undefined,
    };
  }

  return null;
}

function contentType(name: string): string {
  if (name.endsWith(".json")) return "application/json; charset=utf-8";
  if (name.endsWith(".md")) return "text/markdown; charset=utf-8";
  if (name === "SHA256SUMS" || name.endsWith(".sha256")) {
    return "text/plain; charset=utf-8";
  }
  if (name.endsWith(".gz")) return "application/gzip";
  return "application/octet-stream";
}
