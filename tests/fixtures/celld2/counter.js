export class Counter {
  constructor(state) {
    this.state = state;
  }

  async fetch() {
    const count = (await this.state.storage.get("count")) ?? 0;
    await this.state.storage.put("count", count + 1);
    return new Response(String(count + 1), {
      headers: { "content-type": "text/plain" },
    });
  }
}

export default {
  fetch() {
    return new Response("stateless");
  },
};
