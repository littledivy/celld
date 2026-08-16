// The fleet-posture batteries: the log tier's cross-posture seam, exercised
// through real processes. The modes suites elsewhere pin
// CELLD_DURABILITY=bucket because they assert pre-fleet-default semantics;
// this file is where the fleet default earns runtime coverage.
import assert from "node:assert/strict";
import {
  availableLoopbackPort,
  binary,
  managedBucket,
  origin,
  stop,
  waitForBody,
} from "./modes_shared.ts";

// The 0.3.0 upgrade seam (option A, wiki/designs/optimizing-writes.md): a
// BUCKET-posture node takes over from a dead FLEET-posture owner whose acked
// tail exists only on a follower's disk. The all-posture takeover gate must
// read `log/<owner>.json`, find it Open, and run node-log recovery before
// `read_or_seal` fixes a cut — the hole-proof audit measured 1,304 acked
// writes lost at exactly this seam when the gate was posture-conditional.
export async function bucketPostureTakeoverRecoversFleetTail(): Promise<void> {
  const source = `
    export class Counter {
      constructor(state) {
        this.storage = state.storage;
      }
      async fetch() {
        const value = (await this.storage.get("value") ?? 0) + 1;
        await this.storage.put("value", value);
        return new Response(String(value));
      }
    }
    export default {
      async fetch(request, env) {
        const url = new URL(request.url);
        if (url.pathname === "/health") return new Response("ready");
        const id = env.COUNTER.idFromName("posture-seam");
        try {
          const response = await env.COUNTER.get(id).fetch("http://counter/");
          return new Response(await response.text(), {
            status: response.status,
          });
        } catch (error) {
          return new Response(String(error?.name ?? error), { status: 503 });
        }
      }
    };`;
  const bucket = managedBucket(source, {
    doClasses: ["Counter"],
    sqliteClasses: ["Counter"],
    rawMetadata: {
      bindings: [{
        type: "durable_object_namespace",
        name: "COUNTER",
        class_name: "Counter",
      }],
    },
  });
  const nodes = [
    { name: "seam-follower", durability: "bucket" },
    { name: "seam-taker", durability: "bucket" },
    { name: "seam-leader", durability: "fleet" },
  ];
  const runtimes = await Promise.all(
    nodes.map((node) => Deno.makeTempDir({ prefix: `${node.name}-` })),
  );
  const ports: number[] = [];
  while (ports.length < nodes.length) {
    const port = availableLoopbackPort();
    if (!ports.includes(port)) ports.push(port);
  }
  const children: Deno.ChildProcess[] = [];
  const logs: Promise<string>[] = [];
  const start = (index: number) => {
    const node = nodes[index];
    const child = new Deno.Command(binary, {
      args: [
        "--bucket",
        "s3://managed-test",
        "--endpoint",
        origin(bucket.server),
        "--listen",
        `127.0.0.1:${ports[index]}`,
      ],
      env: {
        TMPDIR: runtimes[index],
        CELLD_NODE: node.name,
        CELLD_TTL_MS: "1000",
        CELLD_DURABILITY: node.durability,
        // Paced tiering parked: nothing the leader acks may reach the
        // bucket before the kill, or the test decays into today's
        // bucket-complete path and proves nothing.
        CELLD_LOG_FLUSH_MS: "3600000",
        CELLD_IDLE_EVICT_S: "3600",
        CELLD_CLOUD_RESTART_ON_DEPLOY: "0",
        AWS_ACCESS_KEY_ID: "standalone-access",
        AWS_SECRET_ACCESS_KEY: "standalone-secret",
        AWS_REGION: "auto",
        AWS_EC2_METADATA_DISABLED: "true",
        RUST_LOG: "info",
      },
      stdout: "null",
      stderr: "piped",
    }).spawn();
    children.push(child);
    logs.push(new Response(child.stderr).text());
    return child;
  };
  // Per-session identity: the record lives at log/<node>/<generation>.json
  // and the generation is minted at boot, so the test matches the node's
  // session directory rather than a literal key.
  const recordKey = () =>
    bucket.keys().find((key) => /(^|\/)log\/seam-leader\/[^/]+\.json$/.test(key));
  const record = () => {
    const key = recordKey();
    const body = key ? bucket.readText(key) : undefined;
    return body ? JSON.parse(body) : undefined;
  };
  try {
    // Followers first: the leader's recruit pass runs on its first
    // maintenance tick, and peers it cannot see yet cost a 30 s wait.
    start(0);
    start(1);
    await waitForBody(ports[0], "ready", "/health");
    await waitForBody(ports[1], "ready", "/health");
    start(2);
    await waitForBody(ports[2], "ready", "/health");

    // Anti-vacuity gate one: the leader must actually open a fleet
    // ensemble. Until the record is Open with members, acks are
    // bucket-proven and the takeover below would test nothing.
    const openDeadline = Date.now() + 45_000;
    while (Date.now() < openDeadline) {
      const current = record();
      if (
        current?.state === "open" &&
        (current.ensemble?.length ?? 0) > 0
      ) break;
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    const opened = record();
    assert.equal(
      opened?.state,
      "open",
      `the fleet-posture leader must open a log record, got ${JSON.stringify(opened)}`,
    );
    assert.ok(
      (opened.ensemble?.length ?? 0) > 0,
      "the open record must name a recruited ensemble",
    );

    const ltxCount = () => bucket.keys().filter((key) => key.endsWith(".ltx")).length;
    const tiledBefore = ltxCount();
    const writes = 20;
    for (let expected = 1; expected <= writes; expected++) {
      const response = await fetch(`http://127.0.0.1:${ports[2]}/`, {
        signal: AbortSignal.timeout(10_000),
      });
      assert.equal(response.status, 200);
      assert.equal(await response.text(), String(expected));
    }
    // Anti-vacuity gate two: the acked tail must NOT be in the bucket.
    // Parked tiering means fleet-proven acks leave no per-cell segments;
    // growth here means the acks were bucket-proven after all.
    assert.equal(
      ltxCount(),
      tiledBefore,
      "fleet-proven acks must not tier segments before the kill",
    );

    children[2].kill("SIGKILL");
    await children[2].status;

    // The seam: the BUCKET-posture taker must consult the dead leader's
    // record, run recovery, and only then restore. Counter continuity is
    // the proof — a lost tail restarts the sequence below writes+1.
    const takeoverDeadline = Date.now() + 30_000;
    let recovered: string | undefined;
    while (Date.now() < takeoverDeadline) {
      const response = await fetch(`http://127.0.0.1:${ports[1]}/`, {
        signal: AbortSignal.timeout(10_000),
      });
      const body = await response.text();
      if (response.status === 200) {
        recovered = body;
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
    assert.equal(
      recovered,
      String(writes + 1),
      "the bucket-posture takeover must recover every fleet-acked write",
    );
    // And the gate must have run recovery for real: the dead leader's
    // record ends Sealed, not Open, and the gathered tail is in the bucket.
    assert.equal(
      record()?.state,
      "sealed",
      "takeover must seal the dead leader's record through node-log recovery",
    );
    assert.ok(
      ltxCount() > tiledBefore,
      "recovery must upload the gathered tail as per-cell segments",
    );
  } catch (error) {
    for (const child of children) {
      try {
        child.kill("SIGKILL");
      } catch {
        // Already exited.
      }
    }
    const collected = await Promise.all(logs);
    throw new Error(
      `${error}\n--- seam-follower ---\n${collected[0]}\n--- seam-taker ---\n${
        collected[1]
      }\n--- seam-leader ---\n${collected[2]}`,
    );
  } finally {
    await stop(children, [bucket.server], runtimes);
  }
}
