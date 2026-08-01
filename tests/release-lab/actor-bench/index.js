const MAX_HOPS = 256;
const MAX_RING_SIZE = 100_000;
const NAME_PATTERN = /^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/;

export class BenchActor {
  constructor(state, env) {
    this.state = state;
    this.env = env;
  }

  async fetch(request) {
    const url = new URL(request.url);
    if (url.pathname === "/_chain") return await this.chain(url);
    if (url.pathname === "/_ws") return this.webSocket(request);
    return Response.json({ error: "not_found" }, { status: 404 });
  }

  async chain(url) {
    const prefix = requiredName(url.searchParams.get("prefix"), "prefix");
    const size = boundedInteger(url.searchParams.get("size"), "size", 1, MAX_RING_SIZE);
    const current = boundedInteger(url.searchParams.get("current"), "current", 0, size - 1);
    const remaining = boundedInteger(url.searchParams.get("remaining"), "remaining", 0, MAX_HOPS);
    const completed = boundedInteger(url.searchParams.get("completed"), "completed", 0, MAX_HOPS);

    if (remaining === 0) {
      return Response.json({
        ok: true,
        prefix,
        size,
        hops: completed,
        final_index: current,
        actor_id: this.state.id.toString(),
        actor_name: this.state.id.name,
      });
    }

    const next = (current + 1) % size;
    const target = `${prefix}-${next}`;
    const nextUrl = new URL("http://actor.invalid/_chain");
    nextUrl.searchParams.set("prefix", prefix);
    nextUrl.searchParams.set("size", String(size));
    nextUrl.searchParams.set("current", String(next));
    nextUrl.searchParams.set("remaining", String(remaining - 1));
    nextUrl.searchParams.set("completed", String(completed + 1));
    return await this.env.ACTOR.getByName(target).fetch(nextUrl);
  }

  webSocket(request) {
    if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
      return Response.json({ error: "upgrade_required" }, { status: 426 });
    }
    const pair = new WebSocketPair();
    const server = pair[0];
    this.state.acceptWebSocket(server);
    server.send("ready");
    return new Response(null, { status: 101, webSocket: pair[1] });
  }

  webSocketMessage(socket, message) {
    socket.send(message);
  }
}

export default {
  fetch(request, env) {
    try {
      const url = new URL(request.url);
      if (url.pathname === "/health") {
        return Response.json({ ok: true, workload: "actor-bench-v1" });
      }
      if (url.pathname === "/ws") {
        const name = requiredName(url.searchParams.get("name"), "name");
        return env.ACTOR.getByName(name).fetch(
          new Request("http://actor.invalid/_ws", request),
        );
      }
      if (url.pathname === "/touch") {
        const prefix = requiredName(url.searchParams.get("prefix"), "prefix");
        const size = boundedInteger(
          url.searchParams.get("size"),
          "size",
          1,
          MAX_RING_SIZE,
        );
        const current = boundedInteger(
          url.searchParams.get("current"),
          "current",
          0,
          size - 1,
        );
        const actorUrl = chainUrl({ prefix, size, current, remaining: 0, completed: 0 });
        return env.ACTOR.getByName(`${prefix}-${current}`).fetch(actorUrl);
      }

      const plan = chainPlan(url);
      const actorUrl = chainUrl({
        prefix: plan.prefix,
        size: plan.size,
        current: plan.start,
        remaining: plan.hops,
        completed: 0,
      });
      return env.ACTOR.getByName(`${plan.prefix}-${plan.start}`).fetch(actorUrl);
    } catch (error) {
      return Response.json({ error: String(error?.message ?? error) }, { status: 400 });
    }
  },
};

function chainUrl({ prefix, size, current, remaining, completed }) {
  const actorUrl = new URL("http://actor.invalid/_chain");
  actorUrl.searchParams.set("prefix", prefix);
  actorUrl.searchParams.set("size", String(size));
  actorUrl.searchParams.set("current", String(current));
  actorUrl.searchParams.set("remaining", String(remaining));
  actorUrl.searchParams.set("completed", String(completed));
  return actorUrl;
}

function chainPlan(url) {
  const prefix = requiredName(url.searchParams.get("prefix") ?? "bench", "prefix");
  switch (url.pathname) {
    case "/self":
      return { prefix, size: 1, start: 0, hops: 1 };
    case "/pair":
      return { prefix, size: 2, start: 0, hops: 1 };
    case "/cycle":
      return { prefix, size: 2, start: 0, hops: 2 };
    case "/waterfall": {
      const hops = boundedInteger(url.searchParams.get("hops"), "hops", 1, MAX_HOPS);
      return { prefix, size: hops + 1, start: 0, hops };
    }
    case "/ring": {
      const size = boundedInteger(url.searchParams.get("size"), "size", 1, MAX_RING_SIZE);
      const start = boundedInteger(url.searchParams.get("start") ?? "0", "start", 0, size - 1);
      const hops = boundedInteger(url.searchParams.get("hops"), "hops", 1, MAX_HOPS);
      return { prefix, size, start, hops };
    }
    default:
      throw new Error("not_found");
  }
}

function requiredName(value, field) {
  if (value === null || !NAME_PATTERN.test(value)) {
    throw new Error(`${field} must match ${NAME_PATTERN}`);
  }
  return value;
}

function boundedInteger(value, field, minimum, maximum) {
  if (value === null || !/^(0|[1-9][0-9]*)$/.test(value)) {
    throw new Error(`${field} must be an integer`);
  }
  const parsed = Number(value);
  if (!Number.isSafeInteger(parsed) || parsed < minimum || parsed > maximum) {
    throw new Error(`${field} must be between ${minimum} and ${maximum}`);
  }
  return parsed;
}
