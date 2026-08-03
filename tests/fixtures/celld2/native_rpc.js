import { DurableObject } from "cloudflare:workers";

export class RpcActor extends DurableObject {
  async inspect(input, bytes) {
    const calls = ((await this.ctx.storage.get("calls")) ?? 0) + 1;
    await this.ctx.storage.put("calls", calls);
    return {
      calls,
      sum: input.left + input.right,
      bytes: new Uint8Array([...bytes, 255]),
      map: new Map([["answer", 42]]),
    };
  }
}

export default {
  async fetch(_request, env) {
    const actor = env.RPC.get(env.RPC.idFromName("native-rpc"));
    const result = await actor.inspect({ left: 20, right: 22 }, new Uint8Array([1, 2, 3]));
    return Response.json({
      calls: result.calls,
      sum: result.sum,
      bytes: Array.from(result.bytes),
      answer: result.map.get("answer"),
    });
  },
};
