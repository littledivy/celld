// RPO validation fixture. Each `/w/<cell>/write?seq=N` appends a durable row;
// a 200 means the output gate proved the row replicated before answering. A
// `/w/<cell>/max` read reports the surviving high-water seq after a restart.
export class Writer {
  constructor(state) {
    this.sql = state.storage.sql;
    this.sql.exec("CREATE TABLE IF NOT EXISTS log(seq INTEGER PRIMARY KEY)");
  }
  fetch(request) {
    const url = new URL(request.url);
    if (url.pathname.endsWith("/write")) {
      const seq = Number(url.searchParams.get("seq") ?? "0");
      this.sql.exec("INSERT OR IGNORE INTO log(seq) VALUES (?)", seq);
      return new Response(String(seq));
    }
    if (url.pathname.endsWith("/dump")) {
      // The hole-proof audit read: every stored seq. A max-based check
      // cannot see an interior hole once later writes rebuild the max;
      // the ledger verifies acked ⊆ stored against this instead.
      const rows = this.sql.exec("SELECT seq FROM log ORDER BY seq").toArray();
      return new Response(rows.map((r) => r.seq).join(","));
    }
    if (url.pathname.endsWith("/max")) {
      const row = this.sql
        .exec("SELECT COALESCE(MAX(seq), 0) AS m FROM log")
        .toArray()[0];
      return new Response(String(row.m));
    }
    return new Response("ok");
  }
}
export default {
  fetch(request, env) {
    const url = new URL(request.url);
    const m = /^\/w\/([^/]+)/.exec(url.pathname);
    const name = m ? m[1] : "default";
    return env.WRITER.getByName(name).fetch(request);
  },
};
