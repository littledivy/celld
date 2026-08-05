// A handler that awaits without burning CPU, and one that answers at once.
// An awaiting request must not occupy the isolate: with a single worker,
// the fast route has to answer while the slow one is still waiting.
export default {
  async fetch(request) {
    const url = new URL(request.url);
    if (url.pathname === "/slow") {
      const ms = Number(url.searchParams.get("ms") ?? "1000");
      await scheduler.wait(ms);
      return new Response(`slept ${ms}`);
    }
    return new Response("fast");
  },
};
