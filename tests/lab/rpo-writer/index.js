// RPO validation fixture. Each `/w/<cell>/write?seq=N` appends a durable row;
// a 200 means the output gate proved the row replicated before answering. A
// `/w/<cell>/max` read reports the surviving high-water seq after a restart.
export class Writer {
  constructor(state) {
    this.sql = state.storage.sql;
    this.sql.exec("CREATE TABLE IF NOT EXISTS log(seq INTEGER PRIMARY KEY)");
    this.sql.exec("CREATE TABLE IF NOT EXISTS mix_ops(op TEXT PRIMARY KEY)");
  }
  fetch(request) {
    const url = new URL(request.url);
    if (url.pathname.endsWith("/write")) {
      const op = url.searchParams.get("op");
      if (op !== null) {
        this.sql.exec("INSERT OR IGNORE INTO mix_ops(op) VALUES (?)", op);
        return new Response(op);
      }
      const seq = Number(url.searchParams.get("seq") ?? "0");
      this.sql.exec("INSERT OR IGNORE INTO log(seq) VALUES (?)", seq);
      return new Response(String(seq));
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
