interface PhaseSummary {
  schema?: unknown;
  type?: unknown;
  ok?: unknown;
  cell?: unknown;
  expected_version?: unknown;
  expected_created_by?: unknown;
  interval?: {
    baseline?: unknown;
    final?: unknown;
    writes?: unknown;
  };
}

export interface StatefulInterval {
  version: string;
  created_by: string;
  cell: string;
  baseline: number;
  final: number;
  writes: number;
}

export interface StatefulCutoverProof {
  schema: 1;
  phases: {
    version_a: StatefulInterval;
    version_b: StatefulInterval;
    version_b_restart: StatefulInterval;
  };
  boundaries: Array<{
    transition: "deployment" | "restart";
    expected_baseline: number;
    observed_baseline: number;
  }>;
}

function integer(value: unknown, name: string): number {
  if (!Number.isSafeInteger(value)) throw new Error(`${name} is not a safe integer`);
  return value as number;
}

export function statefulInterval(
  value: PhaseSummary,
  label: string,
  expectedVersion: "A" | "B",
): StatefulInterval {
  if (value.schema !== 1 || value.type !== "stateful_cutover_phase" || value.ok !== true) {
    throw new Error(`${label} is not a passing stateful cutover phase`);
  }
  if (value.expected_version !== expectedVersion) {
    throw new Error(
      `${label} served ${String(value.expected_version)}, expected ${expectedVersion}`,
    );
  }
  if (value.expected_created_by !== "A") {
    throw new Error(`${label} lost its version-A creation marker`);
  }
  if (typeof value.cell !== "string" || value.cell.length === 0) {
    throw new Error(`${label} has no cell identity`);
  }
  const baseline = integer(value.interval?.baseline, `${label} baseline`);
  const final = integer(value.interval?.final, `${label} final`);
  const writes = integer(value.interval?.writes, `${label} writes`);
  if (writes < 1 || final - baseline !== writes) {
    throw new Error(
      `${label} interval is not gap-free: baseline=${baseline} final=${final} writes=${writes}`,
    );
  }
  return {
    version: expectedVersion,
    created_by: "A",
    cell: value.cell,
    baseline,
    final,
    writes,
  };
}

export function verifyStatefulCutover(
  versionASummary: PhaseSummary,
  versionBSummary: PhaseSummary,
  versionBRestartSummary: PhaseSummary,
): StatefulCutoverProof {
  const versionA = statefulInterval(versionASummary, "version A", "A");
  const versionB = statefulInterval(versionBSummary, "version B", "B");
  const versionBRestart = statefulInterval(
    versionBRestartSummary,
    "version B after restart",
    "B",
  );
  if (versionA.cell !== versionB.cell || versionA.cell !== versionBRestart.cell) {
    throw new Error("cutover phases did not address the same Durable Object");
  }
  const boundaries = [
    {
      transition: "deployment" as const,
      expected_baseline: versionA.final + 1,
      observed_baseline: versionB.baseline,
    },
    {
      transition: "restart" as const,
      expected_baseline: versionB.final + 1,
      observed_baseline: versionBRestart.baseline,
    },
  ];
  for (const boundary of boundaries) {
    if (boundary.observed_baseline !== boundary.expected_baseline) {
      throw new Error(
        `${boundary.transition} did not preserve adjacent state: expected baseline ` +
          `${boundary.expected_baseline}, got ${boundary.observed_baseline}`,
      );
    }
  }
  return {
    schema: 1,
    phases: {
      version_a: versionA,
      version_b: versionB,
      version_b_restart: versionBRestart,
    },
    boundaries,
  };
}

if (import.meta.main) {
  if (Deno.args.length !== 3) {
    throw new Error(
      "usage: stateful-cutover.ts VERSION_A.json VERSION_B.json VERSION_B_RESTART.json",
    );
  }
  const [versionA, versionB, versionBRestart] = await Promise.all(
    Deno.args.map(async (path) => JSON.parse(await Deno.readTextFile(path))),
  );
  console.log(JSON.stringify(verifyStatefulCutover(versionA, versionB, versionBRestart), null, 2));
}
