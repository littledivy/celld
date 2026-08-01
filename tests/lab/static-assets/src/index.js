export default {
  fetch(request) {
    const url = new URL(request.url);
    if (url.pathname === "/api/health") {
      return Response.json({ ok: true, source: "worker" });
    }
    return new Response("worker route not found", { status: 404 });
  },
};
