// A cell that reports what it remembers in memory, what it holds in storage,
// and the name it was addressed by. A residency keeps the field; an eviction
// must not, because the constructor runs again on the next event.
export class Instance {
  constructor(state) {
    this.state = state;
    this.remembered = null;
  }

  async fetch() {
    const remembered = this.remembered;
    this.remembered = "yes";
    await this.state.storage.put("stored", "written");
    return Response.json({
      remembered,
      stored: (await this.state.storage.get("stored")) ?? null,
      name: this.state.id.name ?? null,
    });
  }
}

export default {
  fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/cell") {
      const name = url.searchParams.get("name") ?? "default";
      return env.INSTANCE.get(env.INSTANCE.idFromName(name)).fetch(request);
    }
    return new Response("stateless");
  },
};
