export default {
  async fetch(request, env) {
    const path = new URL(request.url).pathname;
    if (path === "/rpc") {
      return Response.json(await env.CALCULATOR.add(20, 22));
    }
    if (path === "/cell") {
      return env.TARGET.fetch("http://service/cell");
    }
    return env.TARGET.fetch("http://service/fetch");
  },
};
