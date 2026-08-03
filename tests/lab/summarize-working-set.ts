import { basename, join } from "node:path";
import { roomScope } from "./working-set.ts";

export interface WorkingSetSummaryOptions {
  results: string;
  journals: string;
  output: string;
  minResidents: number;
  maxResidents: number;
  minRecentRetention: number;
  maxIdleEvictions: number;
}

interface DriverEvent {
  at: string;
  type: string;
  phase?: string;
  cell?: number;
  request?: number;
  outcome?: string;
  failures?: number | string[];
  namespace?: string;
  cells?: number;
  resident_target?: number;
  hot_cells?: number;
  hotStart?: number | null;
  total_residents?: number;
  unique_residents?: number;
  duplicate_scopes?: string[];
  resident_scopes?: string[];
}

interface JournalEvent {
  atMs: number;
  cell: number;
  kind: "activation" | "pressure_eviction" | "idle_eviction";
  node: string;
}

interface SnapshotDiagnostics {
  ok: boolean;
  failures: number;
  duplicates: number;
  unknownScopes: number;
}

if (import.meta.main) {
  const options = parseOptions(Deno.args);
  const report = await summarizeWorkingSet(options);
  await Deno.writeTextFile(options.output, `${JSON.stringify(report, null, 2)}\n`);
  console.log(JSON.stringify(report));
  if (!report.ok) Deno.exit(3);
}

function parseOptions(args: string[]): WorkingSetSummaryOptions {
  const options: WorkingSetSummaryOptions = {
    results: "",
    journals: "",
    output: "",
    minResidents: 0,
    maxResidents: 10_000,
    minRecentRetention: 0.8,
    maxIdleEvictions: 0,
  };
  for (let index = 0; index < args.length; index++) {
    const flag = args[index];
    const value = () => {
      const next = args[++index];
      if (next === undefined) throw new Error(`${flag} requires a value`);
      return next;
    };
    switch (flag) {
      case "--results":
        options.results = value();
        break;
      case "--journals":
        options.journals = value();
        break;
      case "--output":
        options.output = value();
        break;
      case "--max-residents":
        options.maxResidents = positiveInteger(value(), flag);
        break;
      case "--min-residents":
        options.minResidents = nonNegativeInteger(value(), flag);
        break;
      case "--min-recent-retention":
        options.minRecentRetention = fraction(value(), flag);
        break;
      case "--max-idle-evictions":
        options.maxIdleEvictions = nonNegativeInteger(value(), flag);
        break;
      default:
        throw new Error(`unknown option: ${flag}`);
    }
  }
  if (options.results === "" || options.journals === "" || options.output === "") {
    throw new Error("--results, --journals, and --output are required");
  }
  if (options.minResidents > options.maxResidents) {
    throw new Error("--min-residents must not exceed --max-residents");
  }
  return options;
}

export async function summarizeWorkingSet(options: WorkingSetSummaryOptions) {
  const driverEvents = (await Deno.readTextFile(options.results)).trim().split("\n")
    .filter(Boolean).map((line) => JSON.parse(line) as DriverEvent);
  const run = driverEvents.find((event) => event.type === "run_start");
  if (
    run?.namespace === undefined || run.cells === undefined ||
    run.resident_target === undefined || run.hot_cells === undefined
  ) {
    throw new Error("working-set results have no complete run_start event");
  }

  const scopeToCell = new Map<string, number>();
  for (let cell = 0; cell < run.cells; cell++) {
    scopeToCell.set(roomScope(run.namespace, cell), cell);
  }

  const journalEvents: JournalEvent[] = [];
  let selfFenceEvents = 0;
  let activationFailures = 0;
  for await (const entry of Deno.readDir(options.journals)) {
    if (!entry.isFile) continue;
    const node = basename(entry.name, ".txt");
    for (const line of (await Deno.readTextFile(join(options.journals, entry.name))).split("\n")) {
      if (line.includes("self-fenc")) selfFenceEvents++;
      const scopeMatch = /scope=(ChatRoom:[0-9a-f]{64})/.exec(line);
      if (scopeMatch === null) continue;
      const cell = scopeToCell.get(scopeMatch[1]);
      if (cell === undefined) continue;
      const timestamp = /(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d+Z)/.exec(line)?.[1];
      if (timestamp === undefined) continue;
      const atMs = Date.parse(timestamp);
      if (line.includes('event="cell_isolate_startup_timing"')) {
        if (line.includes('outcome="ready"')) {
          journalEvents.push({ atMs, cell, kind: "activation", node });
        } else {
          activationFailures++;
        }
      } else if (
        line.includes("hibernated and released under pressure") ||
        line.includes("hibernated under pressure; ownership remains sticky")
      ) {
        journalEvents.push({ atMs, cell, kind: "pressure_eviction", node });
      } else if (line.includes("hibernated (idle)")) {
        journalEvents.push({ atMs, cell, kind: "idle_eviction", node });
      }
    }
  }
  journalEvents.sort((left, right) => left.atMs - right.atMs);

  const resident = new Uint8Array(run.cells);
  const residencySnapshots = driverEvents.filter((event) => event.type === "residency_snapshot");
  const usesResidencySnapshots = residencySnapshots.length > 0;
  let previousSnapshot = residencySnapshots.find((event) => event.phase === "seed_complete");
  let cursor = 0;
  let pressureEvictions = 0;
  let idleEvictions = 0;
  let residentTurnover = 0;
  let snapshotFailures = 0;
  let duplicateResidencies = 0;
  let unknownResidentScopes = 0;
  let snapshotIntegrityFailures = 0;
  const snapshotDiagnostics = new Map<DriverEvent, SnapshotDiagnostics>();
  for (const snapshot of residencySnapshots) {
    const scopes = snapshot.resident_scopes ?? [];
    const failures = Array.isArray(snapshot.failures) ? snapshot.failures.length : 0;
    const duplicates = snapshot.duplicate_scopes?.length ?? 0;
    const unknownScopes = scopes.reduce(
      (count, scope) => count + Number(!scopeToCell.has(scope)),
      0,
    );
    const residentCount = snapshot.unique_residents ?? -1;
    const ok = failures === 0 && duplicates === 0 && unknownScopes === 0 &&
      snapshot.total_residents === residentCount && residentCount === scopes.length &&
      residentCount >= options.minResidents && residentCount <= options.maxResidents;
    snapshotDiagnostics.set(snapshot, { ok, failures, duplicates, unknownScopes });
    snapshotFailures += failures;
    duplicateResidencies += duplicates;
    unknownResidentScopes += unknownScopes;
    snapshotIntegrityFailures += Number(!ok);
  }
  const phaseResults: Record<string, unknown>[] = [];
  let phasesOk = true;
  for (const summary of driverEvents.filter((event) => event.type === "phase_summary")) {
    const phaseStart = driverEvents.find((event) =>
      event.type === "phase_start" && event.phase === summary.phase
    );
    if (phaseStart === undefined || summary.phase === undefined) {
      throw new Error(`phase ${summary.phase ?? "unknown"} has no start event`);
    }
    const cutoff = Date.parse(summary.at);
    const pressureBefore = pressureEvictions;
    const idleBefore = idleEvictions;
    while (cursor < journalEvents.length && journalEvents[cursor].atMs <= cutoff) {
      const event = journalEvents[cursor++];
      resident[event.cell] = event.kind === "activation" ? 1 : 0;
      if (event.kind === "pressure_eviction") pressureEvictions++;
      if (event.kind === "idle_eviction") idleEvictions++;
    }

    const snapshot = residencySnapshots.find((event) => event.phase === summary.phase);
    let phaseSnapshotOk = !usesResidencySnapshots;
    let phaseTurnover: number | null = null;
    let phaseDuplicates: number | null = null;
    let phaseSnapshotFailures: number | null = null;
    let phaseUnknownScopes: number | null = null;
    if (snapshot !== undefined) {
      resident.fill(0);
      const scopes = snapshot.resident_scopes ?? [];
      for (const scope of scopes) {
        const cell = scopeToCell.get(scope);
        if (cell !== undefined) resident[cell] = 1;
      }
      const previousScopes = new Set(previousSnapshot?.resident_scopes ?? []);
      const currentScopes = new Set(scopes);
      phaseTurnover = [...previousScopes].filter((scope) => !currentScopes.has(scope)).length;
      residentTurnover += phaseTurnover;
      const diagnostics = snapshotDiagnostics.get(snapshot)!;
      phaseDuplicates = diagnostics.duplicates;
      phaseSnapshotFailures = diagnostics.failures;
      phaseUnknownScopes = diagnostics.unknownScopes;
      phaseSnapshotOk = diagnostics.ok;
      previousSnapshot = snapshot;
    }

    const lastRequest = new Map<number, number>();
    for (const event of driverEvents) {
      if (
        event.type === "request" && event.phase === summary.phase &&
        event.outcome === "success" && event.cell !== undefined && event.request !== undefined
      ) {
        lastRequest.set(event.cell, event.request);
      }
    }
    const recent = [...lastRequest.entries()].sort((left, right) => right[1] - left[1])
      .slice(0, run.resident_target).map(([cell]) => cell);
    const recentResident = recent.reduce((count, cell) => count + resident[cell], 0);
    const recentRetention = recent.length === 0 ? 0 : recentResident / recent.length;
    const residentCells = resident.reduce((count, value) => count + value, 0);
    const hotStart = phaseStart.hotStart;
    let hotResidents: number | null = null;
    let hotRetention: number | null = null;
    if (typeof hotStart === "number") {
      hotResidents = resident.slice(hotStart, hotStart + run.hot_cells)
        .reduce((count, value) => count + value, 0);
      hotRetention = hotResidents / run.hot_cells;
    }
    const phaseOk = Number(summary.failures ?? 0) === 0 && phaseSnapshotOk &&
      residentCells >= options.minResidents &&
      residentCells <= options.maxResidents &&
      recentRetention >= options.minRecentRetention;
    phasesOk &&= phaseOk;
    phaseResults.push({
      phase: summary.phase,
      ok: phaseOk,
      requests: lastRequest.size,
      resident_cells: residentCells,
      minimum_residents: options.minResidents,
      maximum_residents: options.maxResidents,
      recent_window_cells: recent.length,
      recent_window_residents: recentResident,
      recent_retention: rounded(recentRetention),
      hot_residents: hotResidents,
      hot_retention: hotRetention === null ? null : rounded(hotRetention),
      pressure_evictions: pressureEvictions - pressureBefore,
      idle_evictions: idleEvictions - idleBefore,
      resident_turnover: phaseTurnover,
      duplicate_resident_scopes: phaseDuplicates,
      residency_snapshot_failures: phaseSnapshotFailures,
      unknown_resident_scopes: phaseUnknownScopes,
    });
  }

  while (cursor < journalEvents.length) {
    const event = journalEvents[cursor++];
    if (event.kind === "pressure_eviction") pressureEvictions++;
    if (event.kind === "idle_eviction") idleEvictions++;
  }
  const driverSummary = driverEvents.find((event) => event.type === "working_set_summary") as
    | (DriverEvent & { ok?: boolean })
    | undefined;
  const cyclingObserved = usesResidencySnapshots ? residentTurnover > 0 : pressureEvictions > 0;
  const ok = driverSummary?.ok === true && phasesOk && cyclingObserved &&
    idleEvictions <= options.maxIdleEvictions && selfFenceEvents === 0 &&
    activationFailures === 0 && snapshotFailures === 0 && duplicateResidencies === 0 &&
    unknownResidentScopes === 0 && snapshotIntegrityFailures === 0;
  const report = {
    schema: 1,
    generated_at: new Date().toISOString(),
    ok,
    namespace: run.namespace,
    cells: run.cells,
    resident_target: run.resident_target,
    min_residents: options.minResidents,
    max_residents: options.maxResidents,
    minimum_recent_retention: options.minRecentRetention,
    pressure_evictions: pressureEvictions,
    resident_turnover: residentTurnover,
    residency_source: usesResidencySnapshots ? "runtime_state" : "legacy_journal",
    residency_snapshot_failures: snapshotFailures,
    residency_snapshot_integrity_failures: snapshotIntegrityFailures,
    duplicate_resident_scopes: duplicateResidencies,
    unknown_resident_scopes: unknownResidentScopes,
    idle_evictions: idleEvictions,
    self_fence_events: selfFenceEvents,
    activation_failures: activationFailures,
    journal_events: journalEvents.length,
    phases: phaseResults,
  };
  return report;
}

function positiveInteger(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isInteger(parsed) || parsed <= 0) throw new Error(`${flag} must be positive`);
  return parsed;
}

function nonNegativeInteger(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isInteger(parsed) || parsed < 0) throw new Error(`${flag} must be non-negative`);
  return parsed;
}

function fraction(value: string, flag: string): number {
  const parsed = Number(value);
  if (!Number.isFinite(parsed) || parsed < 0 || parsed > 1) {
    throw new Error(`${flag} must be between zero and one`);
  }
  return parsed;
}

function rounded(value: number): number {
  return Math.round(value * 10_000) / 10_000;
}
