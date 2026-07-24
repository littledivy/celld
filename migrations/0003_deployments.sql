PRAGMA foreign_keys = ON;

ALTER TABLE fleets ADD COLUMN api_token_version INTEGER NOT NULL DEFAULT 1;

CREATE TABLE deployments (
    id TEXT PRIMARY KEY,
    environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    created_by_user_id TEXT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    script_name TEXT NOT NULL,
    version TEXT NOT NULL,
    status TEXT NOT NULL CHECK (
        status IN ('queued', 'applying', 'deployed', 'failed')
    ),
    manifest_json TEXT NOT NULL,
    pointer_json TEXT NOT NULL,
    wrangler_metadata_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    completed_at INTEGER,
    claimed_by_instance_id TEXT REFERENCES instances(id) ON DELETE SET NULL,
    lease_expires_at INTEGER,
    error TEXT,
    UNIQUE (environment_id, script_name, version)
);

CREATE INDEX deployments_environment_created
    ON deployments(environment_id, created_at DESC);
CREATE INDEX deployments_queue
    ON deployments(environment_id, status, created_at);

CREATE TABLE deployment_modules (
    id TEXT PRIMARY KEY,
    deployment_id TEXT NOT NULL REFERENCES deployments(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    content_type TEXT,
    artifact_key TEXT NOT NULL UNIQUE,
    bytes INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    UNIQUE (deployment_id, name)
);

CREATE INDEX deployment_modules_deployment ON deployment_modules(deployment_id);
