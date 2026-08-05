import { VERSION } from "./version.js";

export function checksum(seed, iterations) {
  let value = seed >>> 0;
  for (let index = 0; index < iterations; index++) {
    value = Math.imul(value ^ index, 0x9e3779b1) >>> 0;
    value = ((value << 13) | (value >>> 19)) >>> 0;
  }
  return value;
}

function integer(search, name, maximum) {
  const raw = search.get(name);
  const value = raw === null ? NaN : Number(raw);
  if (!Number.isSafeInteger(value) || value < 0 || value > maximum) {
    throw new RangeError(`${name} must be an integer between 0 and ${maximum}`);
  }
  return value;
}

export default {
  fetch(request) {
    const url = new URL(request.url);
    try {
      const seed = integer(url.searchParams, "seed", 0xffff_ffff);
      if (url.pathname === "/worker/noop") {
        return Response.json({ source: "worker", version: VERSION, profile: "noop", seed });
      }
      // A request that occupies its lane for a wall-clock interval without
      // burning CPU: the shape that exposes head-of-line blocking, since
      // `CELLD_WORKERS` bounds concurrent ingress entries.
      if (url.pathname === "/worker/slow") {
        const ms = integer(url.searchParams, "ms", 60_000);
        return scheduler.wait(ms).then(() =>
          Response.json({ source: "worker", version: VERSION, profile: "slow", seed, ms })
        );
      }
      // A response body of a requested size, streamed by the runtime: the
      // shape that measures the proxy and egress path rather than dispatch.
      if (url.pathname === "/worker/payload") {
        const bytes = integer(url.searchParams, "bytes", 16_777_216);
        return new Response("x".repeat(bytes), {
          headers: { "content-type": "application/octet-stream" },
        });
      }
      if (url.pathname === "/worker/cpu") {
        const iterations = integer(url.searchParams, "iterations", 10_000_000);
        return Response.json({
          source: "worker",
          version: VERSION,
          profile: "cpu",
          seed,
          iterations,
          checksum: checksum(seed, iterations),
        });
      }
      return new Response("worker benchmark route not found", { status: 404 });
    } catch (error) {
      return Response.json({ error: String(error) }, { status: 400 });
    }
  },
};
