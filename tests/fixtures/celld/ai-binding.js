export class Counter {
  fetch() {
    return new Response("unused");
  }
}

export default {
  async fetch(request, env) {
    const binding = env.MODEL ?? env.AI;
    if (!binding) return new Response("AI binding disabled", { status: 501 });
    const result = await binding.run("test-model", {
      prompt: await request.text(),
    });
    return Response.json({
      binding: env.MODEL ? "MODEL" : "AI",
      result,
    });
  },
};
