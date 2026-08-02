// Drive the outbound-WebSocket probe through both delivery paths and report
// them side by side. Targets any list of celld ingresses, so the same script
// runs against loopback and against the fleet.
//
//   deno run -A ws-client-bench.ts --ingress http://127.0.0.1:8080 \
//     --target ws://127.0.0.1:9999 --seconds 60 --concurrency 64 --cells 200

interface Options {
  ingresses: string[];
  target: string;
  seconds: number;
  concurrency: number;
  cells: number;
  messages: number;
  binary: boolean;
  requestTimeoutMs: number;
}

interface Outcome {
  ok: boolean;
  stage?: string;
  opened_ms?: number;
  total_ms?: number;
}

function percentile(values: number[], q: number): number {
  if (values.length === 0) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * q))];
}

async function drivePath(
  path: "do" | "worker",
  options: Options,
): Promise<Record<string, unknown>> {
  const deadline = performance.now() + options.seconds * 1000;
  const opened: number[] = [];
  const total: number[] = [];
  const failures: Record<string, number> = {};
  let requests = 0;
  let successes = 0;
  let index = 0;

  const worker = async () => {
    while (performance.now() < deadline) {
      const seq = index++;
      const ingress = options.ingresses[seq % options.ingresses.length];
      const url = new URL(`/${path}`, ingress);
      url.searchParams.set("target", options.target);
      url.searchParams.set("messages", String(options.messages));
      if (options.binary) url.searchParams.set("binary", "1");
      if (path === "do") {
        url.searchParams.set("cell", `ws-client-${seq % options.cells}`);
      }
      requests++;
      try {
        const response = await fetch(url, {
          signal: AbortSignal.timeout(options.requestTimeoutMs),
        });
        const body = await response.json() as Outcome;
        if (body.ok) {
          successes++;
          if (typeof body.opened_ms === "number") opened.push(body.opened_ms);
          if (typeof body.total_ms === "number") total.push(body.total_ms);
        } else {
          const key = body.stage ?? "unknown";
          failures[key] = (failures[key] ?? 0) + 1;
        }
      } catch (error) {
        const key = error instanceof Error ? error.name : "throw";
        failures[key] = (failures[key] ?? 0) + 1;
      }
    }
  };

  const started = performance.now();
  await Promise.all(
    Array.from({ length: options.concurrency }, () => worker()),
  );
  const elapsed = (performance.now() - started) / 1000;
  return {
    path,
    requests,
    successes,
    failures: requests - successes,
    failure_kinds: failures,
    requests_per_second: Number((requests / elapsed).toFixed(2)),
    open_ms: {
      p50: percentile(opened, 0.5),
      p95: percentile(opened, 0.95),
      p99: percentile(opened, 0.99),
    },
    exchange_ms: {
      p50: percentile(total, 0.5),
      p95: percentile(total, 0.95),
      p99: percentile(total, 0.99),
    },
  };
}

function flag(name: string, fallback: string): string {
  const index = Deno.args.indexOf(`--${name}`);
  return index >= 0 ? Deno.args[index + 1] : fallback;
}

const options: Options = {
  ingresses: flag("ingress", "http://127.0.0.1:8080").split(","),
  target: flag("target", "ws://127.0.0.1:9999"),
  seconds: Number(flag("seconds", "30")),
  concurrency: Number(flag("concurrency", "32")),
  cells: Number(flag("cells", "100")),
  messages: Number(flag("messages", "4")),
  binary: Deno.args.includes("--binary"),
  requestTimeoutMs: Number(flag("request-timeout-ms", "30000")),
};

const paths: ("do" | "worker")[] = Deno.args.includes("--only-worker")
  ? ["worker"]
  : Deno.args.includes("--only-do")
  ? ["do"]
  : ["do", "worker"];

const results = [];
for (const path of paths) {
  results.push(await drivePath(path, options));
}
console.log(JSON.stringify({ options, results }, null, 2));
