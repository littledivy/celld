import { VERSION } from "./version.js";

export class CutoverCounter {
  constructor(state) {
    this.storage = state.storage;
  }

  async fetch() {
    const count = (await this.storage.get("count")) ?? 0;
    const createdBy = (await this.storage.get("created_by")) ?? VERSION;
    await this.storage.put({ count: count + 1, created_by: createdBy });
    return Response.json({
      source: "stateful-cutover",
      version: VERSION,
      created_by: createdBy,
      count: count + 1,
    });
  }
}

export default {
  fetch(request, env) {
    const name = new URL(request.url).pathname.slice(1) || "default";
    const id = env.CUTOVER.idFromName(name);
    return env.CUTOVER.get(id).fetch(request);
  },
};
