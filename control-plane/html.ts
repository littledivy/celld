import { type BrowserClaim, browserClaimPath, type FleetSummary } from "./activation.ts";
import type { SessionUser } from "./auth.ts";
import type { OperatorSummary } from "./operator.ts";
import type { ManagedStorageExportCredential } from "./storage_export.ts";

export type ConsoleView =
  | "overview"
  | "nodes"
  | "deployments"
  | "storage"
  | "installations";

export function consoleView(value: string | null): ConsoleView {
  return value === "nodes" ||
      value === "deployments" ||
      value === "storage" ||
      value === "installations"
    ? value
    : "overview";
}

export function docsPage(): string {
  return shell(
    "Quickstart · Cells",
    null,
    `<div class="stack">
      <section>
        <p class="eyebrow">PRIVATE PREVIEW · QUICKSTART</p>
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
            have that command, copy the same exports from the Deployments section of
            <a href="/control">the control panel</a>.</span></li>
          <li><strong>Deploy</strong><span>From a Worker project, export those values and run
            <code>npx wrangler@4 deploy</code>.</span></li>
        </ol>
        <div class="terminal command-lines">
          <div><span></span><span></span><span></span></div>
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
        <p class="eyebrow">VITE CHAT STARTER</p>
        <h2>Start with a normal Vite asset deployment</h2>
        <p class="lede">This starter is a real Vite client plus a Durable Object WebSocket room.
          Vite writes its ordinary multi-file build to <code>dist</code>; Wrangler deploys that
          directory with the Worker, and <code>/api/*</code> runs the Durable Object API first.</p>
        <div class="terminal command-lines">
          <div><span></span><span></span><span></span></div>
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
        <p class="eyebrow">VITE STATUS</p>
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
        <p class="eyebrow">EXE.DEV</p>
        <h2>Run a single preview node on the public app port</h2>
        <div class="terminal command-lines">
          <div><span></span><span></span><span></span></div>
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
        <p class="eyebrow">SOURCE STATUS</p>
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
  view: ConsoleView = "overview",
): string {
  if (!user) {
    return shell(
      "Managed Control Plane",
      null,
      `<section class="hero-card">
        <p class="eyebrow">MANAGED CONTROL PLANE</p>
        <h1>Your Durable Objects.<br>Your machines.</h1>
        <p class="lede">Sign in to connect and operate your fleet. The managed control plane stays off the serving path.</p>
        <a class="button" href="/auth/google?return_to=%2Fcontrol">Continue with Google</a>
      </section>`,
    );
  }

  const content = fleet ? fleetView(fleet, deployToken!, connected, view) : onboarding(connected);
  return shell("Managed Control Plane", user, content);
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
        <p class="eyebrow">STORAGE · READ-ONLY EXPORT</p>
        <h1>Save this now.</h1>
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

export function operatorPage(user: SessionUser, summary: OperatorSummary): string {
  const alerts = summary.alerts.length
    ? summary.alerts.map((alert) => `
      <div class="installation-card">
        <div>
          <strong>${escapeHtml(alert.fleetName)}</strong>
          <small>${escapeHtml(alert.kind)} · ${
      escapeHtml(formatCount(alert.observedValue))
    } observed / ${escapeHtml(formatCount(alert.threshold))} threshold</small>
          <time>${escapeHtml(formatDate(alert.lastObservedAt))}</time>
        </div>
        <form method="post" action="/control/operator/alerts/ack">
          <input type="hidden" name="alert_id" value="${escapeAttribute(alert.id)}">
          <button type="submit">Acknowledge</button>
        </form>
      </div>`).join("")
    : `<p class="empty">No open managed-storage alerts.</p>`;
  const lazyShadowEvents = summary.lazyShadowEvents.length
    ? summary.lazyShadowEvents.map((event) => `
      <div class="installation-card">
        <div>
          <strong>${escapeHtml(event.fleetName)}</strong>
          <small><code>${escapeHtml(event.nodeSessionId)}</code> · sequence ${
      escapeHtml(String(event.sequence))
    }</small>
          <small>snapshot <code>${escapeHtml(event.snapshotJson)}</code></small>
          <small>expected <code>${escapeHtml(event.expectedJson)}</code></small>
          <time>${escapeHtml(formatDate(event.observedAt))}</time>
        </div>
        <form method="post" action="/control/operator/lazy-shadow/corpus">
          <input type="hidden" name="fleet_id" value="${escapeAttribute(event.fleetId)}">
          <input type="hidden" name="node_session_id"
            value="${escapeAttribute(event.nodeSessionId)}">
          <input type="hidden" name="sequence" value="${escapeAttribute(String(event.sequence))}">
          <label>Corpus case already committed
            <input name="corpus_case" required maxlength="120" autocomplete="off"
              aria-label="Committed lazy-lease simulator corpus case">
          </label>
          <button type="submit">Link committed corpus case</button>
        </form>
      </div>`).join("")
    : `<p class="empty">No untriaged lazy-lease shadow observations.</p>`;
  const lazyShadowGaps = summary.lazyShadowGapDetails.length
    ? summary.lazyShadowGapDetails.map((gap) => `
      <div class="installation-card danger-zone">
        <div>
          <strong>${escapeHtml(gap.fleetName)}</strong>
          <small><code>${escapeHtml(gap.nodeSessionId)}</code> · ${
      escapeHtml(formatCount(gap.droppedCount))
    } replay-buffer eviction(s)</small>
          <time>${escapeHtml(formatDate(gap.lastObservedAt))}</time>
        </div>
        <p class="hint">This node session cannot count toward the bounded soak. Investigate it and
          restart the soak with a fresh session; do not infer missing decisions.</p>
        <form method="post" action="/control/operator/lazy-shadow/gap">
          <input type="hidden" name="fleet_id" value="${escapeAttribute(gap.fleetId)}">
          <input type="hidden" name="node_session_id"
            value="${escapeAttribute(gap.nodeSessionId)}">
          <label>Fresh replacement node session
            <input name="replacement_node_session_id" required maxlength="100"
              autocomplete="off">
          </label>
          <label>Type <code>${escapeHtml(gap.nodeSessionId)}</code> to invalidate this session
            <input name="confirmation" required autocomplete="off">
          </label>
          <button type="submit">Record restarted soak session</button>
        </form>
      </div>`).join("")
    : "";
  const fleetControls = summary.fleetControls.map((fleet) => {
    if (fleet.storageOrigin === "byo") {
      return `<div class="installation-card">
        <div><strong>${escapeHtml(fleet.name)}</strong>
          <small>BYO bucket · customer-controlled storage policy and credentials</small></div>
        <p class="hint">CMCP managed-storage suspension, containment, export, and provider
          credential controls do not apply.</p>
      </div>`;
    }
    const busy = fleet.provisioningInProgress || fleet.rotationInProgress;
    const status = fleet.storageStatus === "suspended"
      ? `soft-suspended · ${fleet.suspensionReason ?? "reason unavailable"}`
      : fleet.storageStatus;
    const targets = summary.containmentTargets.filter((target) => target.fleetId === fleet.id);
    const targetProgress = targets.length
      ? `<div class="stack compact">${
        targets.map((target) =>
          `<p class="hint"><code>${escapeHtml(target.installationId)}</code> · ${
            escapeHtml(target.credentialKind)
          } · ${escapeHtml(target.status)} · ${escapeHtml(String(target.attempts))} attempt(s)${
            target.error ? ` · ${escapeHtml(target.error)}` : ""
          }</p>`
        ).join("")
      }</div>`
      : "";
    let action = `<p class="hint">No policy action is available in this storage state.</p>`;
    if (
      fleet.storageStatus === "suspended" &&
      fleet.containmentStatus === "none" &&
      !busy
    ) {
      const exportOptions = fleet.exportAcknowledged
        ? `<option value="acknowledged_export">Acknowledged read-only export</option>
           <option value="immediate_security_override">Immediate security override</option>`
        : `<option value="immediate_security_override">Immediate security override</option>`;
      const containment = fleet.activeCredentials > 0
        ? `<form method="post" action="/control/operator/fleets/contain"
            class="credential-action danger-zone">
          <input type="hidden" name="fleet_id" value="${escapeAttribute(fleet.id)}">
          <p class="hint"><strong>Hard containment permanently revokes all ${
          escapeHtml(formatCount(fleet.activeCredentials))
        } displayed provider credentials.</strong> Nodes may lose bucket access and self-fence.
            This does not alter ownership or fencing records.</p>
          ${
          fleet.exportAcknowledged
            ? ""
            : `<p class="hint">No acknowledged export exists. Only an immediate confirmed
              security incident may override the recovery handoff.</p>`
        }
          <label>Reason
            <select name="reason" required>
              <option value="confirmed_credential_compromise">Confirmed credential compromise</option>
              <option value="provider_security_incident">Provider security incident</option>
              <option value="approved_billing_containment">Approved billing containment</option>
            </select>
          </label>
          <label>Recovery disposition
            <select name="export_disposition" required>${exportOptions}</select>
          </label>
          <label>Type <code>${escapeHtml(fleet.id)}</code></label>
          <input name="confirmation" required autocomplete="off"
            aria-label="Fleet ID confirmation for hard containment">
          <label>Type the displayed credential count <code>${
          escapeHtml(String(fleet.activeCredentials))
        }</code></label>
          <div class="action-row">
            <input name="credential_count" required inputmode="numeric" autocomplete="off"
              aria-label="Credential count confirmation for hard containment">
            <button type="submit">Revoke every provider credential</button>
          </div>
        </form>`
        : `<p class="hint">No live provider credential is available to contain.</p>`;
      action =
        `<form method="post" action="/control/operator/fleets/resume" class="credential-action">
        <input type="hidden" name="fleet_id" value="${escapeAttribute(fleet.id)}">
        <label>Type <code>${escapeHtml(fleet.id)}</code> to resume managed provisioning</label>
        <div class="action-row">
          <input name="confirmation" required autocomplete="off"
            aria-label="Fleet ID confirmation for resume">
          <button type="submit">Resume provisioning</button>
        </div>
      </form>
      ${containment}`;
    } else if (fleet.containmentStatus === "in_progress") {
      action = `<div class="credential-action danger-zone">
          <p class="hint"><strong>Hard containment ${
        escapeHtml(`${fleet.containmentRevokedCount}/${fleet.containmentCredentialCount}`)
      } revoked; ${escapeHtml(String(fleet.containmentFailedCount))} failed.</strong>
            Successful results are never repeated. Failed or stale in-flight targets retain
            their provider operation ID for retry.</p>
          ${targetProgress}
          <form method="post" action="/control/operator/fleets/contain/retry">
            <input type="hidden" name="fleet_id" value="${escapeAttribute(fleet.id)}">
            <label>Type <code>${escapeHtml(fleet.id)}</code> to retry unfinished targets</label>
            <input name="confirmation" required autocomplete="off"
              aria-label="Fleet ID confirmation for containment retry">
            <label>Type the original credential count <code>${
        escapeHtml(String(fleet.containmentCredentialCount))
      }</code></label>
            <div class="action-row">
              <input name="credential_count" required inputmode="numeric" autocomplete="off"
                aria-label="Credential count confirmation for containment retry">
              <button type="submit">Retry unfinished revocations</button>
            </div>
          </form>
        </div>`;
    } else if (fleet.containmentStatus === "contained") {
      action = `<div class="credential-action danger-zone">
          <p class="hint"><strong>Hard containment complete.</strong> ${
        escapeHtml(String(fleet.containmentRevokedCount))
      } provider credential(s) were revoked. Managed provisioning cannot be resumed without a
          separately audited recovery workflow.</p>
          ${targetProgress}
        </div>`;
    } else if (fleet.storageStatus === "ready" && !busy) {
      action =
        `<form method="post" action="/control/operator/fleets/suspend" class="credential-action">
        <input type="hidden" name="fleet_id" value="${escapeAttribute(fleet.id)}">
        <label>Reason
          <select name="reason" required>
            <option value="usage_review">Usage review</option>
            <option value="billing_review">Billing review</option>
            <option value="provider_incident">Provider incident</option>
            <option value="manual_safety_hold">Manual safety hold</option>
          </select>
        </label>
        <label>Type <code>${escapeHtml(fleet.id)}</code> to pause new managed credentials</label>
        <div class="action-row">
          <input name="confirmation" required autocomplete="off"
            aria-label="Fleet ID confirmation for suspension">
          <button type="submit">Soft-suspend provisioning</button>
        </div>
      </form>`;
    } else if (busy) {
      action =
        `<p class="hint">Policy change unavailable while provisioning or credential rotation is active.</p>`;
    }
    return `<div class="installation-card">
      <div>
        <strong>${escapeHtml(fleet.name)}</strong>
        <small>${escapeHtml(fleet.id)} · ${escapeHtml(status)} · policy v${
      escapeHtml(String(fleet.storagePolicyVersion))
    }</small>
        <small>${escapeHtml(formatCount(fleet.activeCredentials))} live provider credentials</small>
        <small>containment · ${escapeHtml(fleet.containmentStatus)}</small>
      </div>
      ${action}
    </div>`;
  }).join("");
  const latestWindow = summary.latestWindowStart === null
    ? "No complete provider window"
    : formatDate(summary.latestWindowStart);
  const productFunnel = summary.productFunnel.map((stage) => {
    const label = productFunnelLabel(stage.stage);
    const latest = stage.latestOccurredAt === null
      ? "not observed"
      : `latest ${formatDate(stage.latestOccurredAt)}`;
    return `<div class="installation-card">
      <div>
        <strong>${escapeHtml(label)}</strong>
        <small>${escapeHtml(stage.subjectKind)} subjects · ${escapeHtml(latest)}</small>
      </div>
      <strong>${escapeHtml(formatCount(stage.subjects))}</strong>
    </div>`;
  }).join("");
  return shell(
    "Operator · Managed Control Plane",
    user,
    `<div class="stack">
      <section>
        <p class="eyebrow">MANAGED STORAGE · OPERATOR</p>
        <h1>Beta exposure</h1>
        <p class="lede">Operational estimates are delayed and never authorize ownership, suspend a fleet, or replace provider billing.</p>
        <dl class="details">
          <div><dt>Admissions</dt><dd>${
      escapeHtml(`${summary.admissions} / ${summary.betaLimit}`)
    }</dd></div>
          <div><dt>Fleets</dt><dd>${escapeHtml(formatCount(summary.fleets))}</dd></div>
          <div><dt>Provisioned buckets</dt><dd>${
      escapeHtml(formatCount(summary.buckets))
    }</dd></div>
          <div><dt>Ready buckets</dt><dd>${escapeHtml(formatCount(summary.readyBuckets))}</dd></div>
          <div><dt>Soft-suspended</dt><dd>${
      escapeHtml(formatCount(summary.suspendedBuckets))
    }</dd></div>
          <div><dt>Credentials</dt><dd>${
      escapeHtml(formatCount(summary.activeCredentials))
    } active or rotating</dd></div>
          <div><dt>Provision failures</dt><dd>${
      escapeHtml(formatCount(summary.failedProvisioning))
    }</dd></div>
          <div><dt>Open alerts</dt><dd>${escapeHtml(formatCount(summary.openAlerts))}</dd></div>
          <div><dt>Lazy shadow triage</dt><dd>${
      escapeHtml(formatCount(summary.pendingLazyShadowEvents))
    } pending</dd></div>
          <div><dt>Lazy shadow gaps</dt><dd>${
      escapeHtml(formatCount(summary.lazyShadowGaps))
    }</dd></div>
        </dl>
      </section>
      <section>
        <p class="eyebrow">PRODUCT FUNNEL · ADVISORY</p>
        <h2>First-use milestones</h2>
        <p class="hint">Managed start is the first activation claim made by an installed
          <code>celld</code> binary; public installer downloads are not tracked. The first two
          stages count installations and later stages count fleets, so these bounded totals are
          operational signals—not a same-denominator conversion-rate claim. No stage grants
          authority, changes an allowance, or runs on a cell request path.</p>
        <div class="stack compact">${productFunnel}</div>
      </section>
      <section>
        <p class="eyebrow">LATEST CLOSED PROVIDER WINDOW</p>
        <h2>${escapeHtml(latestWindow)}</h2>
        <dl class="details">
          <div><dt>Class A</dt><dd>${escapeHtml(formatCount(summary.classAOperations))}</dd></div>
          <div><dt>Class B</dt><dd>${escapeHtml(formatCount(summary.classBOperations))}</dd></div>
          <div><dt>Unknown</dt><dd>${
      escapeHtml(formatCount(summary.unclassifiedOperations))
    }</dd></div>
          <div><dt>Stored</dt><dd>${escapeHtml(formatBytes(summary.storedBytes))}</dd></div>
          <div><dt>Window marginal estimate</dt><dd>${
      escapeHtml(formatUsd(summary.marginalCostEstimateUsd))
    }</dd></div>
        </dl>
        <p class="hint">The estimate applies current Standard marginal rates to this hour's operations and one hour of the latest stored-byte observation. It excludes account-wide free usage, unit rounding, taxes, and reconciliation. It is not an invoice.</p>
      </section>
      <section>
        <p class="eyebrow">OPEN ALERTS</p>
        <h2>Delayed anomaly signals</h2>
        <p class="hint">Current thresholds: Class A ${
      escapeHtml(formatCount(summary.alertPolicy.classAPerHour))
    }/hour, Class B ${
      escapeHtml(formatCount(summary.alertPolicy.classBPerHour))
    }/hour, stored bytes ${
      escapeHtml(formatBytes(summary.alertPolicy.storedBytes))
    }, and any unknown operation. Alerts are reviewed manually during the private beta; acknowledgement is the only operator action in this view.</p>
        <p class="hint">Acknowledge records operator review only. It does not change credentials, bucket access, or serving.</p>
        ${alerts}
      </section>
      <section>
        <p class="eyebrow">LAZY LEASES · SHADOW TRIAGE</p>
        <h2>Canary decision evidence</h2>
        <p class="hint">These replayed observations are advisory and cannot alter bucket leases,
          ownership, routing, fencing, or serving. Every observation must become a committed
          simulator corpus case before it is marked triaged. Any replay-buffer gap invalidates the
          affected node session for the bounded soak. Lazy authority remains off by default.</p>
        ${lazyShadowGaps}
        ${lazyShadowEvents}
      </section>
      <section>
        <p class="eyebrow">MANAGED PROVISIONING POLICY</p>
        <h2>Reversible soft holds</h2>
        <p class="hint">A soft suspension blocks new managed bucket credentials. Existing credentials, bucket reads and writes, node presence, ownership, and serving continue unchanged. It is not a hard storage limit or credential revocation.</p>
        <p class="hint">Fleet-wide provider revocation is a separate containment operation and is not automated from delayed analytics.</p>
        ${fleetControls || `<p class="empty">No managed fleets.</p>`}
      </section>
    </div>`,
  );
}

function productFunnelLabel(stage: OperatorSummary["productFunnel"][number]["stage"]): string {
  switch (stage) {
    case "managed_start":
      return "Managed start (install proxy)";
    case "enrollment":
      return "Enrollment";
    case "second_local_node":
      return "Second local node";
    case "first_deploy":
      return "First deploy";
    case "first_durable_cell":
      return "First durable cell";
    case "allowance_pressure":
      return "Allowance pressure";
    case "paid":
      return "Paid";
  }
}

export function connectPage(
  user: SessionUser | null,
  claim: BrowserClaim | null,
): string {
  if (!claim) {
    return shell(
      "Activation not found · Managed Control Plane",
      user,
      messageCard("ACTIVATION", "This activation link is not valid.", "Run `celld connect` again."),
    );
  }
  if (claim.expiresAt <= Date.now() && claim.status === "pending") {
    return shell(
      "Activation expired · Managed Control Plane",
      user,
      messageCard("ACTIVATION", "This activation link expired.", "Run `celld connect` again."),
    );
  }
  if (claim.status === "consumed") {
    return shell(
      "Installation connected · Managed Control Plane",
      user,
      messageCard(
        "CONNECTED",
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
        "PROVISIONING",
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
      <p class="eyebrow">CONNECT CELLD</p>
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
    <p class="eyebrow">GET STARTED</p>
    <h1>Enroll your first celld installation</h1>
    <p class="lede">Install the engine, run <code>celld</code>, then open its one-time activation link. The managed control plane can provision the bucket and add the instance to <code>prod</code> or another environment.</p>
    <div class="terminal">
      <div><span></span><span></span><span></span></div>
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
  deployToken: string,
  connected: boolean,
  view: ConsoleView,
): string {
  const environments = fleet.environments.map((environment, environmentIndex) => {
    const configCommandId = `wrangler-config-${environmentIndex}`;
    const deployCommandId = `wrangler-deploy-${environmentIndex}`;
    const deployCommand = [
      `CLOUDFLARE_API_TOKEN='${deployToken}' \\`,
      `CLOUDFLARE_ACCOUNT_ID='${environment.id}' \\`,
      "CLOUDFLARE_API_BASE_URL=https://celld.dev/client/v4 \\",
      "npx wrangler@4 deploy",
    ].join("\n");
    const nodes = fleet.nodes.filter((node) => node.environmentId === environment.id);
    const nodeList = nodes.length
      ? `<div class="node-list">${
        nodes.map((node) => `
          <div class="node">
            <span class="status" title="Managed Control Plane socket connected"></span>
            <div><strong>${escapeHtml(node.nodeSessionId)}</strong>
              <small>${escapeHtml(node.advertise)} · ${
          node.serving ? "reported serving" : "connected"
        } · ${
          node.ownedCells
            ? `reports ${node.ownedCells} owned cell${node.ownedCells === 1 ? "" : "s"}`
            : "idle · no reported cells"
        }</small>
            </div>
            <time>${escapeHtml(formatDate(node.updatedAt))}</time>
          </div>`).join("")
      }</div>`
      : `<p class="empty">${
        fleet.presenceAvailable
          ? "No nodes are connected to the Managed Control Plane. This does not mean the fleet is down."
          : "Control connection status unavailable; serving status unknown."
      }</p>`;
    return `
    <article class="environment">
      <div class="environment-head">
        <div><p class="eyebrow">ENVIRONMENT</p><h2>${escapeHtml(environment.slug)}</h2></div>
        <span class="badge">${environment.instances.length} installation${
      environment.instances.length === 1 ? "" : "s"
    }</span>
      </div>
      <div class="nodes">
        <p class="eyebrow">NODE SESSIONS · ADVISORY</p>
        ${nodeList}
        <p class="hint">Connected is control-channel presence. Lease and cell ownership remain authoritative only in the fleet bucket.</p>
      </div>
      ${
      environment.instances.length
        ? `<div class="instance-list">${
          environment.instances.map((instance) => `
          <div class="instance">
            <span class="status enrolled" title="Installation enrolled; node presence is separate"></span>
            <div><strong>${escapeHtml(instance.name ?? instance.id)}</strong>
              <small>${
            escapeHtml(
              [
                instance.platform,
                instance.version,
                `credential ${instance.credentialStatus}`,
              ].filter(Boolean).join(" · ") || "celld",
            )
          }</small>
            </div>
            <time title="Last Managed Control Plane contact; not authoritative health">${
            escapeHtml(formatDate(instance.lastSeenAt))
          }</time>
          </div>`).join("")
        }</div>`
        : `<p class="empty">No enrolled installations.</p>`
    }
      <div class="deploy-box">
        <p class="eyebrow">WRANGLER DEPLOY</p>
        <p>Add this environment to <code>wrangler.toml</code>:</p>
        <div class="copy-row">
          <div class="terminal compact block"><code id="${configCommandId}">account_id = "${
      escapeHtml(environment.id)
    }"</code></div>
          <button type="button" class="copy-button" data-copy-target="${configCommandId}"
            aria-label="Copy Wrangler configuration">Copy</button>
        </div>
        <p>Then deploy through the managed control plane:</p>
        <div class="copy-row">
          <div class="terminal compact block command-lines"><code id="${deployCommandId}">${
      escapeHtml(deployCommand)
    }</code></div>
          <button type="button" class="copy-button" data-copy-target="${deployCommandId}"
            aria-label="Copy complete Wrangler deploy command">Copy</button>
        </div>
      </div>
      ${deploymentHistory(environment.deployments)}
    </article>`;
  }).join("");

  const body = view === "overview"
    ? `${fleetOverview(fleet)}${environments}${activityView(fleet)}`
    : view === "nodes"
    ? nodesView(fleet)
    : view === "deployments"
    ? deploymentsView(fleet)
    : view === "storage"
    ? storageView(fleet)
    : installationsView(fleet);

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
      <p class="eyebrow">FLEET</p>
      <h1>${escapeHtml(fleet.name)}</h1>
      <p class="lede">Your servers and traffic. Bucket operations remain direct; the managed control plane stays off the data path.</p>
      ${fleetNavigation(view)}
    </section>
    ${body}
  </div>`;
}

function fleetNavigation(view: ConsoleView): string {
  const items: Array<[ConsoleView, string]> = [
    ["overview", "Overview"],
    ["nodes", "Nodes"],
    ["deployments", "Deployments"],
    ["storage", "Storage"],
    ["installations", "Installations"],
  ];
  return `<nav class="fleet-nav" aria-label="Fleet sections">${
    items.map(([target, label]) =>
      target === view
        ? `<strong aria-current="page">${label}</strong>`
        : `<a href="/control?view=${target}">${label}</a>`
    ).join("")
  }</nav>`;
}

function fleetOverview(fleet: FleetSummary): string {
  return `<section>
    <p class="eyebrow">OVERVIEW</p>
    <dl class="details storage-summary">
      <div><dt>Storage</dt><dd>${escapeHtml(fleet.storage.status)}</dd></div>
      <div><dt>Bucket</dt><dd>${
    escapeHtml(fleet.storage.bucket ? `s3://${fleet.storage.bucket}` : "Not provisioned")
  }</dd></div>
    </dl>
    <ol class="steps compact-steps">
      <li><strong>Fleet selected</strong><span>Complete</span></li>
      <li><strong>${fleet.storage.origin === "byo" ? "BYO bucket" : "R2 bucket"}</strong><span>${
    escapeHtml(
      fleet.storage.status === "ready"
        ? (fleet.storage.origin === "byo" ? "Connected" : "Provisioned")
        : fleet.storage.status,
    )
  }</span></li>
      <li><strong>Installation</strong><span>${
    fleet.environments.some((environment) => environment.instances.length)
      ? "Enrolled"
      : "Waiting for celld"
  }</span></li>
      <li><strong>Nodes</strong><span>${
    fleet.nodes.length ? `${fleet.nodes.length} connected` : "Waiting for celld"
  }</span></li>
    </ol>
    <div class="terminal compact"><code>celld</code></div>
  </section>`;
}

function activityView(fleet: FleetSummary): string {
  const label = (kind: FleetSummary["activity"][number]["kind"], count: number): string => {
    switch (kind) {
      case "acquire":
        return `Reported ${count} cell acquisition${count === 1 ? "" : "s"}`;
      case "proxy":
        return `Reported ${count} proxied request${count === 1 ? "" : "s"}`;
      case "lease_expiry":
        return `Observed ${count} expired owner lease${count === 1 ? "" : "s"}`;
      case "restore":
        return `Reported ${count} cell restore${count === 1 ? "" : "s"}`;
      case "epoch":
        return `Reported ${count} fencing epoch advance${count === 1 ? "" : "s"}`;
      case "presence_disagreement":
        return "Presence shadow disagreed with the bucket lease";
      case "disconnect":
        return "Control socket disconnected";
    }
  };
  const rows = fleet.activity
    .slice()
    .reverse()
    .map((event) => `
      <div class="instance">
        <span class="status enrolled" title="Advisory runtime observation"></span>
        <div><strong>${escapeHtml(label(event.kind, event.count))}</strong>
          <small>${escapeHtml(event.nodeSessionId)} · advisory only</small></div>
        <time>${escapeHtml(formatDate(event.observedAt))}</time>
      </div>`)
    .join("");
  return `<section>
    <p class="eyebrow">ACTIVITY · ADVISORY</p>
    <h2>Runtime observations</h2>
    ${
    rows
      ? `<div class="instance-list">${rows}</div>`
      : `<p class="empty">No runtime observations in the current control-plane window.</p>`
  }
    <p class="hint">These cumulative node reports can be delayed, duplicated, or lost. They never grant ownership, advance an epoch, or trigger failover; the fleet bucket remains authoritative.</p>
  </section>`;
}

function nodesView(fleet: FleetSummary): string {
  const installationName = new Map(
    fleet.environments.flatMap((environment) =>
      environment.instances.map((installation) =>
        [
          installation.id,
          installation.name ?? installation.id,
        ] as const
      )
    ),
  );
  const rows = fleet.nodes.map((node) => `
    <div class="authority-row">
      <div><strong>${escapeHtml(node.nodeSessionId)}</strong>
        <small>${
    escapeHtml(installationName.get(node.installationId) ?? node.installationId)
  } · lease A ${node.leaseClassAWrites} / B ${node.leaseClassBReads} · ${
    formatDuration(node.leaseActiveMs)
  }</small>
      </div>
      <span class="good">Connected</span>
      <span>Not probed</span>
      <span>${node.serving ? "Reported serving" : "Not reported serving"}</span>
      <span>${escapeHtml(leaseAuthorityLabel(node))}</span>
      <time>${escapeHtml(formatDate(node.updatedAt))}</time>
    </div>`).join("");
  return `<section>
    <p class="eyebrow">NODES · ADVISORY</p>
    <h2>Runtime node sessions</h2>
    <p class="lede">These rows come from outbound control sockets. They do not grant ownership and cannot prove that a peer address is reachable.</p>
    <div class="authority-table">
      <div class="authority-head">
        <span>Node</span><span>CMCP</span><span>Peer</span><span>Serving</span>
        <span>Lease / owner</span><span>Updated</span>
      </div>
      ${
    rows ||
    `<p class="empty">${
      fleet.presenceAvailable
        ? "No node sessions are connected. This does not mean the fleet is down."
        : "Control connection status unavailable; serving status unknown."
    }</p>`
  }
    </div>
    <p class="hint">Peer reachability needs a direct signed probe. Lease and owner truth remain in the fleet bucket. Optional shadow reads compare these hints with that truth, but a match or disagreement never changes routing, ownership, renewal, or fencing.</p>
  </section>`;
}

function leaseAuthorityLabel(node: FleetSummary["nodes"][number]): string {
  const reported = node.leaseActive
    ? `Reported active (${node.leaseActiveCells} cells); bucket authoritative`
    : "No active lease reported; bucket authoritative";
  const shadow = node.leaseShadow;
  if (!shadow) return `${reported}. Shadow comparison off`;
  if (shadow.agreement === "indeterminate") {
    return `${reported}. Shadow comparison unavailable; no action taken`;
  }
  if (shadow.agreement === "agree") {
    return `${reported}. Shadow agrees with bucket (${shadow.bucketStatus})`;
  }
  const reasons: Record<typeof shadow.reason, string> = {
    active_matches_live_bucket: "unexpected agreement state",
    inactive_matches_no_live_bucket: "unexpected agreement state",
    presence_active_bucket_not_live: `presence active, bucket ${shadow.bucketStatus}`,
    presence_inactive_bucket_live: "presence inactive, bucket live",
    node_identity_mismatch: "node identity differs",
    advertise_mismatch: "advertised address differs",
    bucket_unavailable: "bucket comparison unavailable",
  };
  return `${reported}. Shadow disagreement: ${reasons[shadow.reason]}; no action taken`;
}

function deploymentsView(fleet: FleetSummary): string {
  return fleet.environments.map((environment) =>
    `<section>
    <p class="eyebrow">DEPLOYMENTS · ${escapeHtml(environment.slug.toUpperCase())}</p>
    <h2>${escapeHtml(environment.slug)}</h2>
    ${deploymentHistory(environment.deployments)}
  </section>`
  ).join("") ||
    `<section><p class="empty">No environments or deployments yet.</p></section>`;
}

function storageView(fleet: FleetSummary): string {
  const byo = fleet.storage.origin === "byo";
  const usage = byo
    ? `<h2 class="subhead">Usage</h2>
      <p class="empty">Usage is measured and billed by your bucket provider.</p>
      <p class="hint">CMCP does not receive your storage credentials and cannot infer authoritative
        bucket usage from the control connection.</p>`
    : fleet.usage
    ? `<h2 class="subhead">Provider-observed usage</h2>
      <dl class="details">
        <div><dt>Stored data</dt><dd>${
      escapeHtml(formatBytes(fleet.usage.payloadBytes + fleet.usage.metadataBytes))
    }</dd></div>
        <div><dt>Objects</dt><dd>${escapeHtml(formatCount(fleet.usage.objectCount))}</dd></div>
        <div><dt>Class A</dt><dd>${
      escapeHtml(formatCount(fleet.usage.classAOperations))
    } operations · trailing 30 days</dd></div>
        <div><dt>Class B</dt><dd>${
      escapeHtml(formatCount(fleet.usage.classBOperations))
    } operations · trailing 30 days</dd></div>
        <div><dt>Free operations</dt><dd>${
      escapeHtml(formatCount(fleet.usage.freeOperations))
    }</dd></div>
        <div><dt>Unclassified</dt><dd>${
      escapeHtml(formatCount(fleet.usage.unclassifiedOperations))
    } operations</dd></div>
        <div><dt>Latest sample</dt><dd>${
      escapeHtml(formatDate(fleet.usage.latestObservedAt))
    }</dd></div>
      </dl>
      <p class="hint">These delayed Cloudflare Analytics observations are operational estimates,
        not billing authority. Unknown operation types stay visible as unclassified rather than
        being silently omitted.</p>`
    : `<h2 class="subhead">Provider-observed usage</h2>
      <p class="empty">Awaiting the first complete R2 Analytics window.</p>
      <p class="hint">Usage can lag current bucket activity. Missing analytics never affects
        serving or bucket access.</p>`;
  const exportAction = !byo && fleet.storage.bucket &&
      (fleet.storage.status === "ready" || fleet.storage.status === "suspended")
    ? `<form method="post" action="/control/storage/export/start" class="credential-action">
        <input type="hidden" name="fleet_id" value="${escapeAttribute(fleet.id)}">
        <label>Type <code>${escapeHtml(fleet.id)}</code> to create a seven-day read-only export
          session</label>
        <div class="action-row">
          <input name="confirmation" required autocomplete="off"
            aria-label="Fleet ID confirmation for read-only export">
          <button type="submit">Create read-only export</button>
        </div>
      </form>`
    : `<p class="empty">A read-only export is available after the managed bucket is ready.</p>`;
  return `<section>
    <p class="eyebrow">STORAGE</p>
    <h2>Fleet bucket</h2>
    <dl class="details">
      <div><dt>Status</dt><dd>${escapeHtml(fleet.storage.status)}</dd></div>
      <div><dt>Origin</dt><dd>${byo ? "Customer-owned (BYO)" : "Managed R2"}</dd></div>
      <div><dt>Bucket</dt><dd>${
    escapeHtml(fleet.storage.bucket ? `s3://${fleet.storage.bucket}` : "Not provisioned")
  }</dd></div>
      <div><dt>Endpoint</dt><dd>${
    escapeHtml(fleet.storage.endpoint ?? "Not provisioned")
  }</dd></div>
      <div><dt>Authority</dt><dd>leases, ownership, deployments, and durable cell data</dd></div>
    </dl>
    <p class="lede">celld talks directly to this bucket. ${
    byo
      ? "Credentials stay in the standard AWS credential chain on your machine."
      : "CMCP provisioning and this page can be unavailable without entering the serving path."
  }</p>
    ${usage}
    ${
    byo ? "" : `<h2 class="subhead">Allowance</h2>
    <p class="empty">Private beta · no public allowance or automatic enforcement yet.</p>
    <p class="hint">The dashboard will publish the exact storage, Class A, and Class B allowance
      before managed storage opens beyond the allowlist.</p>`
  }
    <h2 class="subhead">Portability</h2>
    ${
    byo
      ? `<p class="lede">You own the bucket and its provider credentials. CMCP cannot revoke,
        rotate, or export them.</p>`
      : `<p class="lede">Create a temporary bucket-scoped session to copy the open SQLite/LTX data.
      The session can read but cannot modify the bucket and expires automatically.</p>
    ${exportAction}
    <p class="hint">Stop every writer or use a confirmed snapshot before copying data. Soft
      provisioning suspension does not freeze the fleet. Live bring-your-own-bucket migration is
      still planned, and long-lived bucket credentials are never displayed here.</p>`
  }
  </section>`;
}

function installationsView(fleet: FleetSummary): string {
  const rows = fleet.environments.flatMap((environment) =>
    environment.instances.map((installation) => {
      const activeNodes = fleet.nodes.filter((node) =>
        node.installationId === installation.id
      ).length;
      return `<div class="installation-card">
        <div><strong>${escapeHtml(installation.name ?? installation.id)}</strong>
          <small>${escapeHtml(environment.slug)} · ${
        escapeHtml(
          [installation.platform, installation.version].filter(Boolean).join(" · ") || "celld",
        )
      }</small></div>
        <dl class="details">
          <div><dt>Credential</dt><dd>${escapeHtml(installation.credentialStatus)}</dd></div>
          <div><dt>Version</dt><dd>${installation.credentialVersion}</dd></div>
          <div><dt>Node sessions</dt><dd>${activeNodes} connected</dd></div>
          <div><dt>Enrolled</dt><dd>${escapeHtml(formatDate(installation.connectedAt))}</dd></div>
        </dl>
        ${installationCredentialControls(installation, activeNodes, fleet.storage.origin)}
      </div>`;
    })
  ).join("");
  return `<section>
    <p class="eyebrow">INSTALLATIONS</p>
    <h2>Durable machine enrollments</h2>
    <p class="lede">An installation owns one scoped credential. Each running celld process beneath it is a separate ephemeral node session.</p>
    ${rows || `<p class="empty">No enrolled installations.</p>`}
  </section>`;
}

function installationCredentialControls(
  installation: FleetSummary["environments"][number]["instances"][number],
  activeNodes: number,
  storageOrigin: "managed_r2" | "byo",
): string {
  if (installation.credentialStatus === "revoked") {
    return `<div class="notice warning">This installation is revoked. Its local processes can no longer authenticate to CMCP${
      storageOrigin === "managed_r2" ? " or use its managed bucket credential" : ""
    }.</div>`;
  }
  const error = installation.credentialError
    ? `<div class="notice warning">Last credential operation failed: ${
      escapeHtml(installation.credentialError)
    }</div>`
    : "";
  const rotation = storageOrigin === "byo"
    ? `<div class="notice">Bucket credentials are customer-owned and rotate through your storage
        provider. CMCP stores and revokes only this installation's control credential.</div>`
    : installation.credentialStatus === "rotating"
    ? `<div class="notice">
        A replacement credential is staged. Stop every celld process sharing this installation,
        then run <code>celld credentials refresh</code>. The old credential remains valid until
        the replacement is saved and acknowledged.
      </div>`
    : `<form method="post" action="/control/installations/${
      encodeURIComponent(installation.id)
    }/rotate" class="credential-action">
        <label>Type <code>${escapeHtml(installation.id)}</code> to rotate</label>
        <div class="field-row">
          <input name="confirmation" required autocomplete="off"
            aria-label="Installation ID confirmation for rotation">
          <button type="submit">Rotate credential</button>
        </div>
      </form>`;
  const sessions = activeNodes
    ? `${activeNodes} node session${activeNodes === 1 ? "" : "s"} currently report connected. `
    : "";
  return `${error}${rotation}
    <details class="danger-zone">
      <summary>Revoke installation</summary>
      <p class="hint">${sessions}Revocation affects every local process sharing this installation.
        Other installations in the fleet keep their own credentials.</p>
      <form method="post" action="/control/installations/${
    encodeURIComponent(installation.id)
  }/revoke" class="credential-action">
        <label>Type <code>${escapeHtml(installation.id)}</code> to revoke</label>
        <div class="field-row">
          <input name="confirmation" required autocomplete="off"
            aria-label="Installation ID confirmation for revocation">
          <button type="submit">Revoke installation</button>
        </div>
      </form>
    </details>`;
}

function deploymentHistory(
  deployments: FleetSummary["environments"][number]["deployments"],
): string {
  if (!deployments.length) {
    return `<div class="deployments"><p class="empty">No deployments yet.</p></div>`;
  }
  return `<div class="deployments">
    <p class="eyebrow">DEPLOYMENTS</p>
    ${
    deployments.map((deployment) => `
      <div class="deployment">
        <span class="deploy-status ${escapeAttribute(deployment.status)}">${
      escapeHtml(deployment.status)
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
  if (milliseconds < 60_000) return `${Math.floor(milliseconds / 1_000)}s lease time`;
  if (milliseconds < 3_600_000) return `${Math.floor(milliseconds / 60_000)}m lease time`;
  return `${(milliseconds / 3_600_000).toFixed(1)}h lease time`;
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

function formatUsd(value: number): string {
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency: "USD",
    minimumFractionDigits: 4,
    maximumFractionDigits: 4,
  }).format(value);
}

function shell(title: string, user: SessionUser | null, content: string): string {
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
    :root { color-scheme: light; font: 15px/1.5 ui-monospace, SFMono-Regular, Menlo, monospace;
      --paper: #e8efe6; --panel: #f5f8f3; --ink: #0e150f; --muted: #59655b;
      --line: #b8c5b8; --accent: #256d43; --accent-soft: #d4e8d8; }
    * { box-sizing: border-box; }
    body { margin: 0; color: var(--ink); background: var(--paper);
      background-image: linear-gradient(#1a4b2a0a 1px, transparent 1px),
        linear-gradient(90deg, #1a4b2a0a 1px, transparent 1px);
      background-size: 32px 32px; }
    header { min-height: 68px; padding: 10px 28px; border-bottom: 1px solid var(--line);
      background: #edf3ebee; display: flex; align-items: center; justify-content: space-between; }
    .brand { color: var(--ink); font-size: 19px; font-weight: 900; letter-spacing: .08em;
      text-decoration: none; }
    main { min-height: calc(100vh - 68px); display: grid; grid-template-columns: minmax(0, 1fr);
      place-items: start center; padding: 64px 24px; }
    section, article.environment { width: min(760px, 100%); border: 1px solid var(--line);
      background: var(--panel); padding: clamp(28px, 6vw, 64px); box-shadow: 8px 8px 0 #173e2420; }
    .hero-card { margin-top: 5vh; }
    .stack { width: min(900px, 100%); min-width: 0; display: grid; gap: 24px; }
    .stack section, .stack article { width: 100%; }
    .stack > *, .deploy-box { min-width: 0; }
    .eyebrow { margin: 0 0 16px; color: var(--accent); font-size: 12px;
      font-weight: 800; letter-spacing: .16em; }
    h1, h2 { margin: 0 0 18px; color: var(--ink); line-height: 1.08; letter-spacing: -.045em; }
    h1 { font: 800 clamp(34px, 6vw, 62px)/1.04 ui-sans-serif, system-ui, sans-serif; }
    h2 { font: 800 28px/1.1 ui-sans-serif, system-ui, sans-serif; }
    h2.subhead { margin-top: 36px; }
    .lede { max-width: 60ch; color: var(--muted); font-size: 16px; }
    .button, button { display: inline-block; margin-top: 22px; border: 1px solid #174b2c;
      padding: 11px 16px; color: #fff; background: var(--accent); font: inherit;
      font-weight: 800; text-decoration: none; cursor: pointer; box-shadow: 3px 3px 0 #153d25; }
    button:disabled { cursor: wait; opacity: .78; }
    button.is-submitting:after { content: ""; display: inline-block; width: .8em; height: .8em;
      margin-left: .65em; border: 2px solid currentColor; border-right-color: transparent;
      border-radius: 50%; vertical-align: -.1em; animation: spin .7s linear infinite; }
    @keyframes spin { to { transform: rotate(360deg); } }
    .quiet { margin: 0 0 0 16px; border-color: var(--line); color: var(--muted);
      background: transparent; box-shadow: none; }
    .account { display: flex; align-items: center; gap: 10px; }
    .account img { width: 34px; height: 34px; border-radius: 50%; }
    .account > div { display: grid; } .account span { color: var(--muted); font-size: 12px; }
    .account form { margin: 0; }
    code { font: inherit; }
    .terminal { margin: 30px 0; padding: 18px 20px 22px; overflow-x: auto;
      color: #dff9e5; background: #102017; border: 1px solid #0a160e; box-shadow: 5px 5px 0 #193b2538; }
    .terminal > div { display: flex; gap: 6px; margin-bottom: 16px; }
    .terminal > div span { width: 8px; height: 8px; border-radius: 50%; background: #5e7d65; }
    .terminal code:before { content: "$ "; color: #66d486; }
    .terminal.compact { display: inline-block; margin-bottom: 0; }
    .terminal.block { display: block; width: 100%; max-width: 100%; min-width: 0;
      margin: 10px 0 18px; padding: 14px 16px; white-space: nowrap; }
    .terminal.block code { display: block; width: max-content; min-width: 100%; }
    .terminal.command-lines code { white-space: pre; }
    .copy-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 10px;
      min-width: 0; align-items: start; }
    .copy-row .terminal { margin-right: 0; }
    .copy-button { min-width: 72px; margin: 10px 0 0; padding: 10px 12px; }
    .export-command code { display: block; white-space: pre; }
    .steps { display: grid; gap: 18px; padding: 0; list-style: none; counter-reset: steps; }
    .steps li { display: grid; grid-template-columns: 24px 110px 1fr; gap: 10px; align-items: start; }
    .steps li:before { counter-increment: steps; content: counter(steps); width: 22px; height: 22px;
      color: var(--accent); border: 1px solid var(--accent); text-align: center; }
    .steps span, .hint, .empty { color: var(--muted); }
    .details { margin: 28px 0; border-top: 1px solid var(--line); }
    .details div { display: grid; grid-template-columns: 120px 1fr; padding: 12px 0;
      border-bottom: 1px solid var(--line); }
    .details dt { color: var(--muted); } .details dd { margin: 0; overflow-wrap: anywhere; }
    label { display: block; margin-top: 28px; font-weight: 800; }
    .field-row { display: flex; gap: 10px; align-items: stretch; }
    input { min-width: 0; flex: 1; margin-top: 8px; border: 1px solid #879787;
      padding: 11px 12px; color: var(--ink); background: #fff; font: inherit; }
    .field-row button { margin-top: 8px; }
    .notice { border: 1px solid #79a989; padding: 12px 16px; color: #174b2c;
      background: var(--accent-soft); }
    .environment { padding: 30px 34px !important; }
    .environment-head { display: flex; justify-content: space-between; align-items: center; }
    .environment-head .eyebrow { margin-bottom: 7px; } .environment-head h2 { margin: 0; }
    .badge { padding: 4px 8px; border: 1px solid var(--line); color: var(--muted); font-size: 12px; }
    .nodes { margin-top: 28px; }
    .node-list, .instance-list { margin-top: 16px; border-top: 1px solid var(--line); }
    .node, .instance { display: grid; grid-template-columns: 12px 1fr auto; gap: 12px; align-items: center;
      padding: 16px 0; border-bottom: 1px solid var(--line); }
    .node div, .instance div { display: grid; }
    .node small, .node time, .instance small, .instance time { color: var(--muted); }
    .status { width: 9px; height: 9px; border-radius: 50%; background: #31a35d;
      box-shadow: 0 0 0 3px #31a35d22; }
    .status.enrolled { background: #718077; box-shadow: 0 0 0 3px #71807722; }
    .fleet-nav { display: flex; flex-wrap: wrap; gap: 8px 18px; margin: 24px 0 8px;
      padding: 12px 0; border-block: 1px solid var(--line); color: var(--muted); }
    .fleet-nav strong { color: var(--ink); }
    .fleet-nav a { color: var(--muted); text-decoration: none; }
    .fleet-nav a:hover { color: var(--accent); text-decoration: underline; }
    .storage-summary { margin-top: 20px; }
    .authority-head, .authority-row { display: grid;
      grid-template-columns: minmax(180px, 1.4fr) repeat(4, minmax(110px, 1fr)) minmax(120px, .8fr);
      gap: 12px; min-width: 850px; padding: 12px 0; align-items: center; }
    .authority-head { margin-top: 26px; border-bottom: 2px solid var(--line);
      color: var(--muted); font-size: 11px; font-weight: 800; text-transform: uppercase; }
    .authority-row { border-bottom: 1px solid var(--line); }
    .authority-row div { display: grid; } .authority-row small, .authority-row time {
      color: var(--muted); }
    .authority-row .good { color: #176332; }
    .authority-table { overflow-x: auto; }
    .installation-card { margin-top: 22px; padding-top: 20px; border-top: 1px solid var(--line); }
    .installation-card > div { display: grid; }
    .installation-card small { color: var(--muted); }
    .installation-card .details { margin: 14px 0; }
    .deploy-box, .deployments { margin-top: 30px; padding-top: 26px; border-top: 1px solid var(--line); }
    .deploy-box > p:not(.eyebrow) { color: var(--muted); }
    .deployment { display: grid; grid-template-columns: 88px 1fr auto; gap: 12px;
      align-items: center; padding: 13px 0; border-bottom: 1px solid var(--line); }
    .deployment div { display: grid; } .deployment small, .deployment time { color: var(--muted); }
    .deployment > p { grid-column: 2 / -1; margin: 0; color: #983b2f; }
    .deploy-status { padding: 3px 6px; border: 1px solid var(--line); text-align: center;
      color: var(--muted); font-size: 11px; text-transform: uppercase; }
    .deploy-status.deployed { color: #176332; border-color: #6da77e; background: #dceee0; }
    .deploy-status.failed { color: #8b2e25; border-color: #c88e87; background: #f5dfdc; }
    .deploy-status.applying { color: #7a5900; border-color: #c3a85b; background: #f5ebc9; }
    @media (max-width: 650px) {
      header { padding: 12px 16px; } .account > div { display: none; } main { padding: 32px 14px; }
      .steps li { grid-template-columns: 24px 1fr; } .steps li span { grid-column: 2; }
      .field-row { display: block; } .field-row input, .field-row button { width: 100%; }
      .copy-row { grid-template-columns: minmax(0, 1fr); }
      .copy-button { width: 100%; margin: -8px 0 18px; }
      .node, .instance { grid-template-columns: 12px 1fr; }
      .node time, .instance time { grid-column: 2; }
      .deployment { grid-template-columns: 88px 1fr; } .deployment time { grid-column: 2; }
    }
  </style>
</head>
<body>
  <header><a class="brand" href="/">CELLS</a>${account}</header>
  <main>${content}</main>
  <script src="/control.js" defer></script>
</body>
</html>`;
}

function messageCard(
  eyebrow: string,
  title: string,
  body: string,
  action = "",
): string {
  return `<section>
    <p class="eyebrow">${escapeHtml(eyebrow)}</p>
    <h1>${escapeHtml(title)}</h1>
    <p class="lede">${escapeHtml(body)}</p>
    ${action}
  </section>`;
}

function formatDate(timestamp: number): string {
  return new Date(timestamp).toLocaleString("en-US", {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
    timeZone: "UTC",
    timeZoneName: "short",
  });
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
