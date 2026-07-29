import assert from "node:assert/strict";
import type { BrowserClaim, FleetSummary } from "../control-plane/activation.ts";
import type { SessionUser } from "../control-plane/auth.ts";
import {
  activeCellSummaries,
  connectPage,
  consolePage,
  consoleView,
  docsPage,
  durableCellSummaries,
  managedStorageExportPage,
} from "../control-plane/html.ts";
import type { CellSummary } from "../control-plane/html.ts";

const user: SessionUser = {
  id: "user-1",
  email: "person@example.com",
  name: "Person",
  pictureUrl: null,
  expiresAt: Date.now() + 60_000,
};

Deno.test("public quickstart names every current deployment boundary", () => {
  const page = docsPage();
  assert.match(page, /celld token/);
  assert.match(page, /npx wrangler@4 deploy/);
  assert.match(page, /starters\/vite-chat\/init\.sh/);
  assert.match(page, /Node\.js 20\.18 or newer/);
  assert.match(page, /assets\.directory/);
  assert.match(page, /content-addressed in the fleet bucket/);
  assert.doesNotMatch(page, /unsupported static-assets protocol/);
  assert.match(page, /Each\s+machine has its own installation and needs its own approval/);
  assert.match(page, /0\.0\.0\.0:8000/);
  assert.match(page, /share port YOUR-VM 8000/);
  assert.match(page, /share set-public YOUR-VM/);
  assert.match(page, /older preview binary/);
  assert.doesNotMatch(page, /github\.com\/denoland\/cells/);
});

function claim(status: BrowserClaim["status"]): BrowserClaim {
  return {
    browserCode: "claim_1234567890",
    instanceId: "inst_1234567890",
    instanceName: "Demo laptop",
    requestedEnvironment: "prod",
    version: "0.0.0",
    platform: "darwin-arm64",
    storageOrigin: "managed_r2",
    bucket: null,
    endpoint: null,
    region: null,
    status,
    expiresAt: Date.now() + 60_000,
  };
}

Deno.test("approved and consumed claims have distinct provisioning states", () => {
  const approved = connectPage(user, claim("approved"));
  assert.match(approved, /Keep celld running/);
  assert.doesNotMatch(approved, /This celld installation is enrolled/);

  const consumed = connectPage(user, claim("consumed"));
  assert.match(consumed, /This celld installation is enrolled/);

  const byoClaim = claim("pending");
  byoClaim.storageOrigin = "byo";
  byoClaim.bucket = "customer-bucket";
  byoClaim.endpoint = "https://objects.example.com";
  byoClaim.region = "us-west-2";
  const byo = connectPage(user, byoClaim);
  assert.match(byo, /BYO bucket · <code>s3:\/\/customer-bucket<\/code>/);
  assert.doesNotMatch(byo, /access key|secret/i);
});

Deno.test("pending enrollment form exposes the submitting-state hook", () => {
  const page = connectPage(user, claim("pending"));
  assert.match(page, /data-enrollment-form/);
  assert.match(page, /Enroll installation/);
  assert.match(page, /button\.is-submitting/);
});

Deno.test("new fleets show storage and node progress before an installation exists", () => {
  const fleet: FleetSummary = {
    id: "fleet-1",
    name: "My fleet",
    apiTokenVersion: 1,
    storage: {
      origin: "managed_r2",
      status: "provisioning",
      bucket: null,
      endpoint: null,
    },
    usage: null,
    presenceAvailable: true,
    nodes: [],
    activity: [],
    environments: [{
      id: "environment-1",
      slug: "prod",
      instances: [],
      deployments: [],
    }],
  };
  const page = consolePage(user, fleet, "deploy-token", true);
  assert.match(page, /provisioning/);
  assert.match(page, /Run <code>celld<\/code> on an enrolled machine/);
  assert.match(page, /Managed storage is provisioning/);
});

Deno.test("console contains long deployment commands without widening the page", () => {
  const fleet: FleetSummary = {
    id: "fleet-1",
    name: "My fleet",
    apiTokenVersion: 1,
    storage: {
      origin: "managed_r2",
      status: "ready",
      bucket: "fleet-bucket",
      endpoint: "https://example.r2.cloudflarestorage.com",
    },
    usage: null,
    presenceAvailable: true,
    nodes: [],
    activity: [],
    environments: [
      {
        id: "orphan-environment",
        slug: "northstar-r5",
        instances: [],
        deployments: [],
      },
      {
        id: "environment-1",
        slug: "prod",
        instances: [],
        deployments: [],
      },
    ],
  };
  const page = consolePage(user, fleet, "x".repeat(256), false, "deploy");

  assert.match(page, /grid-template-columns: minmax\(0, 1fr\)/);
  assert.match(page, /\.stack \{[^}]*min-width: 0/);
  assert.match(page, /\.terminal\.block \{[^}]*width: 100%;[^}]*max-width: 100%/);
  assert.match(page, /\.terminal\.block code \{[^}]*width: max-content/);
  // Two commands per deployable environment: Wrangler and celld.
  assert.equal(page.match(/class="copy-button"/g)?.length, 2);
  assert.match(page, /<script src="\/control\.js" defer><\/script>/);
  assert.match(page, /CLOUDFLARE_ACCOUNT_ID=&#039;environment-1&#039;/);
  assert.doesNotMatch(page, /northstar-r5/);
  assert.match(page, /CLOUDFLARE_API_BASE_URL=https:\/\/celld\.dev\/client\/v4/);
  assert.match(page, /npx wrangler@4 deploy/);
  assert.doesNotMatch(page, /\bCF_API_BASE_URL=/);
  assert.ok(
    page.includes(
      `CLOUDFLARE_API_TOKEN=&#039;${"x".repeat(256)}&#039;`,
    ),
  );

  // Both paths are offered, each next to what it costs. The workers.dev URL
  // Wrangler prints is not ours and does not resolve, and celld cannot bundle
  // without esbuild; a deploy page that omits either sends people somewhere
  // that does not exist or to a command that stops on them.
  assert.match(page, /<code id="celld-deploy-\d+">celld deploy<\/code>/);
  assert.match(page, /hello\.celld\.workers\.dev/);
  assert.match(page, /is not yours/);
  assert.match(page, /Requires <code>esbuild<\/code> on PATH/);
  assert.equal(page.match(/class="notice warning"/g)?.length, 2);
});

Deno.test("fleet views keep presence and bucket authority distinct", () => {
  const fleet: FleetSummary = {
    id: "fleet-1",
    name: "My fleet",
    apiTokenVersion: 1,
    storage: {
      origin: "managed_r2",
      status: "ready",
      bucket: "fleet-bucket",
      endpoint: "https://example.r2.cloudflarestorage.com",
    },
    usage: {
      periodStart: 1,
      periodEnd: 2,
      latestObservedAt: 2,
      classAOperations: 12_345,
      classBOperations: 67_890,
      freeOperations: 4,
      unclassifiedOperations: 2,
      payloadBytes: 1_048_576,
      metadataBytes: 1_024,
      objectCount: 321,
      uploadCount: 0,
    },
    presenceAvailable: true,
    nodes: [{
      fleetId: "fleet-1",
      nodeSessionId: "node-session-1",
      installationId: "installation-1",
      environmentId: "environment-1",
      advertise: "127.0.0.1:8080",
      listen: "127.0.0.1:8080",
      version: "0.0.0",
      hostname: "host-one",
      os: "linux",
      arch: "x86_64",
      connectedAt: 1,
      updatedAt: 2,
      serving: true,
      ownedCells: 1,
      cells: [{ id: "room:general", epoch: 4 }],
      cellsAvailable: true,
      cellsTruncated: false,
      leaseActive: true,
      leaseActiveCells: 1,
      leaseActiveMs: 1_000,
      leaseClassAWrites: 2,
      leaseClassBReads: 1,
      leaseShadow: {
        bucketStatus: "live",
        bucketNodeSessionId: "node-session-1",
        bucketAdvertise: "127.0.0.1:8080",
        bucketExpiresAt: 10_000,
        checkedAt: 2,
        agreement: "agree",
        reason: "active_matches_live_bucket",
      },
      activity: {
        acquired: 1,
        proxied: 2,
        expiredOwnerLeases: 0,
        restored: 0,
        advancedEpochs: 0,
      },
    }],
    activity: [{
      nodeSessionId: "node-session-1",
      installationId: "installation-1",
      environmentId: "environment-1",
      kind: "proxy",
      count: 2,
      observedAt: 2,
    }],
    environments: [{
      id: "environment-1",
      slug: "prod",
      instances: [{
        id: "installation-1",
        name: "Demo laptop",
        version: "0.0.0",
        platform: "darwin-arm64",
        connectedAt: 1,
        lastSeenAt: 2,
        credentialStatus: "active",
        credentialVersion: 1,
        credentialError: null,
        rotationStartedAt: null,
      }],
      deployments: [],
    }],
  };

  const cells: CellSummary[] = [
    {
      id: "room:general",
      state: "active",
      nodeSessionId: "node-session-1",
      epoch: 4,
      bytes: 2_048,
      tables: 3,
      lastWriteAt: 2,
    },
    {
      id: "room:archived",
      state: "hibernated",
      nodeSessionId: null,
      epoch: 9,
      bytes: 512,
      tables: 1,
      lastWriteAt: 1,
    },
  ];
  assert.deepEqual(activeCellSummaries(fleet.nodes, "node-session-1"), [{
    id: "room:general",
    state: "active",
    nodeSessionId: "node-session-1",
    epoch: 4,
    bytes: null,
    tables: null,
    lastWriteAt: null,
  }]);
  assert.deepEqual(activeCellSummaries(fleet.nodes, "another-node"), []);

  const nodes = consolePage(user, fleet, "deploy-token", false, "nodes", cells, 2);
  assert.doesNotMatch(nodes, /Node status is live telemetry/);
  assert.doesNotMatch(nodes, /authoritative for leases and ownership/);
  assert.doesNotMatch(nodes, /<h2>Nodes<\/h2>/);
  assert.match(nodes, /127\.0\.0\.1:8080/);
  assert.match(nodes, /host-one/);
  assert.match(nodes, /linux\/x86_64/);
  assert.match(
    nodes,
    /<a class="node-cells-link" href="\/control\?view=cells&node=node-session-1">carrying 1 cell →<\/a>/,
  );
  assert.match(nodes, /lease held 1s/);
  assert.match(nodes, /heartbeat-dot healthy/);
  assert.match(nodes, /live · heartbeat 0s ago/);

  // A count without identities must not offer a dead inventory link.
  const nodesWithoutInventory = consolePage(
    user,
    fleet,
    "deploy-token",
    false,
    "nodes",
    [],
    62_002,
  );
  assert.match(nodesWithoutInventory, /carrying 1 cell/);
  assert.doesNotMatch(nodesWithoutInventory, /<a class="node-cells-link"/);
  assert.match(nodesWithoutInventory, /heartbeat-dot delayed/);
  assert.match(nodesWithoutInventory, /delayed · heartbeat 1m ago/);
  assert.match(nodesWithoutInventory, /last reported serving/);

  const staleNode = consolePage(user, fleet, "deploy-token", false, "nodes", [], 122_003);
  assert.match(staleNode, /heartbeat-dot stale/);
  assert.match(staleNode, /stale · heartbeat 2m ago/);
  assert.match(staleNode, /last reported serving/);

  const cellsView = consolePage(user, fleet, "deploy-token", false, "cells", cells);
  assert.match(cellsView, /room:general/);
  assert.match(cellsView, /host-one/);
  assert.match(cellsView, /room:archived/);
  assert.match(cellsView, /fleet bucket/);
  assert.match(cellsView, />9<\/td>/);
  assert.match(cellsView, /class="cell-table"/);

  const durableCells = durableCellSummaries(fleet.nodes, [
    "room:archived",
    "room:general",
  ]);
  assert.deepEqual(durableCells.map(({ id, state, epoch }) => ({ id, state, epoch })), [
    { id: "room:general", state: "active", epoch: 4 },
    { id: "room:archived", state: "hibernated", epoch: null },
  ]);
  assert.deepEqual(
    durableCellSummaries(
      fleet.nodes,
      ["room:general", "room:archived"],
      false,
      true,
    ).map((cell) => cell.id),
    ["room:archived"],
  );
  const explorerPage = consolePage(
    user,
    fleet,
    "deploy-token",
    false,
    "cells",
    durableCells,
    2,
    {
      page: {
        cells: ["room:archived", "room:general"],
        cursor: null,
        nextCursor: "opaque+/cursor",
      },
      inspection: {
        cellId: "room:archived",
        epoch: 9,
        source: "replicated",
        tables: [{
          name: "messages",
          kind: "table",
          sql: "CREATE TABLE messages (body TEXT)",
        }],
        tablesTruncated: false,
        preview: {
          table: "messages",
          columns: ["body"],
          rows: [[{
            type: "text",
            value: "<script>alert(1)</script>",
            bytes: 25,
          }]],
          truncated: true,
        },
      },
      selectedCell: "room:archived",
      selectedTable: "messages",
      nodeFilter: null,
      cursorTrail: [],
      inventoryError: null,
      inspectionError: null,
    },
  );
  assert.match(explorerPage, /room%3Aarchived/);
  assert.match(explorerPage, /Read-only replicated snapshot · epoch 9/);
  assert.match(explorerPage, /CREATE TABLE messages/);
  assert.match(explorerPage, /messages<\/code> preview/);
  assert.match(explorerPage, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/);
  assert.doesNotMatch(explorerPage, /<script>alert/);
  assert.match(explorerPage, /← All cells/);
  assert.doesNotMatch(explorerPage, /room:general/);

  const inventoryPage = consolePage(
    user,
    fleet,
    "deploy-token",
    false,
    "cells",
    durableCells,
    2,
    {
      page: {
        cells: ["room:archived", "room:general"],
        cursor: null,
        nextCursor: "opaque+/cursor",
      },
      inspection: null,
      selectedCell: null,
      selectedTable: null,
      nodeFilter: null,
      cursorTrail: [],
      inventoryError: null,
      inspectionError: null,
    },
  );
  assert.match(inventoryPage, /2 cells shown · 1 active · 1 hibernated/);
  assert.ok(inventoryPage.indexOf("room:general") < inventoryPage.indexOf("room:archived"));
  assert.match(inventoryPage, /cursor=opaque%2B%2Fcursor&amp;back=/);
  assert.match(inventoryPage, /Next →/);

  const longId = `ChatRoom:${"a".repeat(64)}`;
  const compactIdPage = consolePage(
    user,
    fleet,
    "deploy-token",
    false,
    "cells",
    [{
      ...durableCells[1],
      id: longId,
    }],
  );
  assert.match(
    compactIdPage,
    /<code class="cell-id">ChatRoom:aaaaaaaaaaaa…aaaaaaaa<\/code>/,
  );
  assert.match(compactIdPage, new RegExp(`title="${longId}"`));

  const secondInventoryPage = consolePage(
    user,
    fleet,
    "deploy-token",
    false,
    "cells",
    [durableCells[1]],
    2,
    {
      page: {
        cells: ["room:archived"],
        cursor: "opaque+/cursor",
        nextCursor: null,
      },
      inspection: null,
      selectedCell: null,
      selectedTable: null,
      nodeFilter: null,
      cursorTrail: [null],
      inventoryError: null,
      inspectionError: null,
    },
  );
  assert.match(secondInventoryPage, /href="\/control\?view=cells">← Previous<\/a>/);
  assert.match(secondInventoryPage, /Page 2/);

  const nodeFilteredPage = consolePage(
    user,
    fleet,
    "deploy-token",
    false,
    "cells",
    activeCellSummaries(fleet.nodes, "node-session-1"),
    2,
    {
      page: null,
      inspection: null,
      selectedCell: null,
      selectedTable: null,
      nodeFilter: "node-session-1",
      cursorTrail: [],
      inventoryError: null,
      inspectionError: null,
    },
  );
  assert.match(nodeFilteredPage, /Showing cells on <strong>host-one<\/strong>/);
  assert.match(nodeFilteredPage, /href="\/control\?view=cells">All cells<\/a>/);
  assert.match(nodeFilteredPage, /1 cell · 1 active/);

  fleet.nodes[0].cellsTruncated = true;
  assert.equal(
    durableCellSummaries(fleet.nodes, ["room:archived"])[0].state,
    "unknown",
  );
  fleet.nodes[0].cellsTruncated = false;

  // A current node distinguishes a genuinely empty live selection from an
  // older build that cannot provide identities.
  const emptyCells = consolePage(user, fleet, "deploy-token", false, "cells");
  assert.match(emptyCells, /No active cells reported by the selected node/);
  assert.match(emptyCells, /filtered view covers resident cells/);
  fleet.nodes[0].cellsAvailable = false;
  const unavailableCells = consolePage(user, fleet, "deploy-token", false, "cells");
  assert.match(unavailableCells, /Active cell inventory is unavailable/);

  // Only the nodes view refreshes itself; the rest change on a click.
  assert.match(consolePage(user, fleet, "deploy-token", false, "nodes"), /<main data-live>/);
  assert.doesNotMatch(consolePage(user, fleet, "deploy-token", false, "cells"), /data-live/);

  const system = consolePage(user, fleet, "deploy-token", false, "system");
  assert.match(system, /s3:\/\/fleet-bucket/);
  assert.match(system, /This page can be unavailable without affecting serving/);
  assert.match(system, /1\.00 MiB/);
  assert.match(system, /12,345/);
  assert.match(system, /67,890/);
  assert.match(system, /Create read-only export/);
  assert.match(system, /seven-day read-only export/);
  assert.doesNotMatch(system, /secret|access key/i);

  fleet.storage.origin = "byo";
  fleet.storage.bucket = "customer-bucket";
  fleet.storage.endpoint = "https://objects.example.com";
  const byoSystem = consolePage(user, fleet, "deploy-token", false, "system");
  assert.match(byoSystem, /Customer-owned bucket \(BYO\)/);
  assert.match(byoSystem, /Credentials stay in the standard AWS credential chain/);
  assert.match(byoSystem, /Usage is measured and billed by your bucket provider/);
  assert.match(byoSystem, /CMCP cannot revoke, rotate, or\s+export them/);
  assert.doesNotMatch(byoSystem, /Create read-only export/);
  assert.match(byoSystem, /Bucket credentials are customer-owned/);
  assert.doesNotMatch(byoSystem, />Rotate</);

  assert.equal(consoleView("cells"), "cells");
  assert.equal(consoleView("system"), "system");
  assert.equal(consoleView("unknown"), "nodes");
  assert.equal(consoleView("overview"), "nodes");
});

Deno.test("read-only export page makes expiry and one-time acknowledgement explicit", () => {
  const page = managedStorageExportPage(user, {
    handoffId: "export_12345678",
    fleetId: "fleet_12345678",
    bucket: "cells-fleet-12345678",
    endpoint: "https://example.r2.cloudflarestorage.com",
    region: "auto",
    accessKeyId: "temporary-access",
    secretAccessKey: "temporary-secret",
    sessionToken: "temporary-session",
    expiresAt: Date.UTC(2026, 6, 31, 12),
  });
  assert.match(page, /<h1>Read-only storage export<\/h1>/);
  assert.match(page, /cannot write, delete, or change the fleet/);
  assert.match(page, /AWS_ACCESS_KEY_ID=&#039;temporary-access&#039;/);
  assert.match(page, /AWS_SECRET_ACCESS_KEY=&#039;temporary-secret&#039;/);
  assert.match(page, /AWS_SESSION_TOKEN=&#039;temporary-session&#039;/);
  assert.match(page, /AWS_DEFAULT_REGION=&#039;auto&#039;/);
  assert.match(page, /action="\/control\/storage\/export\/ack"/);
  assert.match(page, /After you acknowledge it, CMCP erases its staged copy/);
  assert.match(page, /soft provisioning suspension does not stop celld writers/i);
});

Deno.test("installation controls state the shared-credential blast radius", () => {
  const fleet: FleetSummary = {
    id: "fleet-1",
    name: "My fleet",
    apiTokenVersion: 1,
    storage: {
      origin: "managed_r2",
      status: "ready",
      bucket: "fleet-bucket",
      endpoint: "https://example.r2.cloudflarestorage.com",
    },
    usage: null,
    presenceAvailable: true,
    nodes: [{
      fleetId: "fleet-1",
      nodeSessionId: "node-session-1",
      installationId: "installation-1",
      environmentId: "environment-1",
      advertise: "127.0.0.1:8080",
      listen: "127.0.0.1:8080",
      version: "0.0.0",
      connectedAt: 1,
      updatedAt: 2,
      serving: true,
      ownedCells: 0,
      leaseActive: false,
      leaseActiveCells: 0,
      leaseActiveMs: 0,
      leaseClassAWrites: 0,
      leaseClassBReads: 0,
      leaseShadow: null,
      activity: {
        acquired: 0,
        proxied: 0,
        expiredOwnerLeases: 0,
        restored: 0,
        advancedEpochs: 0,
      },
    }],
    activity: [],
    environments: [{
      id: "environment-1",
      slug: "prod",
      instances: [{
        id: "installation-1",
        name: "Demo laptop",
        version: "0.0.0",
        platform: "darwin-arm64",
        connectedAt: 1,
        lastSeenAt: 2,
        credentialStatus: "active",
        credentialVersion: 3,
        credentialError: null,
        rotationStartedAt: null,
      }],
      deployments: [],
    }],
  };

  const active = consolePage(user, fleet, "deploy-token", false, "system");
  assert.match(active, /data-confirm-value="installation-1"/);
  assert.match(active, /Revocation affects every local process sharing this installation/);
  assert.match(active, /1 node session currently report connected/);
  assert.match(active, /Other installations in the fleet keep their own credentials/);
  assert.match(active, />active v3</);

  fleet.environments[0].instances[0].credentialStatus = "rotating";
  fleet.environments[0].instances[0].rotationStartedAt = 1;
  const rotating = consolePage(user, fleet, "deploy-token", false, "system");
  assert.match(rotating, /celld credentials refresh/);
  assert.match(rotating, /old credential\s+remains valid until/);
  assert.doesNotMatch(rotating, />Rotate</);

  // Revoking drops the installation from the table but not from the page: a
  // celld still running under that credential is why the bucket is failing.
  fleet.environments[0].instances[0].credentialStatus = "revoked";
  const revoked = consolePage(user, fleet, "deploy-token", false, "system");
  assert.doesNotMatch(revoked, />Revoke</);
  assert.match(revoked, /No enrolled installations/);
  assert.match(revoked, /1 revoked installation</);
  assert.match(revoked, /1 node session still connected and failing against the bucket/);

  // With nothing still running under it, the warning goes away.
  fleet.nodes = [];
  const quiet = consolePage(user, fleet, "deploy-token", false, "system");
  assert.match(quiet, /1 revoked installation</);
  assert.doesNotMatch(quiet, /still connected and failing/);
});
