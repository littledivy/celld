const small = JSON.stringify({ data: "x".repeat(2 * 1024) });
const large = JSON.stringify({ data: "x".repeat(20 * 1024) });
const headers = { "content-type": "application/json" };

export class Bench {
  fetch(request) {
    const body = new URL(request.url).pathname === "/large" ? large : small;
    return new Response(body, { headers });
  }
}

export default {
  fetch(request, env) {
    return env.BENCH.getByName("b1").fetch(request);
  },
};
