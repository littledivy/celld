// Echoes the URL the Worker sees, which is the whole subject of the
// X-Forwarded-Host / X-Forwarded-Proto trust decision: applications route on
// this hostname and build absolute links from it.
export default {
  fetch(request) {
    return new Response(request.url, {
      headers: { "content-type": "text/plain" },
    });
  },
};
