export default {
  fetch(request) {
    const url = new URL(request.url);
    return new Response(
      JSON.stringify({
        message: "Hello from Managed Control Plane deploy 2",
        path: url.pathname,
      }),
      { headers: { "content-type": "application/json" } },
    );
  },
};
