import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";

export class ServiceCell extends DurableObject {
  async fetch() {
    const calls = ((await this.ctx.storage.get("calls")) ?? 0) + 1;
    await this.ctx.storage.put("calls", calls);
    return Response.json({ source: "service-cell", calls });
  }
}

export class Calculator extends WorkerEntrypoint {
  add(left, right) {
    return { source: "service-rpc", sum: left + right };
  }
}

export default {
  fetch(request, env) {
    const path = new URL(request.url).pathname;
    if (path === "/cell") {
      return env.SERVICE_CELL.getByName("release-lab").fetch(request);
    }
    return Response.json({
      source: "service-fetch",
      label: env.RELEASE_LABEL,
    });
  },
};
