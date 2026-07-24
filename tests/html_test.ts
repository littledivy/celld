import assert from "node:assert/strict";
import type { BrowserClaim, FleetSummary } from "../src/activation.ts";
import type { SessionUser } from "../src/auth.ts";
import { connectPage, consolePage } from "../src/html.ts";

const user: SessionUser = {
  id: "user-1",
  email: "person@example.com",
  name: "Person",
  pictureUrl: null,
  expiresAt: Date.now() + 60_000,
};

function claim(status: BrowserClaim["status"]): BrowserClaim {
  return {
    browserCode: "claim_1234567890",
    instanceId: "inst_1234567890",
    instanceName: "Demo laptop",
    requestedEnvironment: "prod",
    version: "0.0.0",
    platform: "darwin-arm64",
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
});

Deno.test("new fleets show storage and node progress before an installation exists", () => {
  const fleet: FleetSummary = {
    id: "fleet-1",
    name: "My fleet",
    apiTokenVersion: 1,
    storage: {
      status: "provisioning",
      bucket: null,
      endpoint: null,
    },
    presenceAvailable: true,
    nodes: [],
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
