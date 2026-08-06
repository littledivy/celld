// The same counter as stateful-cutover, reached by an RPC method instead of
// fetch. Until 2026-08-05 an RPC method's writes were never replicated: the
// reply was acknowledged, the bucket stayed empty, and a SIGKILL lost every
// acked write. `extends DurableObject` is what makes the methods reachable.
import { DurableObject } from "cloudflare:workers";

export class RpcCounter extends DurableObject {
  constructor(state, env) {
    super(state, env);
    this.storage = state.storage;
  }

  async bump() {
    const count = ((await this.storage.get("count")) ?? 0) + 1;
    await this.storage.put("count", count);
    return count;
  }
}

export default {
  async fetch(request, env) {
    const name = new URL(request.url).pathname.slice(1) || "default";
    return Response.json({ count: await env.COUNTER.getByName(name).bump() });
  },
};
