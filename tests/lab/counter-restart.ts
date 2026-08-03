interface CounterSummary {
  schema?: unknown;
  example?: unknown;
  requested_load_requests?: unknown;
  failures?: unknown;
  checks?: unknown;
}

export interface CounterInterval {
  baseline: number;
  final: number;
  writes: number;
}

export interface CounterRestartProof {
  schema: 1;
  before: CounterInterval;
  after: CounterInterval;
  generation_boundary: {
    expected_baseline: number;
    observed_baseline: number;
  };
}

function integer(value: unknown, name: string): number {
  if (!Number.isSafeInteger(value)) throw new Error(`${name} is not a safe integer`);
  return value as number;
}

export function counterInterval(
  value: CounterSummary,
  label: string,
): CounterInterval {
  if (value.schema !== 1 || value.example !== "counter") {
    throw new Error(`${label} is not a counter example summary`);
  }
  if (value.failures !== 0 || !Array.isArray(value.checks)) {
    throw new Error(`${label} did not pass its semantic probe`);
  }
  const check = value.checks.find((candidate) =>
    candidate && typeof candidate === "object" &&
    (candidate as { name?: unknown }).name === "gap-free serialized counter"
  ) as { passed?: unknown; detail?: { baseline?: unknown; final?: unknown } } | undefined;
  if (check?.passed !== true) throw new Error(`${label} has no passing gap-free counter check`);
  const writes = integer(value.requested_load_requests, `${label} requested writes`);
  const baseline = integer(check.detail?.baseline, `${label} baseline`);
  const final = integer(check.detail?.final, `${label} final`);
  if (writes < 1 || final - baseline !== writes) {
    throw new Error(
      `${label} interval is not gap-free: baseline=${baseline} final=${final} writes=${writes}`,
    );
  }
  return { baseline, final, writes };
}

export function verifyCounterRestart(
  beforeSummary: CounterSummary,
  afterSummary: CounterSummary,
): CounterRestartProof {
  const before = counterInterval(beforeSummary, "before restart");
  const after = counterInterval(afterSummary, "after restart");
  const expectedBaseline = before.final + 1;
  if (after.baseline !== expectedBaseline) {
    throw new Error(
      `counter did not continue across restart: expected baseline ${expectedBaseline}, got ${after.baseline}`,
    );
  }
  return {
    schema: 1,
    before,
    after,
    generation_boundary: {
      expected_baseline: expectedBaseline,
      observed_baseline: after.baseline,
    },
  };
}

if (import.meta.main) {
  if (Deno.args.length !== 2) {
    throw new Error("usage: counter-restart.ts BEFORE.json AFTER.json");
  }
  const [before, after] = await Promise.all(
    Deno.args.map(async (path) => JSON.parse(await Deno.readTextFile(path))),
  );
  console.log(JSON.stringify(verifyCounterRestart(before, after), null, 2));
}
