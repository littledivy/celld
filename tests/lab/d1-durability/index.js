// A D1 counter. Every bump is one acknowledged write against the database
// cell, so a cold restore must answer with every bump that was acknowledged
// before the node died.
export default {
  async fetch(_request, env) {
    await env.DB.exec(
      "CREATE TABLE IF NOT EXISTS counter (id INTEGER PRIMARY KEY, n INTEGER);",
    );
    const result = await env.DB.prepare(
      "INSERT INTO counter (id, n) VALUES (1, 1) " +
        "ON CONFLICT(id) DO UPDATE SET n = n + 1 RETURNING n",
    ).first("n");
    return Response.json({ count: result });
  },
};
