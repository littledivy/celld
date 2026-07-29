/// <reference path="../worker-configuration.d.ts" />

const MAX_CELL_IDS = 100;
const MAX_CELL_ID_LENGTH = 200;
const MAX_TABLES = 100;
const MAX_COLUMNS = 32;
const MAX_ROWS = 25;

export interface DurableCellPage {
  cells: string[];
  cursor: string | null;
  nextCursor: string | null;
}

export interface CellTable {
  name: string;
  kind: "table" | "view";
  sql: string | null;
}

export interface CellPreviewValue {
  type: "null" | "integer" | "real" | "text" | "blob";
  value: string | number | null;
  truncated?: boolean;
  bytes?: number;
}

export interface CellTablePreview {
  table: string;
  columns: string[];
  rows: CellPreviewValue[][];
  truncated: boolean;
}

export interface CellInspection {
  cellId: string;
  epoch: number;
  source: "active" | "replicated";
  tables: CellTable[];
  tablesTruncated: boolean;
  preview: CellTablePreview | null;
}

export interface ExplorerResult<T> {
  value: T | null;
  error: string | null;
}

export async function durableCellPage(
  env: Env,
  fleetId: string,
  cursor: string | null,
): Promise<ExplorerResult<DurableCellPage>> {
  const response = await explorerRequest(env, fleetId, {
    operation: "list_cells",
    cursor,
  });
  if (!response.ok) return { value: null, error: response.error };
  const result = response.result as Record<string, unknown> | null;
  const cells = Array.isArray(result?.cells)
    ? result.cells.filter((cell): cell is string =>
      typeof cell === "string" && cell.length > 0 && cell.length <= MAX_CELL_ID_LENGTH
    ).slice(0, MAX_CELL_IDS)
    : null;
  if (!cells) return { value: null, error: "invalid node inventory response" };
  return {
    value: {
      cells,
      cursor,
      nextCursor: typeof result?.next_cursor === "string" ? result.next_cursor : null,
    },
    error: null,
  };
}

export async function inspectCell(
  env: Env,
  fleetId: string,
  cellId: string,
  table: string | null,
  targetNodeSessionId: string | null = null,
): Promise<ExplorerResult<CellInspection>> {
  const response = await explorerRequest(env, fleetId, {
    operation: "inspect_cell",
    cell_id: cellId,
    table,
    ...(targetNodeSessionId ? { target_node_session_id: targetNodeSessionId } : {}),
  });
  if (!response.ok) return { value: null, error: response.error };
  const result = response.result as Record<string, unknown> | null;
  if (
    typeof result?.cell_id !== "string" ||
    result.cell_id !== cellId ||
    typeof result.epoch !== "number" ||
    !Number.isSafeInteger(result.epoch) ||
    result.epoch < 1 ||
    (result.source !== undefined && result.source !== "active" &&
      result.source !== "replicated") ||
    !Array.isArray(result.tables)
  ) {
    return { value: null, error: "invalid node inspection response" };
  }
  const tables = result.tables
    .map(decodeTable)
    .filter((entry): entry is CellTable => entry !== null)
    .slice(0, MAX_TABLES);
  const preview = result.preview === null || result.preview === undefined
    ? null
    : decodePreview(result.preview);
  if (result.preview !== null && result.preview !== undefined && !preview) {
    return { value: null, error: "invalid node preview response" };
  }
  return {
    value: {
      cellId,
      epoch: result.epoch,
      source: result.source === "active" ? "active" : "replicated",
      tables,
      tablesTruncated: result.tables_truncated === true,
      preview,
    },
    error: null,
  };
}

async function explorerRequest(
  env: Env,
  fleetId: string,
  body: Record<string, unknown>,
): Promise<{ ok: boolean; result?: unknown; error: string | null }> {
  try {
    const stub = env.FLEET_PRESENCE.get(env.FLEET_PRESENCE.idFromName(fleetId));
    const response = await stub.fetch("https://presence.internal/explorer", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    const payload = await response.json<{
      ok?: unknown;
      result?: unknown;
      error?: unknown;
    }>();
    if (!response.ok || payload.ok !== true) {
      return {
        ok: false,
        error: typeof payload.error === "string"
          ? explorerErrorMessage(payload.error)
          : "inspection unavailable",
      };
    }
    return { ok: true, result: payload.result, error: null };
  } catch {
    return { ok: false, error: "inspection unavailable" };
  }
}

function explorerErrorMessage(error: string): string {
  switch (error) {
    case "no_compatible_node":
      return "upgrade a connected celld to use SQLite inspection";
    case "snapshot_not_found":
      return "no completed bucket replica exists for this cell";
    case "active_node_unavailable":
      return "the owning celld disconnected or must be updated for live SQLite inspection";
    case "active_snapshot_unavailable":
      return "the cell changed residency while inspection was starting; return to All cells and retry";
    case "inspection_failed":
      return "connected celld nodes could not restore this replicated snapshot";
    case "table_not_found":
      return "this table is not present in the replicated snapshot";
    case "table_not_previewable":
      return "only SQLite tables can be previewed";
    default:
      return error;
  }
}

function decodeTable(value: unknown): CellTable | null {
  if (!value || typeof value !== "object") return null;
  const table = value as Record<string, unknown>;
  if (
    typeof table.name !== "string" ||
    table.name.length === 0 ||
    table.name.length > 200 ||
    (table.kind !== "table" && table.kind !== "view") ||
    (table.sql !== null && typeof table.sql !== "string")
  ) {
    return null;
  }
  return {
    name: table.name,
    kind: table.kind,
    sql: typeof table.sql === "string" ? table.sql.slice(0, 16_384) : null,
  };
}

function decodePreview(value: unknown): CellTablePreview | null {
  if (!value || typeof value !== "object") return null;
  const preview = value as Record<string, unknown>;
  if (
    typeof preview.table !== "string" ||
    !Array.isArray(preview.columns) ||
    !Array.isArray(preview.rows)
  ) {
    return null;
  }
  const columns = preview.columns
    .filter((column): column is string => typeof column === "string")
    .slice(0, MAX_COLUMNS);
  const rows: CellPreviewValue[][] = [];
  for (const candidate of preview.rows.slice(0, MAX_ROWS)) {
    if (!Array.isArray(candidate)) return null;
    const row = candidate.map(decodeValue);
    if (row.some((entry) => entry === null)) return null;
    rows.push(row as CellPreviewValue[]);
  }
  return {
    table: preview.table,
    columns,
    rows,
    truncated: preview.truncated === true,
  };
}

function decodeValue(value: unknown): CellPreviewValue | null {
  if (!value || typeof value !== "object") return null;
  const entry = value as Record<string, unknown>;
  if (
    entry.type !== "null" &&
    entry.type !== "integer" &&
    entry.type !== "real" &&
    entry.type !== "text" &&
    entry.type !== "blob"
  ) {
    return null;
  }
  if (
    entry.value !== null &&
    typeof entry.value !== "string" &&
    typeof entry.value !== "number"
  ) {
    return null;
  }
  return {
    type: entry.type,
    value: entry.value,
    truncated: entry.truncated === true || undefined,
    bytes: typeof entry.bytes === "number" && Number.isSafeInteger(entry.bytes)
      ? entry.bytes
      : undefined,
  };
}
