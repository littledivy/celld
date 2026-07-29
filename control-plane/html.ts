import { type BrowserClaim, browserClaimPath, type FleetSummary } from "./activation.ts";
import type { SessionUser } from "./auth.ts";
import type { CellInspection, CellPreviewValue, DurableCellPage } from "./explorer.ts";
import type { ManagedStorageExportCredential } from "./storage_export.ts";

export type ConsoleView = "nodes" | "cells" | "deploy" | "system";

export function consoleView(value: string | null): ConsoleView {
  return value === "cells" || value === "deploy" || value === "system" ? value : "nodes";
}

/** One cell from durable bucket inventory, optionally overlaid with live presence. */
export interface CellSummary {
  id: string;
  state: "active" | "hibernated" | "unknown";
  nodeSessionId: string | null;
  epoch: number | null;
  bytes: number | null;
  tables: number | null;
  lastWriteAt: number | null;
}

export interface CellExplorerView {
  page: DurableCellPage | null;
  inspection: CellInspection | null;
  selectedCell: string | null;
  selectedTable: string | null;
  nodeFilter: string | null;
  cursorTrail: Array<string | null>;
  inventoryError: string | null;
  inspectionError: string | null;
}

export function activeCellSummaries(
  nodes: FleetSummary["nodes"],
  nodeFilter: string | null = null,
): CellSummary[] {
  return nodes.flatMap((node) =>
    (node.cells ?? []).map((cell) => ({
      id: cell.id,
      state: "active" as const,
      nodeSessionId: node.nodeSessionId,
      epoch: cell.epoch,
      bytes: null,
      tables: null,
      lastWriteAt: null,
    }))
  ).filter((cell) => !nodeFilter || cell.nodeSessionId === nodeFilter);
}

export function durableCellSummaries(
  nodes: FleetSummary["nodes"],
  durableIds: string[],
  includeAllActive = false,
  excludeActive = false,
): CellSummary[] {
  const active = new Map(
    nodes.flatMap((node) =>
      (node.cells ?? []).map((cell) =>
        [cell.id, {
          nodeSessionId: node.nodeSessionId,
          epoch: cell.epoch,
        }] as const
      )
    ),
  );
  const exactResidency = nodes.length > 0 &&
    nodes.every((node) => node.cellsAvailable && !node.cellsTruncated);
  const ids = new Set(
    excludeActive ? durableIds.filter((id) => !active.has(id)) : durableIds,
  );
  if (includeAllActive) {
    for (const id of active.keys()) ids.add(id);
  }
  const rank: Record<CellSummary["state"], number> = {
    active: 0,
    hibernated: 1,
    unknown: 2,
  };
  const summaries: CellSummary[] = [...ids].map((id) => {
    const resident = active.get(id);
    return {
      id,
      state: resident ? "active" : exactResidency ? "hibernated" : "unknown",
      nodeSessionId: resident?.nodeSessionId ?? null,
      epoch: resident?.epoch ?? null,
      bytes: null,
      tables: null,
      lastWriteAt: null,
    };
  });
  return summaries.sort((left, right) =>
    rank[left.state] - rank[right.state] || left.id.localeCompare(right.id)
  );
}

export function docsPage(): string {
  return shell(
    "Quickstart · Cells",
    null,
    `<div class="stack">
      <section>
        <p class="eyebrow">Quickstart · private preview</p>
        <h1>Deploy a Worker to your own celld node</h1>
        <p class="lede">The managed control plane handles enrollment and accepts ordinary
          Wrangler Worker deployments. Compute and requests stay on your machine; the bucket is
          the deployment and state authority.</p>
        <ol class="steps">
          <li><strong>Install</strong><span>Install the signed stable celld and Litestream binaries.</span></li>
          <li><strong>Enroll</strong><span>Start celld and approve the one-time link it prints. Each
            machine has its own installation and needs its own approval today.</span></li>
          <li><strong>Authorize</strong><span>Run <code>celld token</code>. It prints the two Wrangler
            environment exports and the exact deploy command. If an older preview binary does not
            have that command, copy the same exports from
            <a href="/control?view=deploy">the Deploy tab</a>.</span></li>
          <li><strong>Deploy</strong><span>From a Worker project, export those values and run
            <code>npx wrangler@4 deploy</code>.</span></li>
        </ol>
        <div class="terminal command-lines">
          <code>curl -fsSL https://celld.dev/install.sh | sh
celld
celld token
npx wrangler@4 deploy</code>
        </div>
        <p class="hint">Wrangler 4 requires Node.js 20.18 or newer. The URL Wrangler prints is a
          compatibility placeholder. celld reloads itself after applying the deployment; the
          public URL is the exe.dev VM URL configured below.</p>
      </section>
      <section>
        <h2>Start with a normal Vite asset deployment</h2>
        <p class="lede">This starter is a real Vite client plus a Durable Object WebSocket room.
          Vite writes its ordinary multi-file build to <code>dist</code>; Wrangler deploys that
          directory with the Worker, and <code>/api/*</code> runs the Durable Object API first.</p>
        <div class="terminal command-lines">
          <code>curl -fsSL https://celld.dev/starters/vite-chat/init.sh | sh -s -- team-chat
cd team-chat
npm install
npm run worker:dev</code>
        </div>
        <p class="hint">Change <code>name</code> in <code>wrangler.jsonc</code> before deploying
          more than one copy. Run <code>npm run deploy</code> after applying the exports printed by
          <code>celld token</code>.</p>
      </section>
      <section>
        <h2>Native Vite assets deploy with the Worker</h2>
        <p class="lede">Durable Objects, bindings, modules, WebSockets, and Wrangler's
          <code>assets.directory</code> upload protocol use one versioned deployment. Asset bodies
          are content-addressed in the fleet bucket and fetched lazily by each celld, so CMCP stays
          off the serving path and a deploy does not copy the whole directory to every machine.</p>
        <p>The starter uses SPA fallback, an <code>ASSETS</code> fetch binding, and
          <code>run_worker_first</code> for its API. Every active node in a fleet must run an
          assets-capable celld; deployment stops with an upgrade error if one does not.</p>
      </section>
      <section>
        <h2>Run a single preview node on the public app port</h2>
        <div class="terminal command-lines">
          <code>ssh exe.dev new
ssh -o StrictHostKeyChecking=accept-new YOUR-VM.exe.xyz \
  '$HOME/.local/bin/celld --listen 0.0.0.0:8000 --advertise 127.0.0.1:8000'
ssh exe.dev share port YOUR-VM 8000
ssh exe.dev share set-public YOUR-VM
curl -fsS https://YOUR-VM.exe.xyz</code>
        </div>
        <p class="hint">Run celld in a terminal and leave it running while you approve enrollment
          and deploy. The two <code>share</code> commands select port 8000 and remove exe.dev's
          default login wall. That loopback advertisement is for a single-node preview. A
          multi-node fleet must advertise an address every peer can reach; exe.dev's public
          application proxy is not a private peer network.</p>
      </section>
      <section>
        <h2>The public engine repository is not open yet</h2>
        <p class="lede">Cells is intended to ship under MIT. During the private preview, use the
          signed installer above. The repository link will appear here when the source release is
          public; this page deliberately does not send you to a dead GitHub URL.</p>
        <a class="button" href="/control">Open the control panel</a>
      </section>
    </div>`,
  );
}

export function consolePage(
  user: SessionUser | null,
  fleet: FleetSummary | null = null,
  deployToken: string | null = null,
  connected = false,
  view: ConsoleView = "nodes",
  cells: CellSummary[] = [],
  now = Date.now(),
  explorer: CellExplorerView | null = null,
): string {
  if (!user) {
    return shell(
      "Managed Control Plane",
      null,
      `<section>
        <h1>Managed control plane</h1>
        <p class="lede">Your Durable Objects, on your machines. Sign in to connect and operate
          your fleet. The managed control plane stays off the serving path.</p>
        <a class="button" href="/auth/google?return_to=%2Fcontrol">Continue with Google</a>
      </section>`,
    );
  }

  const content = fleet
    ? fleetView(fleet, cells, deployToken!, connected, view, now, explorer)
    : onboarding(connected);
  // Nodes come and go without the operator doing anything here, so that view
  // refreshes itself. The others change only in response to a click.
  return shell("Managed Control Plane", user, content, view === "nodes");
}

export function managedStorageExportPage(
  user: SessionUser,
  credential: ManagedStorageExportCredential,
): string {
  const command = [
    `export AWS_ACCESS_KEY_ID=${shellQuote(credential.accessKeyId)}`,
    `export AWS_SECRET_ACCESS_KEY=${shellQuote(credential.secretAccessKey)}`,
    `export AWS_SESSION_TOKEN=${shellQuote(credential.sessionToken)}`,
    `export AWS_DEFAULT_REGION=${shellQuote(credential.region)}`,
    `aws s3 sync ${shellQuote(`s3://${credential.bucket}`)} ./cells-export ` +
    `--endpoint-url ${shellQuote(credential.endpoint)}`,
  ].join("\n");
  return shell(
    "Read-only storage export · Managed Control Plane",
    user,
    `<div class="stack">
      <section>
        <h1>Read-only storage export</h1>
        <p class="lede">This bucket-scoped session expires ${
      escapeHtml(formatDate(credential.expiresAt))
    }. It can list and read objects but cannot write, delete, or change the fleet.</p>
        <div class="notice">The session is shown only while this handoff remains unacknowledged.
          After you acknowledge it, CMCP erases its staged copy and cannot display it again.</div>
        <div class="terminal block export-command"><code>${escapeHtml(command)}</code></div>
        <p class="hint">For a consistent export, stop every writer first or export a confirmed
          snapshot. A soft provisioning suspension does not stop celld writers. Copying objects is
          a recovery/export mechanism, not yet a live bring-your-own-bucket migration.</p>
        <form method="post" action="/control/storage/export/ack">
          <input type="hidden" name="export_id" value="${escapeAttribute(credential.handoffId)}">
          <input type="hidden" name="fleet_id" value="${escapeAttribute(credential.fleetId)}">
          <button type="submit">I saved the export session</button>
        </form>
      </section>
    </div>`,
  );
}

export function connectPage(
  user: SessionUser | null,
  claim: BrowserClaim | null,
): string {
  if (!claim) {
    return shell(
      "Activation not found · Managed Control Plane",
      user,
      messageCard("This activation link is not valid.", "Run `celld connect` again."),
    );
  }
  if (claim.expiresAt <= Date.now() && claim.status === "pending") {
    return shell(
      "Activation expired · Managed Control Plane",
      user,
      messageCard("This activation link expired.", "Run `celld connect` again."),
    );
  }
  if (claim.status === "consumed") {
    return shell(
      "Installation connected · Managed Control Plane",
      user,
      messageCard(
        "This celld installation is enrolled.",
        "You can close this tab and return to your terminal.",
        user ? `<a class="button" href="/control">Open control panel</a>` : "",
      ),
    );
  }
  if (claim.status === "approved") {
    const managed = claim.storageOrigin === "managed_r2";
    return shell(
      "Installation provisioning · Managed Control Plane",
      user,
      messageCard(
        managed
          ? "Fleet selected. Managed storage and the installation credential are being prepared."
          : "Fleet selected. The installation is being connected to your BYO bucket.",
        managed
          ? "Keep celld running. This page will update when the installation has received its credentials."
          : "Keep celld running. Bucket credentials stay on your machine and come from the standard AWS credential chain.",
        `<a class="button" href="${browserClaimPath(claim.browserCode)}">Check status</a>
         <script>setTimeout(() => location.reload(), 2000)</script>`,
      ),
    );
  }

  const details = `
    <dl class="details">
      <div><dt>Installation</dt><dd>${escapeHtml(claim.instanceName ?? claim.instanceId)}</dd></div>
      ${claim.platform ? `<div><dt>Platform</dt><dd>${escapeHtml(claim.platform)}</dd></div>` : ""}
      ${claim.version ? `<div><dt>Version</dt><dd>${escapeHtml(claim.version)}</dd></div>` : ""}
      <div><dt>Storage</dt><dd>${
    claim.storageOrigin === "byo"
      ? `BYO bucket · <code>s3://${escapeHtml(claim.bucket ?? "")}</code>`
      : "Managed R2"
  }</dd></div>
    </dl>`;
  const action = user
    ? `<form method="post" action="${browserClaimPath(claim.browserCode)}"
          data-enrollment-form>
        <input type="hidden" name="code" value="${escapeAttribute(claim.browserCode)}">
        <label for="environment">Environment</label>
        <div class="field-row">
          <input id="environment" name="environment" required maxlength="32"
            pattern="[a-z][a-z0-9-]{0,31}" value="${escapeAttribute(claim.requestedEnvironment)}">
          <button type="submit">Enroll installation</button>
        </div>
        <p class="hint">Lowercase letters, numbers, and hyphens. Defaults to <code>prod</code>.</p>
      </form>`
    : `<a class="button" href="/auth/google?return_to=${
      encodeURIComponent(browserClaimPath(claim.browserCode))
    }">Continue with Google</a>`;

  return shell(
    "Connect celld · Managed Control Plane",
    user,
    `<section>
      <h1>${user ? "Add this installation to your fleet" : "Authenticate this installation"}</h1>
      <p class="lede">The one-time link proves that you control the celld process waiting in your terminal.</p>
      ${details}
      ${action}
    </section>`,
  );
}

function onboarding(connected: boolean): string {
  return `<section>
    ${
    connected ? `<div class="notice">Approved. Waiting for celld to finish connecting.</div>` : ""
  }
    <h1>Enroll your first celld installation</h1>
    <p class="lede">Install the engine, run <code>celld</code>, then open its one-time activation link. The managed control plane can provision the bucket and add the instance to <code>prod</code> or another environment.</p>
    <div class="terminal">
      <code>curl -fsSL https://celld.dev/install.sh | sh</code>
    </div>
    <ol class="steps">
      <li><strong>Install</strong><span>The script verifies and installs celld without executing it.</span></li>
      <li><strong>Start</strong><span>Run <code>celld</code> to print the one-time activation link.</span></li>
      <li><strong>Authenticate</strong><span>Open the one-time celld.dev link printed in your terminal.</span></li>
      <li><strong>Connect</strong><span>Choose a fleet and environment; managed storage is provisioned when needed.</span></li>
    </ol>
    <p class="hint">Already installed? Run <code>celld</code>.</p>
  </section>`;
}

function fleetView(
  fleet: FleetSummary,
  cells: CellSummary[],
  deployToken: string,
  connected: boolean,
  view: ConsoleView,
  now: number,
  explorer: CellExplorerView | null,
): string {
  const body = view === "cells"
    ? cellsView(fleet, cells, explorer)
    : view === "deploy"
    ? deployView(fleet, deployToken)
    : view === "system"
    ? systemView(fleet)
    : nodesView(fleet, cells, now);

  return `<div class="stack">
    ${
    connected
      ? `<div class="notice">Installation approved. ${
        fleet.storage.origin === "byo"
          ? "The terminal will validate your customer-owned bucket and continue."
          : "Managed storage is provisioning; the terminal will continue when enrollment is complete."
      }</div>`
      : ""
  }
    <section class="fleet-head">
      <h1>${escapeHtml(fleet.name)}</h1>
      ${fleetNavigation(view)}
    </section>
    ${body}
  </div>`;
}

function fleetNavigation(view: ConsoleView): string {
  const items: Array<[ConsoleView, string]> = [
    ["nodes", "Nodes"],
    ["cells", "Cells"],
    ["deploy", "Deploy"],
    ["system", "System"],
  ];
  return `<nav class="fleet-nav" aria-label="Fleet sections">${
    items.map(([target, label]) =>
      target === view
        ? `<strong aria-current="page">${label}</strong>`
        : `<a href="/control?view=${target}">${label}</a>`
    ).join("")
  }</nav>`;
}

/** Nodes: what is running, and what each machine is carrying. */
function nodesView(fleet: FleetSummary, cells: CellSummary[], now: number): string {
  const installationName = new Map(
    fleet.environments.flatMap((environment) =>
      environment.instances.map((installation) =>
        [installation.id, installation.name ?? installation.id] as const
      )
    ),
  );
  const environmentSlug = new Map(
    fleet.environments.map((environment) => [environment.id, environment.slug] as const),
  );
  const installationPlatform = new Map(
    fleet.environments.flatMap((environment) =>
      environment.instances.map((installation) => [installation.id, installation.platform] as const)
    ),
  );
  const rows = fleet.nodes.map((node) => {
    const heartbeat = heartbeatStatus(node.updatedAt, now);
    const platform = [node.os, node.arch].filter(Boolean).join("/") ||
      installationPlatform.get(node.installationId) ||
      "unknown platform";
    const owned = cells.filter((cell) => cell.nodeSessionId === node.nodeSessionId);
    const ownedCount = owned.length || node.ownedCells;
    const carrying = owned.length
      ? `<a class="node-cells-link" href="/control?view=cells&node=${
        encodeURIComponent(node.nodeSessionId)
      }">carrying ${formatCount(ownedCount)} cell${ownedCount === 1 ? "" : "s"} →</a>`
      : ownedCount
      ? `carrying ${formatCount(ownedCount)} cell${ownedCount === 1 ? "" : "s"}`
      : "carrying nothing";
    return `
    <div class="node-row">
      <div class="row-head">
        <div class="node-heading">
          <span class="heartbeat-dot ${heartbeat.level}" aria-hidden="true"></span>
          <strong>${
      escapeHtml(
        node.hostname ??
          installationName.get(node.installationId) ??
          node.installationId,
      )
    }</strong>
          <small class="heartbeat-label ${heartbeat.level}">${
      escapeHtml(`${heartbeat.label} · heartbeat ${formatDuration(heartbeat.age)} ago`)
    }</small>
        </div>
        <time>${escapeHtml(formatDate(node.updatedAt))}</time>
      </div>
      <p><code>${escapeHtml(node.advertise)}</code> · ${
      escapeHtml(environmentSlug.get(node.environmentId) ?? node.environmentId)
    } · ${escapeHtml(platform)} · celld ${escapeHtml(node.version)}</p>
      <p>${
      heartbeat.level === "healthy"
        ? node.serving ? "serving" : "not serving"
        : `last reported ${node.serving ? "serving" : "not serving"}`
    } · ${carrying} · ${
      node.leaseActive ? `lease held ${formatDuration(node.leaseActiveMs)}` : "no lease"
    }</p>
      <p class="dim">session <code>${escapeHtml(node.nodeSessionId)}</code></p>
    </div>`;
  }).join("");
  return `<section aria-label="Nodes">
    ${
    rows ||
    `<p class="empty">${
      fleet.presenceAvailable
        ? "No nodes connected. Run <code>celld</code> on an enrolled machine."
        : "Control connection unavailable; node status unknown."
    }</p>`
  }
  </section>`;
}

/** Cells: every durable object in the fleet, running or hibernated. */
function cellsView(
  fleet: FleetSummary,
  cells: CellSummary[],
  explorer: CellExplorerView | null,
): string {
  const nodeName = new Map(
    fleet.nodes.map((node) => [node.nodeSessionId, node.hostname ?? node.advertise] as const),
  );
  const inspection = explorer?.inspection;
  const selected = explorer?.selectedCell;
  const tableLinks = inspection?.tables.map((table) => `
    <li>
      ${
    table.kind === "table"
      ? `<a href="/control?view=cells&cell=${encodeURIComponent(inspection.cellId)}&table=${
        encodeURIComponent(table.name)
      }"><code>${escapeHtml(table.name)}</code></a>`
      : `<code>${escapeHtml(table.name)}</code>`
  }
      <span class="dim">${escapeHtml(table.kind)}</span>
      ${
    table.sql
      ? `<details><summary>schema</summary><pre><code>${
        escapeHtml(table.sql)
      }</code></pre></details>`
      : ""
  }
    </li>`).join("") ?? "";
  const preview = inspection?.preview;
  const previewRows =
    preview?.rows.map((row) =>
      `<tr>${
        preview.columns.map((_, index) => `<td>${formatPreviewValue(row[index])}</td>`).join("")
      }</tr>`
    ).join("") ?? "";
  const inspector = selected
    ? `<section class="cell-inspector">
        <a class="back-link" href="/control?view=cells">← All cells</a>
        <h2><code>${escapeHtml(selected)}</code></h2>
        ${
      explorer?.inspectionError
        ? `<div class="notice error">Inspection unavailable: ${
          escapeHtml(explorer.inspectionError)
        }</div>`
        : inspection
        ? `<p class="hint">${
          inspection.source === "active"
            ? `Read-only snapshot from the owning node · epoch ${inspection.epoch}. It includes
              committed writes captured without pausing application code.`
            : `Read-only replicated snapshot · epoch ${inspection.epoch}. It may trail current
              writes by the fleet's replication window and does not wake application code.`
        }</p>
           <h3>Schema</h3>
           ${
          tableLinks
            ? `<ul class="schema-list">${tableLinks}</ul>`
            : `<p class="empty">This database has no application tables or views.</p>`
        }
           ${
          inspection.tablesTruncated
            ? `<p class="hint">Only the first 100 schema objects are shown.</p>`
            : ""
        }
           ${
          preview
            ? `<h3><code>${escapeHtml(preview.table)}</code> preview</h3>
               <div class="sqlite-preview"><table>
                 <thead><tr>${
              preview.columns.map((column) => `<th>${escapeHtml(column)}</th>`).join("")
            }</tr></thead>
                 <tbody>${previewRows}</tbody>
               </table></div>
               <p class="hint">First ${preview.rows.length} row${
              preview.rows.length === 1 ? "" : "s"
            }${preview.truncated ? "; more rows exist" : ""}. Values are bounded for display.</p>`
            : ""
        }`
        : `<p class="empty">Loading the replicated snapshot failed.</p>`
    }
      </section>`
    : "";
  if (selected) return inspector;

  const rows = cells.map((cell) => {
    const location = cell.state === "active" && cell.nodeSessionId
      ? nodeName.get(cell.nodeSessionId) ?? cell.nodeSessionId
      : cell.state === "hibernated"
      ? "fleet bucket"
      : "bucket replica";
    return `<tr>
      <td><a href="/control?view=cells&cell=${encodeURIComponent(cell.id)}"
        title="${escapeAttribute(cell.id)}"><code class="cell-id">${
      escapeHtml(compactCellId(cell.id))
    }</code></a></td>
      <td><span class="cell-state ${escapeAttribute(cell.state)}">${
      escapeHtml(cell.state === "unknown" ? "unknown" : cell.state)
    }</span></td>
      <td class="dim">${escapeHtml(location)}</td>
      <td class="dim">${cell.epoch === null ? "—" : formatCount(cell.epoch)}</td>
    </tr>`;
  }).join("");
  const inventoryAvailable = fleet.nodes.some((node) => node.cellsAvailable);
  const inventoryTruncated = fleet.nodes.some((node) => node.cellsTruncated);
  const filteredNode = explorer?.nodeFilter
    ? fleet.nodes.find((node) => node.nodeSessionId === explorer.nodeFilter)
    : null;
  const activeCount = cells.filter((cell) => cell.state === "active").length;
  const hibernatedCount = cells.filter((cell) => cell.state === "hibernated").length;
  const unknownCount = cells.filter((cell) => cell.state === "unknown").length;
  const isPaged = Boolean(
    explorer?.cursorTrail.length || explorer?.page?.nextCursor,
  );
  const reportedCount = filteredNode?.ownedCells ?? cells.length;
  const countParts = [
    `${formatCount(reportedCount)} cell${reportedCount === 1 ? "" : "s"}${isPaged ? " shown" : ""}`,
    activeCount ? `${formatCount(activeCount)} active` : "",
    hibernatedCount ? `${formatCount(hibernatedCount)} hibernated` : "",
    unknownCount ? `${formatCount(unknownCount)} residency unknown` : "",
  ].filter(Boolean).join(" · ");
  const filter = explorer?.nodeFilter
    ? `<p class="cell-filter">Showing cells on <strong>${
      escapeHtml(
        filteredNode?.hostname ??
          filteredNode?.advertise ??
          explorer.nodeFilter,
      )
    }</strong> · <a href="/control?view=cells">All cells</a></p>`
    : "";
  const trail = explorer?.cursorTrail ?? [];
  const previousPage = trail.length
    ? `<a href="${
      escapeAttribute(cellsPageHref(trail[trail.length - 1], trail.slice(0, -1)))
    }">← Previous</a>`
    : "";
  const nextPage = explorer?.page?.nextCursor
    ? `<a href="${
      escapeAttribute(
        cellsPageHref(
          explorer.page.nextCursor,
          [...trail, explorer.page.cursor],
        ),
      )
    }">Next →</a>`
    : "";
  const pagination = previousPage || nextPage
    ? `<nav class="cell-pagination" aria-label="Cell pages">
        ${previousPage || "<span></span>"}
        <span>Page ${formatCount(trail.length + 1)}</span>
        ${nextPage || "<span></span>"}
      </nav>`
    : "";
  return `<section>
    <div class="cells-heading">
      <h2>Cells</h2>
      ${countParts ? `<p>${escapeHtml(countParts)}</p>` : ""}
    </div>
    ${filter}
    ${
    explorer?.inventoryError
      ? `<div class="notice error">Durable inventory unavailable: ${
        escapeHtml(explorer.inventoryError)
      }</div>`
      : ""
  }
    ${
    rows
      ? `<div class="cell-table-wrap"><table class="cell-table">
          <thead><tr><th>Cell</th><th>State</th><th>Location</th><th>Epoch</th></tr></thead>
          <tbody>${rows}</tbody>
        </table></div>`
      : (
        explorer?.page
          ? `<p class="empty">No durable cells exist in this fleet.</p>`
          : inventoryAvailable
          ? `<p class="empty">No active cells reported by the selected node.</p>`
          : `<p class="empty">Active cell inventory is unavailable from the connected celld build.</p>`
      )
  }
    ${pagination}
    <p class="hint">${
    explorer?.page
      ? "Active cells are shown first. Hibernated identities come from the fleet bucket."
      : "This filtered view covers resident cells reported by the selected node."
  }${
    inventoryTruncated
      ? " At least one node's heartbeat inventory is truncated, so absent cells are not assumed to be hibernated."
      : ""
  }</p>
  </section>`;
}

function compactCellId(id: string): string {
  if (id.length <= 48) return id;
  const separator = id.indexOf(":");
  const prefix = separator >= 0 ? id.slice(0, separator + 1) : "";
  const body = separator >= 0 ? id.slice(separator + 1) : id;
  return `${prefix}${body.slice(0, 12)}…${body.slice(-8)}`;
}

function cellsPageHref(
  cursor: string | null,
  trail: Array<string | null>,
): string {
  const query = new URLSearchParams({ view: "cells" });
  if (cursor) query.set("cursor", cursor);
  for (const entry of trail) query.append("back", entry ?? "");
  return `/control?${query.toString()}`;
}

function formatPreviewValue(entry: CellPreviewValue | undefined): string {
  if (!entry || entry.type === "null") return `<span class="dim">NULL</span>`;
  if (entry.type === "blob") {
    return `<code>${escapeHtml(String(entry.value ?? ""))}</code> <span class="dim">(${
      entry.bytes ?? 0
    } bytes)</span>`;
  }
  const suffix = entry.truncated ? "…" : "";
  return `<code>${escapeHtml(String(entry.value ?? ""))}${suffix}</code>`;
}

/** Deploy: the two copy-pastable commands and what each costs, then history. */
function deployView(fleet: FleetSummary, deployToken: string): string {
  const populated = fleet.environments.filter((environment) =>
    environment.instances.length > 0 || environment.deployments.length > 0
  );
  const deployable = populated.length > 0 ? populated : [
    fleet.environments.find((environment) => environment.slug === "prod") ??
      fleet.environments[0],
  ].filter((environment) => environment !== undefined);
  const environments = deployable.map((environment, index) => {
    const wranglerId = `wrangler-deploy-${index}`;
    const celldId = `celld-deploy-${index}`;
    const wrangler = [
      `CLOUDFLARE_API_TOKEN='${deployToken}' \\`,
      `CLOUDFLARE_ACCOUNT_ID='${environment.id}' \\`,
      "CLOUDFLARE_API_BASE_URL=https://celld.dev/client/v4 \\",
      "npx wrangler@4 deploy",
    ].join("\n");
    return `<section>
      <h2>${escapeHtml(environment.slug)}</h2>
      <p class="hint">Either command deploys a Worker project into
        <code>${escapeHtml(environment.slug)}</code>. They are interchangeable, but
        they do not agree on a version hash for identical source, so prefer one.</p>

      <h3>Wrangler</h3>
      <div class="copy-row">
        <div class="terminal block command-lines"><code id="${wranglerId}">${
      escapeHtml(wrangler)
    }</code></div>
        <button type="button" class="copy-button" data-copy-target="${wranglerId}"
          aria-label="Copy complete Wrangler deploy command">Copy</button>
      </div>
      <div class="notice warning">
        <p>Wrangler prints a <code>workers.dev</code> URL on success, like
          <code>https://hello.celld.workers.dev</code>. <strong>That hostname does not
          exist and is not yours.</strong> Wrangler builds it from a field our API has
          to return and appends <code>.workers.dev</code> itself; nothing we send can
          suppress it. Set <code>"workers_dev": false</code> in your config and it
          prints nothing instead.</p>
        <p>This path also needs an enrolled <code>celld</code> running: the node is
          what writes the deployment to your bucket, so with none connected the
          command fails after twenty seconds.</p>
      </div>

      <h3>celld</h3>
      <div class="copy-row">
        <div class="terminal block command-lines"><code id="${celldId}">celld deploy</code></div>
        <button type="button" class="copy-button" data-copy-target="${celldId}"
          aria-label="Copy celld deploy command">Copy</button>
      </div>
      <div class="notice warning">
        <p><strong>Requires <code>esbuild</code> on PATH</strong>, which does the
          bundling. Without it the command stops and says so.</p>
        <p>Run it from a machine enrolled in <code>${escapeHtml(environment.slug)}</code>:
          it reads that enrollment for the bucket, so it needs no token and no running
          node. It understands <code>main</code>, <code>durable_objects</code>,
          <code>migrations</code>, and the compatibility keys; a config carrying
          assets, routes, or vars is refused by name rather than deployed without
          them. Deploy those with Wrangler.</p>
      </div>
      ${deploymentHistory(environment.deployments)}
    </section>`;
  }).join("");
  return environments || `<section><p class="empty">No environments yet.</p></section>`;
}

/** System: the page you visit when something is wrong. */
function systemView(fleet: FleetSummary): string {
  const byo = fleet.storage.origin === "byo";
  const usage = byo
    ? `<p class="empty">Usage is measured and billed by your bucket provider.</p>
      <p class="hint">CMCP never receives your bucket credentials and cannot observe it.</p>`
    : fleet.usage
    ? `<dl class="details">
        <div><dt>Stored</dt><dd>${
      escapeHtml(formatBytes(fleet.usage.payloadBytes + fleet.usage.metadataBytes))
    } across ${escapeHtml(formatCount(fleet.usage.objectCount))} objects</dd></div>
        <div><dt>Class A</dt><dd>${
      escapeHtml(formatCount(fleet.usage.classAOperations))
    } operations · trailing 30 days</dd></div>
        <div><dt>Class B</dt><dd>${
      escapeHtml(formatCount(fleet.usage.classBOperations))
    } operations · trailing 30 days</dd></div>
        <div><dt>Unclassified</dt><dd>${
      escapeHtml(formatCount(fleet.usage.unclassifiedOperations))
    } operations</dd></div>
        <div><dt>Sampled</dt><dd>${escapeHtml(formatDate(fleet.usage.latestObservedAt))}</dd></div>
      </dl>
      <p class="hint">Delayed provider analytics. Operational estimates, not billing authority.</p>`
    : `<p class="empty">Awaiting the first complete R2 Analytics window.</p>`;
  const exportAction = !byo && fleet.storage.bucket &&
      (fleet.storage.status === "ready" || fleet.storage.status === "suspended")
    ? `${
      confirmForm(
        "/control/storage/export/start",
        fleet.id,
        "Create read-only export?",
        "Opens a seven-day read-only export session against this fleet's bucket.",
        "Create read-only export",
        { hidden: { fleet_id: fleet.id } },
      )
    }
      <p class="hint">Creates a seven-day read-only export session. Stop every writer or use a
        confirmed snapshot before copying data.</p>`
    : byo
    ? `<p class="hint">You own the bucket and its credentials. CMCP cannot revoke, rotate, or
        export them.</p>`
    : `<p class="empty">Available once the managed bucket is ready.</p>`;
  return `<section>
    <h2>Storage</h2>
    <dl class="details">
      <div><dt>Origin</dt><dd>${byo ? "Customer-owned bucket (BYO)" : "Managed R2"}</dd></div>
      <div><dt>Status</dt><dd>${escapeHtml(fleet.storage.status)}</dd></div>
      <div><dt>Bucket</dt><dd>${
    escapeHtml(fleet.storage.bucket ? `s3://${fleet.storage.bucket}` : "Not provisioned")
  }</dd></div>
      <div><dt>Endpoint</dt><dd>${
    escapeHtml(fleet.storage.endpoint ?? "Not provisioned")
  }</dd></div>
    </dl>
    <p class="hint">celld talks to this bucket directly. It holds leases, ownership, deployments,
      and every cell's data. ${
    byo
      ? "Credentials stay in the standard AWS credential chain on your machine."
      : "This page can be unavailable without affecting serving."
  }</p>

    <h2 class="subhead">Usage</h2>
    ${usage}

    <h2 class="subhead">Export</h2>
    ${exportAction}

    <h2 class="subhead">Installations</h2>
    <p class="hint">An installation is one enrolled machine holding one scoped credential. Each
      running <code>celld</code> beneath it is a separate node session.</p>
    ${installationsList(fleet)}
  </section>`;
}

/** Revoked installations drop out of the table. The row and its audit trail stay in D1;
 * only the operator's working list is pruned. */
function installationsList(fleet: FleetSummary): string {
  const rows = fleet.environments.flatMap((environment) =>
    environment.instances
      .filter((installation) => installation.credentialStatus !== "revoked")
      .map((installation) => {
        const activeNodes = fleet.nodes.filter((node) =>
          node.installationId === installation.id
        ).length;
        return `<tr>
        <td><span class="status${activeNodes ? "" : " enrolled"}"></span>
          <strong title="${escapeAttribute(installation.id)}">${
          escapeHtml(installation.name ?? installation.id)
        }</strong> <span class="dim">${escapeHtml(environment.slug)}</span></td>
        <td class="dim">${escapeHtml(installation.platform ?? "—")}</td>
        <td class="dim">${escapeHtml(installation.version ?? "—")}</td>
        <td class="dim">${
          escapeHtml(installation.credentialStatus)
        } v${installation.credentialVersion}</td>
        <td class="dim">${activeNodes}</td>
        <td class="cred-actions"><div>${
          installationCredentialControls(installation, activeNodes, fleet.storage.origin)
        }</div></td>
      </tr>${installationNote(installation, fleet.storage.origin)}`;
      })
  ).join("");
  const table = rows
    ? `<div class="cred-table"><table>
        <thead><tr><th>Installation</th><th>Platform</th><th>Version</th><th>Credential</th>
          <th>Sessions</th><th></th></tr></thead>
        <tbody>${rows}</tbody>
      </table></div>`
    : `<p class="empty">No enrolled installations.</p>`;
  return table + revokedInstallations(fleet);
}

/** Revoked installations leave the table but not the page. A celld whose
 * credential was revoked keeps running and keeps failing against the bucket,
 * and this is the only place that explains why. */
function revokedInstallations(fleet: FleetSummary): string {
  const revoked = fleet.environments.flatMap((environment) =>
    environment.instances
      .filter((installation) => installation.credentialStatus === "revoked")
      .map((installation) => {
        const sessions = fleet.nodes.filter((node) =>
          node.installationId === installation.id
        ).length;
        const meta = [
          environment.slug,
          [installation.platform, installation.version].filter(Boolean).join(" · ") || "celld",
        ].join(" · ");
        return `<li><strong title="${escapeAttribute(installation.id)}">${
          escapeHtml(installation.name ?? installation.id)
        }</strong> <span class="dim">${escapeHtml(meta)}</span>${
          sessions
            ? `<span class="bad"> · ${sessions} node session${
              sessions === 1 ? "" : "s"
            } still connected and failing against the bucket; stop or re-enroll ${
              sessions === 1 ? "it" : "them"
            }</span>`
            : ""
        }</li>`;
      })
  );
  if (!revoked.length) return "";
  return `<details class="revoked-list">
    <summary>${formatCount(revoked.length)} revoked installation${
    revoked.length === 1 ? "" : "s"
  }</summary>
    <p class="hint">Revoked credentials cannot be restored. A celld still running under one
      cannot reach the bucket and must be stopped or re-enrolled.</p>
    <ul>${revoked.join("")}</ul>
  </details>`;
}

function installationNote(
  installation: FleetSummary["environments"][number]["instances"][number],
  storageOrigin: "managed_r2" | "byo",
): string {
  const note = installation.credentialError
    ? `<span class="bad">Last credential operation failed: ${
      escapeHtml(installation.credentialError)
    }</span>`
    : storageOrigin === "byo"
    ? `Bucket credentials are customer-owned and rotate through your storage provider. CMCP
       stores and revokes only this installation's control credential.`
    : installation.credentialStatus === "rotating"
    ? `A replacement credential is staged. Stop every celld process sharing this installation,
       then run <code>celld credentials refresh</code>. The old credential remains valid until
       the replacement is saved and acknowledged.`
    : "";
  return note ? `<tr class="cred-note"><td colspan="6">${note}</td></tr>` : "";
}

const TRASH_ICON = `<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" fill="none"
    stroke="currentColor" stroke-width="1.4" stroke-linecap="round"><path d="M2.5 4h11M6
    4V2.5h4V4M4 4l.7 9.5h6.6L12 4M6.5 6.5v5M9.5 6.5v5"/></svg>`;

/** A destructive POST guarded by the shared confirm dialog. Without JavaScript the
 * form posts no `confirmation` field and the server rejects it. */
function confirmForm(
  action: string,
  value: string,
  title: string,
  body: string,
  label: string,
  { danger = false, hidden = {}, icon = "", async = false }: {
    danger?: boolean;
    hidden?: Record<string, string>;
    icon?: string;
    async?: boolean;
  } = {},
): string {
  const fields = Object.entries(hidden).map(([name, field]) =>
    `<input type="hidden" name="${escapeAttribute(name)}" value="${escapeAttribute(field)}">`
  ).join("");
  const face = icon
    ? `${icon}<span class="visually-hidden">${escapeHtml(label)}</span>`
    : escapeHtml(label);
  return `<form method="post" action="${escapeAttribute(action)}"
    data-confirm="${escapeAttribute(body)}" data-confirm-title="${escapeAttribute(title)}"
    data-confirm-action="${escapeAttribute(label)}"${async ? " data-async" : ""}
    data-confirm-value="${escapeAttribute(value)}">${fields}
    <button type="submit" title="${escapeAttribute(label)}"
      class="${danger ? "danger" : "quiet"}${icon ? " icon" : ""}">${face}</button>
  </form>`;
}

function installationCredentialControls(
  installation: FleetSummary["environments"][number]["instances"][number],
  activeNodes: number,
  storageOrigin: "managed_r2" | "byo",
): string {
  const sessions = activeNodes
    ? `${activeNodes} node session${activeNodes === 1 ? "" : "s"} currently report connected. `
    : "";
  const rotate = storageOrigin === "byo" || installation.credentialStatus === "rotating"
    ? ""
    : confirmForm(
      `/control/installations/${encodeURIComponent(installation.id)}/rotate`,
      installation.id,
      "Rotate credential?",
      "Stages a replacement credential. Every celld process sharing this installation must run " +
        "celld credentials refresh before the old one is retired.",
      "Rotate",
    );
  const revoke = confirmForm(
    `/control/installations/${encodeURIComponent(installation.id)}/revoke`,
    installation.id,
    "Revoke installation?",
    `${sessions}Revocation affects every local process sharing this installation, and removes ` +
      "it from this table. Other installations in the fleet keep their own credentials.",
    "Revoke",
    { danger: true, icon: TRASH_ICON, async: true },
  );
  return `${rotate}${revoke}`;
}

function deploymentHistory(
  deployments: FleetSummary["environments"][number]["deployments"],
): string {
  if (!deployments.length) {
    return `<div class="deployments"><p class="empty">No deployments yet.</p></div>`;
  }
  return `<div class="deployments">
    <h3>Application history</h3>
    ${
    deployments.map((deployment) => `
      <div class="deployment">
        <span class="deploy-status ${escapeAttribute(deployment.status)}">${
      escapeHtml(deployment.current ? "current" : deployment.status)
    }</span>
        <div><strong>${escapeHtml(deployment.scriptName)}</strong>
          <small>${escapeHtml(deployment.version)}</small></div>
        <time>${escapeHtml(formatDate(deployment.createdAt))}</time>
        ${deployment.error ? `<p>${escapeHtml(deployment.error)}</p>` : ""}
      </div>`).join("")
  }
  </div>`;
}

function formatDuration(milliseconds: number): string {
  if (milliseconds < 60_000) return `${Math.floor(milliseconds / 1_000)}s`;
  if (milliseconds < 3_600_000) return `${Math.floor(milliseconds / 60_000)}m`;
  return `${(milliseconds / 3_600_000).toFixed(1)}h`;
}

function heartbeatStatus(
  updatedAt: number,
  now: number,
): { age: number; label: "live" | "delayed" | "stale"; level: "healthy" | "delayed" | "stale" } {
  const age = Math.max(0, now - updatedAt);
  if (age <= 60_000) return { age, label: "live", level: "healthy" };
  if (age <= 120_000) return { age, label: "delayed", level: "delayed" };
  return { age, label: "stale", level: "stale" };
}

function formatCount(value: number): string {
  return new Intl.NumberFormat("en-US").format(value);
}

function formatBytes(value: number): string {
  if (value < 1_024) return `${value} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let amount = value;
  let unit = -1;
  do {
    amount /= 1_024;
    unit++;
  } while (amount >= 1_024 && unit < units.length - 1);
  return `${amount >= 10 ? amount.toFixed(1) : amount.toFixed(2)} ${units[unit]}`;
}

function shell(
  title: string,
  user: SessionUser | null,
  content: string,
  live = false,
): string {
  const account = user
    ? `<div class="account">
        ${user.pictureUrl ? `<img src="${escapeAttribute(user.pictureUrl)}" alt="">` : ""}
        <div><strong>${escapeHtml(user.name ?? user.email)}</strong><span>${
      escapeHtml(user.email)
    }</span></div>
        <form method="post" action="/auth/logout"><button class="quiet">Sign out</button></form>
      </div>`
    : "";

  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${escapeHtml(title)}</title>
  <style>
    :root { color-scheme: light dark;
      font: 15px/1.6 ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif;
      --bg: #fff; --ink: #17191c; --muted: #6f757c; --line: #e5e7ea; --soft: #f7f8f9;
      --good: #2b6a43; --bad: #9c332a; --warn: #7a5a0d; --width: 46rem; }
    @media (prefers-color-scheme: dark) {
      :root { --bg: #121316; --ink: #e3e5e8; --muted: #8d939a; --line: #2a2d31; --soft: #1a1c1f;
        --good: #7ac396; --bad: #dd928b; --warn: #d0a95c; } }
    * { box-sizing: border-box; }
    body { margin: 0; color: var(--ink); background: var(--bg); }
    header { border-bottom: 1px solid var(--line); }
    .bar, main { width: 100%; max-width: var(--width); margin: 0 auto; padding-inline: 20px; }
    .bar { display: flex; align-items: center; justify-content: space-between; gap: 16px;
      padding-block: 14px; }
    main { padding-block: 12px 120px; }
    .brand { color: var(--ink); font-weight: 600; text-decoration: none; }
    a { color: var(--ink); text-underline-offset: 2px; }
    a:hover { color: var(--muted); }
    .stack { display: grid; min-width: 0; }
    .stack > *, .deploy-box { min-width: 0; }
    section, article.environment { padding-block: 32px; }
    .stack > section + section, .stack > article, .stack > .notice + section {
      border-top: 1px solid var(--line); }
    h1, h2, h3 { margin: 0 0 10px; line-height: 1.3; }
    h1 { font-size: 19px; font-weight: 600; }
    h2 { font-size: 15px; font-weight: 600; }
    h3 { margin-top: 20px; font-size: 14px; font-weight: 600; }
    h2.subhead { margin-top: 32px; }
    p { margin: 0 0 10px; } .lede { max-width: 68ch; color: var(--muted); }
    .eyebrow { margin: 0 0 4px; color: var(--muted); font-size: 13px; }
    small, .hint, .empty, .steps span, time { color: var(--muted); font-size: 13px; }
    .hint { max-width: 72ch; }
    .button, button { display: inline-block; margin-top: 14px; border: 1px solid var(--ink);
      border-radius: 5px; padding: 7px 13px; color: var(--bg); background: var(--ink);
      font: inherit; font-size: 14px; text-decoration: none; cursor: pointer; }
    .button:hover, button:hover { color: var(--bg); opacity: .82; }
    button:disabled { cursor: wait; opacity: .6; }
    button.is-submitting:after { content: ""; display: inline-block; width: .75em; height: .75em;
      margin-left: .6em; border: 2px solid currentColor; border-right-color: transparent;
      border-radius: 50%; vertical-align: -.1em; animation: spin .7s linear infinite; }
    @keyframes spin { to { transform: rotate(360deg); } }
    .quiet { margin: 0; border-color: var(--line); color: var(--muted); background: transparent; }
    .quiet:hover { color: var(--ink); opacity: 1; }
    .account { display: flex; align-items: center; gap: 10px; font-size: 13px; }
    .account img { width: 26px; height: 26px; border-radius: 50%; }
    .account > div { display: grid; } .account strong { font-weight: 500; }
    .account span { color: var(--muted); }
    .account form { margin: 0; }
    code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: .92em; }
    .terminal { margin: 14px 0; border: 1px solid var(--line); border-radius: 5px;
      padding: 12px 14px; overflow-x: auto; background: var(--soft); }
    .terminal code:before { content: "$ "; color: var(--muted); }
    .terminal.plain code:before { content: none; }
    .terminal.compact { display: inline-block; margin-bottom: 0; }
    .terminal.block { display: block; width: 100%; max-width: 100%; min-width: 0;
      white-space: nowrap; }
    .terminal.block code { display: block; width: max-content; min-width: 100%; }
    .terminal.command-lines code { white-space: pre; }
    .copy-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 8px;
      min-width: 0; align-items: start; }
    .copy-button { min-width: 68px; margin: 14px 0 0; border-color: var(--line);
      color: var(--ink); background: var(--bg); }
    .copy-button:hover { color: var(--ink); background: var(--soft); opacity: 1; }
    .export-command code { display: block; white-space: pre; }
    .steps { margin: 12px 0; padding-left: 1.4em; }
    .steps li { margin-bottom: 6px; padding-left: 4px; }
    .steps strong { margin-right: .5em; font-weight: 500; }
    .details { margin: 14px 0; }
    .details div { display: grid; grid-template-columns: 150px minmax(0, 1fr); gap: 12px;
      padding: 7px 0; border-bottom: 1px solid var(--line); }
    .details div:first-child { border-top: 1px solid var(--line); }
    .details dt { color: var(--muted); } .details dd { margin: 0; overflow-wrap: anywhere; }
    label { display: block; margin-top: 14px; color: var(--muted); font-size: 13px; }
    select, input { min-width: 0; flex: 1; margin-top: 5px; border: 1px solid var(--line);
      border-radius: 5px; padding: 7px 9px; color: var(--ink); background: var(--bg);
      font: inherit; font-size: 14px; }
    .field-row, .action-row { display: flex; gap: 8px; align-items: stretch; }
    .field-row button, .action-row button { margin-top: 5px; }
    .notice { margin: 14px 0; border: 1px solid var(--line); border-left: 2px solid var(--ink);
      border-radius: 0 5px 5px 0; padding: 10px 14px; background: var(--soft); font-size: 14px; }
    .notice.warning, .notice.error { border-left-color: var(--bad); }
    .environment-head { display: flex; justify-content: space-between; align-items: baseline;
      gap: 12px; }
    .badge, .environment-head h2 { margin: 0; }
    .badge { color: var(--muted); font-size: 13px; }
    .nodes { margin-top: 20px; }
    .node-list, .instance-list { margin: 10px 0 12px; }
    .node, .instance { display: grid; grid-template-columns: 9px minmax(0, 1fr) auto; gap: 10px;
      align-items: baseline; padding: 9px 0; border-bottom: 1px solid var(--line); }
    .node:first-child, .instance:first-child { border-top: 1px solid var(--line); }
    .node div, .instance div { display: grid; }
    .status { width: 7px; height: 7px; border-radius: 50%; background: var(--good);
      transform: translateY(-2px); }
    .status.enrolled { background: var(--muted); }
    .fleet-nav { display: flex; flex-wrap: wrap; gap: 4px 16px; margin-top: 14px; }
    .fleet-nav strong { font-weight: 600; }
    .fleet-nav a { color: var(--muted); text-decoration: none; }
    .fleet-nav a:hover { color: var(--ink); text-decoration: underline; }
    .node-row { padding: 12px 0; border-bottom: 1px solid var(--line); }
    .cells-heading { display: flex; flex-wrap: wrap; align-items: baseline;
      justify-content: space-between; gap: 6px 16px; margin-bottom: 12px; }
    .cells-heading h2, .cells-heading p { margin: 0; }
    .cells-heading p, .cell-filter { color: var(--muted); font-size: 13px; }
    .cell-filter { margin: -4px 0 12px; }
    .cell-filter strong { color: var(--ink); font-weight: 500; }
    .cell-table-wrap { width: 100%; overflow-x: auto; border-block: 1px solid var(--line); }
    .cell-table { width: 100%; min-width: 560px; border-collapse: collapse; table-layout: fixed; }
    .cell-table th, .cell-table td { padding: 7px 8px; border-bottom: 1px solid var(--line);
      text-align: left; vertical-align: middle; font-size: 13px; }
    .cell-table tr:last-child td { border-bottom: 0; }
    .cell-table th { color: var(--muted); font-size: 11px; font-weight: 500;
      letter-spacing: .04em; text-transform: uppercase; }
    .cell-table th:first-child { width: 48%; }
    .cell-table th:nth-child(2) { width: 16%; }
    .cell-table th:nth-child(3) { width: 26%; }
    .cell-table th:last-child { width: 10%; text-align: right; }
    .cell-table td:last-child { text-align: right; }
    .cell-id { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .cell-state { display: inline-flex; align-items: center; gap: 6px; white-space: nowrap; }
    .cell-state:before { content: ""; width: 6px; height: 6px; border-radius: 50%;
      background: var(--muted); }
    .cell-state.active { color: var(--good); }
    .cell-state.active:before { background: var(--good); }
    .cell-state.unknown { color: var(--warn); }
    .cell-state.unknown:before { background: var(--warn); }
    .cell-pagination { display: grid; grid-template-columns: 1fr auto 1fr; gap: 16px;
      align-items: center; margin-top: 14px; color: var(--muted); font-size: 13px; }
    .cell-pagination > :last-child { justify-self: end; }
    .cell-inspector h2 { margin: 10px 0; font-size: 18px; overflow-wrap: anywhere; }
    .cell-inspector h3 { margin: 22px 0 8px; font-size: 14px; }
    .back-link { color: var(--muted); font-size: 13px; }
    .schema-list { margin: 0; padding: 0; list-style: none; }
    .schema-list li { padding: 9px 0; border-bottom: 1px solid var(--line); }
    .schema-list details { margin-top: 6px; }
    .schema-list pre { margin: 6px 0 0; padding: 10px; overflow-x: auto;
      background: var(--soft); }
    .sqlite-preview { overflow: auto; border: 1px solid var(--line); }
    .sqlite-preview table { width: max-content; min-width: 100%; border-collapse: collapse; }
    .sqlite-preview th, .sqlite-preview td { padding: 8px 10px;
      border-right: 1px solid var(--line); border-bottom: 1px solid var(--line);
      text-align: left; white-space: nowrap; }
    .sqlite-preview th { background: var(--soft); font-size: 12px; }
    .row-head { display: flex; justify-content: space-between; gap: 12px; align-items: baseline; }
    .row-head strong { font-weight: 600; }
    .node-heading { display: flex; flex-wrap: wrap; align-items: center; gap: 5px 7px; }
    .heartbeat-dot { width: 8px; height: 8px; border-radius: 50%; background: var(--good);
      box-shadow: 0 0 0 2px color-mix(in srgb, var(--good) 16%, transparent); }
    .heartbeat-dot.delayed { background: var(--warn);
      box-shadow: 0 0 0 2px color-mix(in srgb, var(--warn) 16%, transparent); }
    .heartbeat-dot.stale { background: var(--bad);
      box-shadow: 0 0 0 2px color-mix(in srgb, var(--bad) 16%, transparent); }
    .heartbeat-label { color: var(--good); font-size: 12px; }
    .heartbeat-label.delayed { color: var(--warn); }
    .heartbeat-label.stale { color: var(--bad); }
    .node-row p { margin: 2px 0 0; color: var(--muted); font-size: 13px; }
    .node-cells-link { color: var(--ink); font-weight: 600; text-decoration-thickness: 1px; }
    .good { color: var(--good); } .dim { color: var(--muted); }
    .cred-table { margin: 10px 0 0; overflow-x: auto; }
    .cred-table table { width: 100%; border-collapse: collapse; font-size: 14px; }
    .cred-table th { color: var(--muted); font-size: 12px; font-weight: 500; text-align: left; }
    .cred-table th, .cred-table td { padding: 8px 10px 8px 0; white-space: nowrap;
      border-bottom: 1px solid var(--line); }
    .cred-table thead th { border-bottom: 1px solid var(--line); }
    .cred-table .status { display: inline-block; margin-right: 7px; }
    .cred-actions { padding-right: 0; }
    .cred-actions > div { display: flex; gap: 6px; justify-content: flex-end; }
    .cred-actions form { margin: 0; }
    .cred-actions button { margin: 0; padding: 3px 9px; font-size: 13px; }
    .cred-actions button.icon { display: grid; place-items: center; padding: 5px; }
    .revoked-list { margin-top: 16px; }
    .revoked-list summary { color: var(--muted); font-size: 13px; cursor: pointer; }
    .revoked-list ul { margin: 8px 0 0; padding-left: 18px; font-size: 14px; }
    .revoked-list li { margin-bottom: 4px; }
    .revoked-list .bad { color: var(--bad); }
    .cred-note td { color: var(--muted); font-size: 13px; white-space: normal; }
    .cred-note .bad, .cred-note td.bad { color: var(--bad); }
    .cred-table tbody tr { transition: opacity .18s ease; }
    .cred-table tbody tr[aria-busy="true"] { opacity: .5; }
    .cred-table tbody tr.leaving { opacity: 0; }
    .cred-actions button.icon.is-submitting svg { display: none; }
    .cred-actions button.icon.is-submitting:after { width: 14px; height: 14px; margin: 0; }
    .visually-hidden { position: absolute; width: 1px; height: 1px; overflow: hidden;
      clip-path: inset(50%); white-space: nowrap; }
    button.danger { margin: 0; border-color: var(--line); color: var(--bad);
      background: transparent; }
    button.danger:hover { color: var(--bg); background: var(--bad); opacity: 1; }
    dialog { max-width: 30rem; border: 1px solid var(--line); border-radius: 8px;
      padding: 20px 22px; color: var(--ink); background: var(--bg); }
    dialog::backdrop { background: rgb(0 0 0 / .45); }
    dialog p { margin: 0; color: var(--muted); font-size: 14px; }
    .dialog-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 18px; }
    .deploy-box, .deployments { margin-top: 22px; }
    .deployment { display: grid; grid-template-columns: 74px minmax(0, 1fr) auto; gap: 10px;
      align-items: baseline; padding: 9px 0; border-bottom: 1px solid var(--line); }
    .deployment:first-of-type { border-top: 1px solid var(--line); }
    .deployment div { display: grid; }
    .deployment > p { grid-column: 2 / -1; margin: 0; color: var(--bad); font-size: 13px; }
    .deploy-status { color: var(--muted); font-size: 12px; }
    .deploy-status.deployed { color: var(--good); }
    .deploy-status.failed { color: var(--bad); }
    .deploy-status.applying { color: var(--warn); }
    .compact { display: grid; }
    @media (max-width: 640px) {
      .account > div { display: none; }
      .field-row, .action-row { display: block; }
      .field-row input, .field-row button, .action-row input, .action-row button { width: 100%; }
      .copy-row { grid-template-columns: minmax(0, 1fr); }
      .copy-button { width: 100%; margin: 8px 0 0; }
      .details div { grid-template-columns: minmax(0, 1fr); gap: 0; }
      .node, .instance { grid-template-columns: 9px minmax(0, 1fr); }
      .node time, .instance time { grid-column: 2; }
      .deployment { grid-template-columns: 74px minmax(0, 1fr); }
      .deployment time { grid-column: 2; }
    }
  </style>
</head>
<body>
  <header><div class="bar"><a class="brand" href="/">cells</a>${account}</div></header>
  <main${live ? " data-live" : ""}>${content}</main>
  <dialog id="confirm-dialog">
    <form method="dialog">
      <h2 id="confirm-title"></h2>
      <p id="confirm-body"></p>
      <div class="dialog-actions">
        <button value="cancel" class="quiet">No</button>
        <button value="confirm" class="danger" id="confirm-ok">Yes</button>
      </div>
    </form>
  </dialog>
  <script src="/control.js" defer></script>
</body>
</html>`;
}

function messageCard(title: string, body: string, action = ""): string {
  return `<section>
    <h1>${escapeHtml(title)}</h1>
    <p class="lede">${escapeHtml(body)}</p>
    ${action}
  </section>`;
}

function formatDate(timestamp: number): string {
  const iso = new Date(timestamp).toISOString();
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)} UTC`;
}

function escapeHtml(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#039;");
}

function escapeAttribute(value: string): string {
  return escapeHtml(value);
}

function shellQuote(value: string): string {
  return `'${value.replaceAll("'", "'\\''")}'`;
}
