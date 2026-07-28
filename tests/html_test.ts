import assert from "node:assert/strict";
import type { BrowserClaim, FleetSummary } from "../control-plane/activation.ts";
import type { SessionUser } from "../control-plane/auth.ts";
import {
  connectPage,
  consolePage,
  consoleView,
  docsPage,
  managedStorageExportPage,
  operatorPage,
} from "../control-plane/html.ts";
import type { OperatorSummary } from "../control-plane/operator.ts";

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
  assert.match(approved, /PROVISIONING/);
  assert.match(approved, /Keep celld running/);
  assert.doesNotMatch(approved, /This celld installation is enrolled/);

  const consumed = connectPage(user, claim("consumed"));
  assert.match(consumed, /CONNECTED/);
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
  assert.match(page, /R2 bucket/);
  assert.match(page, /provisioning/);
  assert.match(page, /Waiting for celld/);
  assert.match(page, /This does not mean the fleet is down/);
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
    environments: [{
      id: "environment-1",
      slug: "prod",
      instances: [],
      deployments: [],
    }],
  };
  const page = consolePage(user, fleet, "x".repeat(256));

  assert.match(page, /grid-template-columns: minmax\(0, 1fr\)/);
  assert.match(page, /\.stack \{[^}]*min-width: 0/);
  assert.match(page, /\.terminal\.block \{[^}]*width: 100%;[^}]*max-width: 100%/);
  assert.match(page, /\.terminal\.block code \{[^}]*width: max-content/);
  assert.equal(page.match(/class="copy-button"/g)?.length, 2);
  assert.match(page, /<script src="\/control\.js" defer><\/script>/);
  assert.match(page, /CLOUDFLARE_ACCOUNT_ID=&#039;environment-1&#039;/);
  assert.match(page, /CLOUDFLARE_API_BASE_URL=https:\/\/celld\.dev\/client\/v4/);
  assert.match(page, /npx wrangler@4 deploy/);
  assert.doesNotMatch(page, /\bCF_API_BASE_URL=/);
  assert.ok(
    page.includes(
      `CLOUDFLARE_API_TOKEN=&#039;${"x".repeat(256)}&#039;`,
    ),
  );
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
      connectedAt: 1,
      updatedAt: 2,
      serving: true,
      ownedCells: 1,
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

  const nodes = consolePage(user, fleet, "deploy-token", false, "nodes");
  assert.match(nodes, /Peer reachability needs a direct signed probe/);
  assert.match(nodes, /Reported active \(1 cells\); bucket authoritative/);
  assert.match(nodes, /Shadow agrees with bucket \(live\)/);
  assert.match(nodes, /never changes routing, ownership, renewal, or fencing/);
  assert.match(nodes, /lease A 2 \/ B 1/);
  assert.doesNotMatch(nodes, /Nodes \(planned\)/);

  const overview = consolePage(user, fleet, "deploy-token");
  assert.match(overview, /ACTIVITY · ADVISORY/);
  assert.match(overview, /Reported 2 proxied requests/);
  assert.match(overview, /They never grant ownership, advance an epoch, or trigger failover/);

  const storage = consolePage(user, fleet, "deploy-token", false, "storage");
  assert.match(storage, /s3:\/\/fleet-bucket/);
  assert.match(storage, /CMCP provisioning and this page can be unavailable/);
  assert.match(storage, /1\.00 MiB/);
  assert.match(storage, /12,345/);
  assert.match(storage, /67,890/);
  assert.match(storage, /Private beta · no public allowance/);
  assert.match(storage, /Create read-only export/);
  assert.match(storage, /seven-day read-only export/);
  assert.match(storage, /Live bring-your-own-bucket migration is\s+still planned/);
  assert.doesNotMatch(storage, /secret|access key/i);

  fleet.storage.origin = "byo";
  fleet.storage.bucket = "customer-bucket";
  fleet.storage.endpoint = "https://objects.example.com";
  const byoStorage = consolePage(user, fleet, "deploy-token", false, "storage");
  assert.match(byoStorage, /Customer-owned \(BYO\)/);
  assert.match(byoStorage, /Credentials stay in the standard AWS credential chain/);
  assert.match(byoStorage, /Usage is measured and billed by your bucket provider/);
  assert.match(byoStorage, /You own the bucket and its provider credentials/);
  assert.doesNotMatch(byoStorage, /Private beta · no public allowance/);
  assert.doesNotMatch(byoStorage, /Create read-only export/);

  const byoInstallations = consolePage(
    user,
    fleet,
    "deploy-token",
    false,
    "installations",
  );
  assert.match(byoInstallations, /Bucket credentials are customer-owned/);
  assert.doesNotMatch(byoInstallations, />Rotate credential</);

  assert.equal(consoleView("installations"), "installations");
  assert.equal(consoleView("unknown"), "overview");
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
  assert.match(page, /STORAGE · READ-ONLY EXPORT/);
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

  const active = consolePage(user, fleet, "deploy-token", false, "installations");
  assert.match(active, /Type <code>installation-1<\/code> to rotate/);
  assert.match(active, /Revocation affects every local process sharing this installation/);
  assert.match(active, /1 node session currently report connected/);
  assert.match(active, /Other installations in the fleet keep their own credentials/);
  assert.match(active, /Version<\/dt><dd>3/);

  fleet.environments[0].instances[0].credentialStatus = "rotating";
  fleet.environments[0].instances[0].rotationStartedAt = 1;
  const rotating = consolePage(user, fleet, "deploy-token", false, "installations");
  assert.match(rotating, /celld credentials refresh/);
  assert.match(rotating, /old credential remains valid until/);
  assert.doesNotMatch(rotating, />Rotate credential</);

  fleet.environments[0].instances[0].credentialStatus = "revoked";
  const revoked = consolePage(user, fleet, "deploy-token", false, "installations");
  assert.match(revoked, /This installation is revoked/);
  assert.doesNotMatch(revoked, /Revoke installation<\/summary>/);
});

Deno.test("operator page labels delayed observations and acknowledgement boundaries", () => {
  const summary: OperatorSummary = {
    betaLimit: 25,
    admissions: 2,
    fleets: 2,
    buckets: 1,
    readyBuckets: 1,
    suspendedBuckets: 0,
    failedProvisioning: 1,
    activeCredentials: 2,
    openAlerts: 1,
    pendingLazyShadowEvents: 1,
    lazyShadowGaps: 1,
    latestWindowStart: Date.UTC(2026, 6, 24),
    classAOperations: 12_345,
    classBOperations: 67_890,
    unclassifiedOperations: 3,
    storedBytes: 1_048_576,
    marginalCostEstimateUsd: 0.03,
    alertPolicy: {
      classAPerHour: 10_000,
      classBPerHour: 100_000,
      storedBytes: 1_000_000_000,
    },
    alerts: [{
      id: `alert_" onfocus="bad`,
      fleetId: "fleet-1",
      fleetName: "<script>First fleet</script>",
      kind: "class_a_hourly",
      observedValue: 12_345,
      threshold: 10_000,
      firstObservedAt: Date.UTC(2026, 6, 24),
      lastObservedAt: Date.UTC(2026, 6, 24),
    }],
    fleetControls: [{
      id: `fleet_" onfocus="bad`,
      name: "<script>First fleet</script>",
      storageOrigin: "managed_r2",
      storageStatus: "ready",
      suspensionReason: null,
      storagePolicyVersion: 0,
      activeCredentials: 1,
      provisioningInProgress: false,
      rotationInProgress: false,
      containmentStatus: "none",
      containmentId: null,
      containmentCredentialCount: 0,
      containmentRevokedCount: 0,
      containmentFailedCount: 0,
      exportAcknowledged: false,
    }],
    containmentTargets: [],
    lazyShadowEvents: [{
      fleetId: "fleet-1",
      fleetName: "<script>First fleet</script>",
      nodeSessionId: `node_" onfocus="bad`,
      sequence: 7,
      observedAt: Date.UTC(2026, 6, 24),
      snapshotJson: `{"mode":"shadow","unsafe":"<script>"}`,
      expectedJson: `{"shadow_release":true,"authority_action":"hold"}`,
    }],
    lazyShadowGapDetails: [{
      fleetId: "fleet-1",
      fleetName: "<script>First fleet</script>",
      nodeSessionId: `node_" onfocus="bad`,
      droppedCount: 2,
      firstObservedAt: Date.UTC(2026, 6, 24),
      lastObservedAt: Date.UTC(2026, 6, 24),
    }],
    productFunnel: [
      {
        stage: "managed_start",
        subjectKind: "installation",
        subjects: 4,
        firstOccurredAt: Date.UTC(2026, 6, 23),
        latestOccurredAt: Date.UTC(2026, 6, 24),
      },
      {
        stage: "enrollment",
        subjectKind: "installation",
        subjects: 3,
        firstOccurredAt: Date.UTC(2026, 6, 23),
        latestOccurredAt: Date.UTC(2026, 6, 24),
      },
      {
        stage: "second_local_node",
        subjectKind: "fleet",
        subjects: 2,
        firstOccurredAt: Date.UTC(2026, 6, 24),
        latestOccurredAt: Date.UTC(2026, 6, 24),
      },
      {
        stage: "first_deploy",
        subjectKind: "fleet",
        subjects: 1,
        firstOccurredAt: Date.UTC(2026, 6, 24),
        latestOccurredAt: Date.UTC(2026, 6, 24),
      },
      {
        stage: "first_durable_cell",
        subjectKind: "fleet",
        subjects: 1,
        firstOccurredAt: Date.UTC(2026, 6, 24),
        latestOccurredAt: Date.UTC(2026, 6, 24),
      },
      {
        stage: "allowance_pressure",
        subjectKind: "fleet",
        subjects: 0,
        firstOccurredAt: null,
        latestOccurredAt: null,
      },
      {
        stage: "paid",
        subjectKind: "fleet",
        subjects: 0,
        firstOccurredAt: null,
        latestOccurredAt: null,
      },
    ],
  };

  const page = operatorPage(user, summary);
  assert.match(page, /2 \/ 25/);
  assert.match(page, /12,345/);
  assert.match(page, /67,890/);
  assert.match(page, /1\.00 MiB/);
  assert.match(page, /not an invoice/);
  assert.match(page, /Class A 10,000\/hour/);
  assert.match(page, /reviewed manually during the private beta/);
  assert.match(page, /acknowledgement is the only operator action/);
  assert.match(page, /does not change credentials, bucket access, or serving/);
  assert.match(page, /PRODUCT FUNNEL · ADVISORY/);
  assert.match(page, /Managed start \(install proxy\)/);
  assert.match(page, /installation subjects/);
  assert.match(page, /Paid/);
  assert.match(page, /not observed/);
  assert.match(page, /LAZY LEASES · SHADOW TRIAGE/);
  assert.match(page, /Link committed corpus case/);
  assert.match(page, /cannot count toward the bounded soak/);
  assert.match(page, /&lt;script&gt;/);
  assert.match(page, /Existing credentials, bucket reads and writes/);
  assert.match(page, /Soft-suspend provisioning/);
  assert.match(page, /&lt;script&gt;First fleet&lt;\/script&gt;/);
  assert.match(page, /value="alert_&quot; onfocus=&quot;bad"/);
  assert.match(page, /value="fleet_&quot; onfocus=&quot;bad"/);
  assert.doesNotMatch(page, /value="alert_" onfocus=/);
  assert.doesNotMatch(page, /value="fleet_" onfocus=/);
  assert.doesNotMatch(page, /access-key-value|secret-value/);

  summary.fleetControls[0] = {
    ...summary.fleetControls[0],
    id: "fleet-containment",
    storageStatus: "suspended",
    suspensionReason: "provider_incident",
    activeCredentials: 2,
  };
  const containmentPage = operatorPage(user, summary);
  assert.match(containmentPage, /Hard containment permanently revokes all 2/);
  assert.match(containmentPage, /Nodes may lose bucket access and self-fence/);
  assert.match(containmentPage, /This does not alter ownership or fencing records/);
  assert.match(containmentPage, /No acknowledged export exists/);
  assert.match(containmentPage, /Revoke every provider credential/);
  assert.doesNotMatch(containmentPage, /value="acknowledged_export"/);

  summary.fleetControls[0] = {
    ...summary.fleetControls[0],
    containmentStatus: "in_progress",
    containmentId: "contain-operation",
    containmentCredentialCount: 2,
    containmentRevokedCount: 1,
    containmentFailedCount: 1,
  };
  summary.containmentTargets = [{
    fleetId: "fleet-containment",
    installationId: "installation-one",
    credentialKind: "active",
    status: "failed",
    attempts: 1,
    error: "<script>provider failure</script>",
  }];
  const retryPage = operatorPage(user, summary);
  assert.match(retryPage, /Hard containment 1\/2 revoked; 1 failed/);
  assert.match(retryPage, /Retry unfinished revocations/);
  assert.match(retryPage, /&lt;script&gt;provider failure&lt;\/script&gt;/);
  assert.doesNotMatch(retryPage, /<script>provider failure<\/script>/);
});
