// One cell holds a stub another cell returned, and breaks it through that
// stub. Both live in one isolate, which is what lets the stub stay local. A
// breakage and a stub belong to the residency that minted them, so an eviction
// of the keeper must clear both.
import { DurableObject, RpcTarget } from "cloudflare:workers";

class Handle extends RpcTarget {
  constructor(actor) {
    super();
    this.actor = actor;
  }

  ping() {
    return "handle";
  }

  breakActor() {
    this.actor.ctx.abort(new Error("broken by the test"));
  }
}

export class Keeper extends DurableObject {
  handle() {
    return new Handle(this);
  }

  ping() {
    return "pong";
  }
}

export class Holder extends DurableObject {
  keeper() {
    return this.env.KEEPER.get(this.env.KEEPER.idFromName("keeper"));
  }

  async hold() {
    this.held = await this.keeper().handle();
    return await this.held.ping();
  }

  async callHeld() {
    return await this.held.ping();
  }

  async breakKeeper() {
    return await this.held.breakActor();
  }
}

const report = async (f) => {
  try {
    return Response.json({ ok: (await f()) ?? null });
  } catch (error) {
    return Response.json({ error: String(error.message ?? error) });
  }
};

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const holder = env.HOLDER.get(env.HOLDER.idFromName("holder"));
    const keeper = env.KEEPER.get(env.KEEPER.idFromName("keeper"));
    if (url.pathname === "/hold") return await report(() => holder.hold());
    if (url.pathname === "/held") return await report(() => holder.callHeld());
    if (url.pathname === "/break") return await report(() => holder.breakKeeper());
    return await report(() => keeper.ping());
  },
};
