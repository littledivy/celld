// Local UI preview server. Renders every control-plane page against fixture
// data so the HTML/CSS can be reviewed without Cloudflare or a database.
//
//   deno task preview
//
// It never touches D1, R2, or any real credential.

import type { BrowserClaim, FleetSummary } from "./activation.ts";
import type { SessionUser } from "./auth.ts";
import type { ManagedStorageExportCredential } from "./storage_export.ts";
import type { CellSummary } from "./html.ts";
import {
  connectPage,
  consolePage,
  consoleView,
  docsPage,
  managedStorageExportPage,
} from "./html.ts";

const HOUR = 3_600_000;
const NOW = Date.UTC(2026, 6, 27, 17, 4);

const user: SessionUser = {
  id: "usr_9f2c",
  email: "ry@deno.com",
  name: "Ryan Dahl",
  pictureUrl: null,
  expiresAt: NOW + 24 * HOUR,
};

const fleet: FleetSummary = {
  id: "flt_8ac41d2e6b90",
  name: "deno-labs",
  apiTokenVersion: 3,
  storage: {
    origin: "managed_r2",
    status: "ready",
    bucket: "cells-flt-8ac41d2e6b90",
    endpoint: "https://a1b2c3.r2.cloudflarestorage.com",
  },
  usage: {
    periodStart: NOW - 30 * 24 * HOUR,
    periodEnd: NOW,
    latestObservedAt: NOW - 2 * HOUR,
    classAOperations: 148_204,
    classBOperations: 2_931_774,
    freeOperations: 1_000_000,
    unclassifiedOperations: 12,
    payloadBytes: 7_314_882_560,
    metadataBytes: 41_223_104,
    objectCount: 38_211,
    uploadCount: 9_140,
  },
  presenceAvailable: true,
  nodes: [
    {
      fleetId: "flt_8ac41d2e6b90",
      nodeSessionId: "nsx_4d81f0",
      installationId: "ins_a7719c",
      environmentId: "env_prod_31f0",
      advertise: "10.4.1.22:8000",
      listen: "0.0.0.0:8000",
      version: "0.0.4",
      hostname: "gru-1",
      os: "linux",
      arch: "x86_64",
      connectedAt: NOW - 51 * HOUR,
      updatedAt: NOW - 40_000,
      serving: true,
      ownedCells: 214,
      leaseActive: true,
      leaseActiveCells: 214,
      leaseActiveMs: 51 * HOUR,
      leaseClassAWrites: 8_412,
      leaseClassBReads: 190_337,
      leaseShadow: {
        bucketStatus: "live",
        bucketNodeSessionId: "nsx_4d81f0",
        bucketAdvertise: "10.4.1.22:8000",
        bucketExpiresAt: NOW + 22_000,
        checkedAt: NOW - 9_000,
        agreement: "agree",
        reason: "active_matches_live_bucket",
      },
      activity: {
        acquired: 214,
        proxied: 88_401,
        expiredOwnerLeases: 3,
        restored: 11,
        advancedEpochs: 2,
      },
    },
    {
      fleetId: "flt_8ac41d2e6b90",
      nodeSessionId: "nsx_b0e93a",
      installationId: "ins_c2205e",
      environmentId: "env_prod_31f0",
      advertise: "10.4.1.23:8000",
      listen: "0.0.0.0:8000",
      version: "0.0.4",
      hostname: "gru-2",
      os: "linux",
      arch: "x86_64",
      connectedAt: NOW - 6 * HOUR,
      updatedAt: NOW - 120_000,
      serving: true,
      ownedCells: 0,
      leaseActive: false,
      leaseActiveCells: 0,
      leaseActiveMs: 0,
      leaseClassAWrites: 0,
      leaseClassBReads: 4_112,
      leaseShadow: {
        bucketStatus: "live",
        bucketNodeSessionId: "nsx_4d81f0",
        bucketAdvertise: "10.4.1.22:8000",
        bucketExpiresAt: NOW + 22_000,
        checkedAt: NOW - 9_000,
        agreement: "disagree",
        reason: "presence_inactive_bucket_live",
      },
      activity: {
        acquired: 0,
        proxied: 5_002,
        expiredOwnerLeases: 0,
        restored: 0,
        advancedEpochs: 0,
      },
    },
    {
      fleetId: "flt_8ac41d2e6b90",
      nodeSessionId: "nsx_77c104",
      installationId: "ins_e91b34",
      environmentId: "env_staging_9c22",
      advertise: "10.9.0.7:8000",
      listen: "0.0.0.0:8000",
      version: "0.0.3",
      hostname: "laptop",
      os: "macos",
      arch: "aarch64",
      connectedAt: NOW - 2 * HOUR,
      updatedAt: NOW - 300_000,
      serving: false,
      ownedCells: 4,
      leaseActive: true,
      leaseActiveCells: 4,
      leaseActiveMs: 2 * HOUR,
      leaseClassAWrites: 61,
      leaseClassBReads: 903,
      leaseShadow: null,
      activity: {
        acquired: 4,
        proxied: 27,
        expiredOwnerLeases: 0,
        restored: 1,
        advancedEpochs: 0,
      },
    },
  ],
  activity: [
    {
      nodeSessionId: "nsx_4d81f0",
      installationId: "ins_a7719c",
      environmentId: "env_prod_31f0",
      kind: "acquire",
      count: 214,
      observedAt: NOW - 49 * HOUR,
    },
    {
      nodeSessionId: "nsx_4d81f0",
      installationId: "ins_a7719c",
      environmentId: "env_prod_31f0",
      kind: "proxy",
      count: 88_401,
      observedAt: NOW - 20 * HOUR,
    },
    {
      nodeSessionId: "nsx_b0e93a",
      installationId: "ins_c2205e",
      environmentId: "env_prod_31f0",
      kind: "presence_disagreement",
      count: 1,
      observedAt: NOW - 3 * HOUR,
    },
    {
      nodeSessionId: "nsx_77c104",
      installationId: "ins_e91b34",
      environmentId: "env_staging_9c22",
      kind: "restore",
      count: 1,
      observedAt: NOW - 90 * 60_000,
    },
    {
      nodeSessionId: "nsx_4d81f0",
      installationId: "ins_a7719c",
      environmentId: "env_prod_31f0",
      kind: "epoch",
      count: 2,
      observedAt: NOW - 25 * 60_000,
    },
  ],
  environments: [
    {
      id: "env_prod_31f0",
      slug: "prod",
      instances: [
        {
          id: "ins_a7719c",
          name: "gru-1",
          version: "0.0.4",
          platform: "linux-x86_64",
          connectedAt: NOW - 14 * 24 * HOUR,
          lastSeenAt: NOW - 40_000,
          credentialStatus: "active",
          credentialVersion: 2,
          credentialError: null,
          rotationStartedAt: null,
        },
        {
          id: "ins_c2205e",
          name: "gru-2",
          version: "0.0.4",
          platform: "linux-x86_64",
          connectedAt: NOW - 9 * 24 * HOUR,
          lastSeenAt: NOW - 120_000,
          credentialStatus: "rotating",
          credentialVersion: 3,
          credentialError: null,
          rotationStartedAt: NOW - 40 * 60_000,
        },
      ],
      deployments: [
        {
          id: "dep_31",
          scriptName: "team-chat",
          version: "b4c1f0e",
          status: "deployed",
          createdAt: NOW - 4 * HOUR,
          completedAt: NOW - 4 * HOUR + 9_000,
          error: null,
        },
        {
          id: "dep_30",
          scriptName: "team-chat",
          version: "9ad00c2",
          status: "failed",
          createdAt: NOW - 26 * HOUR,
          completedAt: NOW - 26 * HOUR + 4_000,
          error: "asset upload rejected: node gru-2 runs celld 0.0.2 without assets support",
        },
        {
          id: "dep_29",
          scriptName: "team-chat",
          version: "5501ab8",
          status: "applying",
          createdAt: NOW - 27 * HOUR,
          completedAt: null,
          error: null,
        },
      ],
    },
    {
      id: "env_staging_9c22",
      slug: "staging",
      instances: [
        {
          id: "ins_e91b34",
          name: "laptop",
          version: "0.0.3",
          platform: "darwin-aarch64",
          connectedAt: NOW - 2 * 24 * HOUR,
          lastSeenAt: NOW - 300_000,
          credentialStatus: "active",
          credentialVersion: 1,
          credentialError: "provider rejected rotation: operation timed out",
          rotationStartedAt: null,
        },
      ],
      deployments: [],
    },
  ],
};

const emptyFleet: FleetSummary = {
  ...fleet,
  id: "flt_0000empty",
  name: "new-fleet",
  storage: { origin: "managed_r2", status: "provisioning", bucket: null, endpoint: null },
  usage: null,
  nodes: [],
  activity: [],
  environments: [{ id: "env_prod_0000", slug: "prod", instances: [], deployments: [] }],
};

const byoFleet: FleetSummary = {
  ...fleet,
  storage: {
    origin: "byo",
    status: "ready",
    bucket: "acme-cells",
    endpoint: "https://s3.us-west-2.amazonaws.com",
  },
  usage: null,
};

const claim: BrowserClaim = {
  browserCode: "Zx3k9QmTvB2hRp71",
  instanceId: "ins_e91b34",
  instanceName: "laptop",
  requestedEnvironment: "prod",
  version: "0.0.4",
  platform: "darwin-aarch64",
  storageOrigin: "managed_r2",
  bucket: null,
  endpoint: null,
  region: null,
  status: "pending",
  expiresAt: NOW + 9 * 60_000,
};

const exportCredential: ManagedStorageExportCredential = {
  handoffId: "exp_5512aa",
  fleetId: fleet.id,
  bucket: "cells-flt-8ac41d2e6b90",
  endpoint: "https://a1b2c3.r2.cloudflarestorage.com",
  region: "auto",
  accessKeyId: "AKIAEXAMPLEPREVIEW00",
  secretAccessKey: "s3cr3t-preview-key-not-real-0000000000",
  sessionToken: "preview-session-token-not-real",
  expiresAt: NOW + 7 * 24 * HOUR,
};

const cells: CellSummary[] = [
  {
    id: "room:general",
    state: "active",
    nodeSessionId: "nsx_4d81f0",
    epoch: 12,
    bytes: 4_182_016,
    tables: 3,
    lastWriteAt: NOW - 90_000,
  },
  {
    id: "room:design",
    state: "active",
    nodeSessionId: "nsx_4d81f0",
    epoch: 12,
    bytes: 918_272,
    tables: 3,
    lastWriteAt: NOW - 22 * 60_000,
  },
  {
    id: "room:incident-4412",
    state: "active",
    nodeSessionId: "nsx_77c104",
    epoch: 3,
    bytes: 62_464,
    tables: 3,
    lastWriteAt: NOW - 2 * HOUR,
  },
  {
    id: "user:9f2c/session",
    state: "hibernated",
    nodeSessionId: null,
    epoch: 8,
    bytes: 24_576,
    tables: 2,
    lastWriteAt: NOW - 9 * 24 * HOUR,
  },
  {
    id: "room:launch-2025",
    state: "hibernated",
    nodeSessionId: null,
    epoch: 41,
    bytes: 11_403_264,
    tables: 5,
    lastWriteAt: NOW - 63 * 24 * HOUR,
  },
];

interface Sample {
  path: string;
  label: string;
  render(url: URL): string;
}

const SAMPLES: Sample[] = [
  { path: "/docs", label: "Quickstart / docs", render: () => docsPage() },
  {
    path: "/control",
    label: "Console — fleet (use ?view= to switch)",
    render: (url) =>
      consolePage(
        user,
        fleet,
        "cft_preview_deploy_token",
        false,
        consoleView(url.searchParams.get("view")),
        cells,
        NOW,
      ),
  },
  {
    path: "/control/cells-empty",
    label: "Console — Cells with no inventory yet",
    render: () => consolePage(user, fleet, "cft_preview_deploy_token", false, "cells", []),
  },
  {
    path: "/control/signed-out",
    label: "Console — signed out",
    render: () => consolePage(null),
  },
  {
    path: "/control/onboarding",
    label: "Console — onboarding (no fleet)",
    render: () => consolePage(user, null, null, false),
  },
  {
    path: "/control/empty",
    label: "Console — fleet with nothing in it",
    render: (url) =>
      consolePage(
        user,
        emptyFleet,
        "cft_preview_deploy_token",
        true,
        consoleView(url.searchParams.get("view")),
        [],
        NOW,
      ),
  },
  {
    path: "/control/byo",
    label: "Console — BYO bucket fleet",
    render: (url) =>
      consolePage(
        user,
        byoFleet,
        "cft_preview_deploy_token",
        false,
        consoleView(url.searchParams.get("view")),
        cells,
        NOW,
      ),
  },
  {
    path: "/connect",
    label: "Connect — pending",
    render: () => connectPage(user, claim),
  },
  {
    path: "/connect/anonymous",
    label: "Connect — signed out",
    render: () => connectPage(null, claim),
  },
  {
    path: "/connect/approved",
    label: "Connect — provisioning",
    render: () => connectPage(user, { ...claim, status: "approved" }),
  },
  {
    path: "/connect/consumed",
    label: "Connect — connected",
    render: () => connectPage(user, { ...claim, status: "consumed" }),
  },
  {
    path: "/connect/expired",
    label: "Connect — expired",
    render: () => connectPage(user, { ...claim, expiresAt: NOW - HOUR }),
  },
  {
    path: "/connect/missing",
    label: "Connect — not found",
    render: () => connectPage(user, null),
  },
  {
    path: "/control/storage/export",
    label: "Storage export handoff",
    render: () => managedStorageExportPage(user, exportCredential),
  },
];

const VIEWS = ["nodes", "cells", "deploy", "system"];

function index(): string {
  const links = SAMPLES.map((sample) => {
    const views = sample.path.startsWith("/control") && sample.render.length
      ? ` <span class="views">${
        VIEWS.map((view) => `<a href="${sample.path}?view=${view}">${view}</a>`).join(" ")
      }</span>`
      : "";
    return `<li><a href="${sample.path}">${sample.label}</a>${views}</li>`;
  }).join("");
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<title>control-plane UI preview</title>
<style>
  body { margin: 0 auto; padding: 48px 24px; max-width: 46rem;
    font: 15px/1.7 ui-sans-serif, system-ui, sans-serif; }
  h1 { font-size: 17px; }
  ul { padding: 0; list-style: none; }
  li { padding: 6px 0; border-bottom: 1px solid #e5e5e5; }
  .views { float: right; font-size: 13px; }
  .views a { margin-left: 10px; color: #777; }
</style></head>
<body><h1>control-plane UI preview · fixture data</h1><ul>${links}</ul></body></html>`;
}

const HTML = { "content-type": "text/html; charset=utf-8" };

Deno.serve({ port: 8787 }, async (request) => {
  const url = new URL(request.url);
  if (url.pathname === "/control.js") {
    const body = await Deno.readTextFile(new URL("../landing/public/control.js", import.meta.url));
    return new Response(body, { headers: { "content-type": "text/javascript" } });
  }
  const sample = SAMPLES.find((candidate) => candidate.path === url.pathname);
  if (sample) return new Response(sample.render(url), { headers: HTML });
  return new Response(index(), { headers: HTML, status: url.pathname === "/" ? 200 : 404 });
});
