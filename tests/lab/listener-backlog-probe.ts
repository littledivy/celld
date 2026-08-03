interface Options {
  binary: string;
  connections: number;
  minimum: number;
  settleMs: number;
}

function options(arguments_: string[]): Options {
  const result: Options = {
    binary: "/usr/local/bin/celld",
    connections: 1_500,
    minimum: -1,
    settleMs: 1_500,
  };
  for (let index = 0; index < arguments_.length; index++) {
    const argument = arguments_[index];
    const value = () => {
      const next = arguments_[++index];
      if (!next) throw new Error(`${argument} requires a value`);
      return next;
    };
    switch (argument) {
      case "--binary":
        result.binary = value();
        break;
      case "--connections":
        result.connections = Number(value());
        break;
      case "--minimum":
        result.minimum = Number(value());
        break;
      case "--settle-ms":
        result.settleMs = Number(value());
        break;
      default:
        throw new Error(`unknown argument ${argument}`);
    }
  }
  if (!Number.isSafeInteger(result.connections) || result.connections < 1) {
    throw new Error("--connections must be a positive integer");
  }
  if (result.minimum === -1) result.minimum = result.connections;
  if (
    !Number.isSafeInteger(result.minimum) || result.minimum < 1 ||
    result.minimum > result.connections
  ) {
    throw new Error("--minimum must be between 1 and --connections");
  }
  if (!Number.isSafeInteger(result.settleMs) || result.settleMs < 1) {
    throw new Error("--settle-ms must be a positive integer");
  }
  return result;
}

function delay(milliseconds: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, milliseconds));
}

const selected = options(Deno.args);
const reservation = Deno.listen({ hostname: "127.0.0.1", port: 0 });
const port = (reservation.addr as Deno.NetAddr).port;
reservation.close();
const dataDir = await Deno.makeTempDir({ prefix: "celld-listener-probe-" });
const child = new Deno.Command(selected.binary, {
  args: ["--listen", `127.0.0.1:${port}`],
  env: {
    ...Deno.env.toObject(),
    CELLD_TEST_DATA_DIR: dataDir,
  },
  stdout: "null",
  stderr: "piped",
}).spawn();

let terminated = false;
try {
  const origin = `http://127.0.0.1:${port}`;
  const readyDeadline = Date.now() + 10_000;
  while (true) {
    try {
      const response = await fetch(`${origin}/__celld/health`);
      if (response.ok) break;
    } catch {
      // The listener has not started yet.
    }
    if (Date.now() >= readyDeadline) {
      child.kill("SIGKILL");
      terminated = true;
      const status = await child.status;
      const stderr = await new Response(child.stderr).text();
      throw new Error(
        `celld did not become ready (exit ${status.code}): ${stderr}`,
      );
    }
    await delay(20);
  }

  child.kill("SIGSTOP");
  const sockets: Deno.TcpConn[] = [];
  const attempts = Array.from({ length: selected.connections }, async () => {
    try {
      sockets.push(await Deno.connect({ hostname: "127.0.0.1", port }));
    } catch {
      // Expected for attempts beyond a bounded accept queue.
    }
  });
  await delay(selected.settleMs);
  const connected = sockets.length;

  child.kill("SIGKILL");
  terminated = true;
  await Promise.allSettled(attempts);
  for (const socket of sockets) socket.close();
  await child.status;

  const result = {
    binary: selected.binary,
    attempted: selected.connections,
    connected,
    minimum: selected.minimum,
    timedOut: selected.connections - connected,
    settleMs: selected.settleMs,
  };
  console.log(JSON.stringify(result));
  if (connected < selected.minimum) {
    throw new Error(
      `accept queue admitted ${connected}/${selected.connections} paused-listener handshakes; expected at least ${selected.minimum}`,
    );
  }
} finally {
  if (!terminated) {
    try {
      child.kill("SIGKILL");
    } catch {
      // The process may already have exited while the probe was failing.
    }
    await child.status;
  }
  await Deno.remove(dataDir, { recursive: true });
}
