import { type BrowserClaim, browserClaimPath, type FleetSummary } from "./activation.ts";
import type { SessionUser } from "./auth.ts";

export function consolePage(
  user: SessionUser | null,
  fleet: FleetSummary | null = null,
  deployToken: string | null = null,
  connected = false,
): string {
  if (!user) {
    return shell(
      "Cells Cloud",
      null,
      `<section class="hero-card">
        <p class="eyebrow">CELLS CLOUD</p>
        <h1>Your Durable Objects.<br>Your machines.</h1>
        <p class="lede">Sign in to connect and operate your fleet. Cells Cloud stays off the serving path.</p>
        <a class="button" href="/auth/google?return_to=%2Fcontrol">Continue with Google</a>
      </section>`,
    );
  }

  const instanceCount = fleet?.environments.reduce(
    (count, environment) => count + environment.instances.length,
    0,
  ) ?? 0;
  const content = instanceCount
    ? fleetView(fleet!, deployToken!, connected)
    : onboarding(connected);
  return shell("Cells Cloud", user, content);
}

export function connectPage(
  user: SessionUser | null,
  claim: BrowserClaim | null,
): string {
  if (!claim) {
    return shell(
      "Activation not found · Cells Cloud",
      user,
      messageCard("ACTIVATION", "This activation link is not valid.", "Run `celld connect` again."),
    );
  }
  if (claim.expiresAt <= Date.now() && claim.status === "pending") {
    return shell(
      "Activation expired · Cells Cloud",
      user,
      messageCard("ACTIVATION", "This activation link expired.", "Run `celld connect` again."),
    );
  }
  if (claim.status !== "pending") {
    return shell(
      "Instance connected · Cells Cloud",
      user,
      messageCard(
        "CONNECTED",
        "This celld instance is connected.",
        "You can close this tab and return to your terminal.",
        user ? `<a class="button" href="/control">Open control panel</a>` : "",
      ),
    );
  }

  const details = `
    <dl class="details">
      <div><dt>Instance</dt><dd>${escapeHtml(claim.instanceName ?? claim.instanceId)}</dd></div>
      ${claim.platform ? `<div><dt>Platform</dt><dd>${escapeHtml(claim.platform)}</dd></div>` : ""}
      ${claim.version ? `<div><dt>Version</dt><dd>${escapeHtml(claim.version)}</dd></div>` : ""}
    </dl>`;
  const action = user
    ? `<form method="post" action="${browserClaimPath(claim.browserCode)}">
        <input type="hidden" name="code" value="${escapeAttribute(claim.browserCode)}">
        <label for="environment">Environment</label>
        <div class="field-row">
          <input id="environment" name="environment" required maxlength="32"
            pattern="[a-z][a-z0-9-]{0,31}" value="${escapeAttribute(claim.requestedEnvironment)}">
          <button type="submit">Connect instance</button>
        </div>
        <p class="hint">Lowercase letters, numbers, and hyphens. Defaults to <code>prod</code>.</p>
      </form>`
    : `<a class="button" href="/auth/google?return_to=${
      encodeURIComponent(browserClaimPath(claim.browserCode))
    }">Continue with Google</a>`;

  return shell(
    "Connect celld · Cells Cloud",
    user,
    `<section>
      <p class="eyebrow">CONNECT CELLD</p>
      <h1>${user ? "Add this instance to your fleet" : "Authenticate to connect this instance"}</h1>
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
    <h1>Connect your first celld instance</h1>
    <p class="lede">Install the engine on a machine with access to your bucket. The command opens a one-time activation link; sign in here and add it to <code>prod</code> or another environment.</p>
    <div class="terminal">
      <div><span></span><span></span><span></span></div>
      <code>curl -fsSL https://celld.dev/install.sh | sh</code>
    </div>
    <ol class="steps">
      <li><strong>Install</strong><span>The script builds the current celld prototype and starts enrollment.</span></li>
      <li><strong>Authenticate</strong><span>Open the one-time celld.dev link printed in your terminal.</span></li>
      <li><strong>Connect</strong><span>Choose an environment—<code>prod</code> is the default—and approve.</span></li>
    </ol>
    <p class="hint">Already installed? Run <code>celld connect --env prod</code>.</p>
  </section>`;
}

function fleetView(
  fleet: FleetSummary,
  deployToken: string,
  connected: boolean,
): string {
  const environments = fleet.environments.map((environment) => `
    <article class="environment">
      <div class="environment-head">
        <div><p class="eyebrow">ENVIRONMENT</p><h2>${escapeHtml(environment.slug)}</h2></div>
        <span class="badge">${environment.instances.length} instance${
    environment.instances.length === 1 ? "" : "s"
  }</span>
      </div>
      ${
    environment.instances.length
      ? `<div class="instance-list">${
        environment.instances.map((instance) => `
          <div class="instance">
            <span class="status" title="Connected"></span>
            <div><strong>${escapeHtml(instance.name ?? instance.id)}</strong>
              <small>${
          escapeHtml([instance.platform, instance.version].filter(Boolean).join(" · ") || "celld")
        }</small>
            </div>
            <time>${escapeHtml(formatDate(instance.connectedAt))}</time>
          </div>`).join("")
      }</div>`
      : `<p class="empty">No connected instances.</p>`
  }
      <div class="deploy-box">
        <p class="eyebrow">WRANGLER DEPLOY</p>
        <p>Add this environment to <code>wrangler.toml</code>:</p>
        <div class="terminal compact block"><code>account_id = "${
    escapeHtml(environment.id)
  }"</code></div>
        <p>Then deploy through Cells Cloud:</p>
        <div class="terminal compact block"><code>CLOUDFLARE_API_TOKEN='${
    escapeHtml(deployToken)
  }' CF_API_BASE_URL=https://celld.dev/client/v4 wrangler deploy</code></div>
      </div>
      ${deploymentHistory(environment.deployments)}
    </article>`).join("");

  return `<div class="stack">
    ${
    connected
      ? `<div class="notice">Instance approved. It will appear here when the terminal completes enrollment.</div>`
      : ""
  }
    <section class="fleet-head">
      <p class="eyebrow">FLEET</p>
      <h1>${escapeHtml(fleet.name)}</h1>
      <p class="lede">Your servers, storage, and traffic. Cells Cloud remains off the data path.</p>
      <div class="terminal compact"><code>celld connect --env prod</code></div>
    </section>
    ${environments}
  </div>`;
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
    main { min-height: calc(100vh - 68px); display: grid; place-items: start center; padding: 64px 24px; }
    section, article.environment { width: min(760px, 100%); border: 1px solid var(--line);
      background: var(--panel); padding: clamp(28px, 6vw, 64px); box-shadow: 8px 8px 0 #173e2420; }
    .hero-card { margin-top: 5vh; }
    .stack { width: min(900px, 100%); display: grid; gap: 24px; }
    .stack section, .stack article { width: 100%; }
    .eyebrow { margin: 0 0 16px; color: var(--accent); font-size: 12px;
      font-weight: 800; letter-spacing: .16em; }
    h1, h2 { margin: 0 0 18px; color: var(--ink); line-height: 1.08; letter-spacing: -.045em; }
    h1 { font: 800 clamp(34px, 6vw, 62px)/1.04 ui-sans-serif, system-ui, sans-serif; }
    h2 { font: 800 28px/1.1 ui-sans-serif, system-ui, sans-serif; }
    .lede { max-width: 60ch; color: var(--muted); font-size: 16px; }
    .button, button { display: inline-block; margin-top: 22px; border: 1px solid #174b2c;
      padding: 11px 16px; color: #fff; background: var(--accent); font: inherit;
      font-weight: 800; text-decoration: none; cursor: pointer; box-shadow: 3px 3px 0 #153d25; }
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
    .terminal.block { display: block; margin: 10px 0 18px; padding: 14px 16px;
      white-space: nowrap; }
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
    .instance-list { margin-top: 24px; border-top: 1px solid var(--line); }
    .instance { display: grid; grid-template-columns: 12px 1fr auto; gap: 12px; align-items: center;
      padding: 16px 0; border-bottom: 1px solid var(--line); }
    .instance div { display: grid; } .instance small, .instance time { color: var(--muted); }
    .status { width: 9px; height: 9px; border-radius: 50%; background: #31a35d;
      box-shadow: 0 0 0 3px #31a35d22; }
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
      .instance { grid-template-columns: 12px 1fr; } .instance time { grid-column: 2; }
      .deployment { grid-template-columns: 88px 1fr; } .deployment time { grid-column: 2; }
    }
  </style>
</head>
<body>
  <header><a class="brand" href="/">CELLS</a>${account}</header>
  <main>${content}</main>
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
