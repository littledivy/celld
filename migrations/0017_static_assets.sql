PRAGMA foreign_keys = ON;

-- Asset deployments must never be published to an environment containing an
-- enrolled runtime that cannot understand their manifest. Presence refreshes
-- this list on every connection. Old installations remain an explicit gate
-- until upgraded or revoked.
ALTER TABLE instances ADD COLUMN capabilities_json TEXT NOT NULL DEFAULT '[]';

CREATE TABLE asset_upload_sessions (
    id TEXT PRIMARY KEY,
    environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    created_by_user_id TEXT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    script_name TEXT NOT NULL,
    manifest_json TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('open', 'complete', 'consumed')),
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE INDEX asset_upload_sessions_environment_expires
    ON asset_upload_sessions(environment_id, expires_at);

CREATE TABLE asset_upload_blobs (
    session_id TEXT NOT NULL REFERENCES asset_upload_sessions(id) ON DELETE CASCADE,
    wrangler_hash TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    content_type TEXT,
    sha256 TEXT,
    artifact_key TEXT,
    uploaded_at INTEGER,
    PRIMARY KEY (session_id, wrangler_hash)
);

CREATE TABLE asset_blobs (
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    wrangler_hash TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    content_type TEXT,
    sha256 TEXT NOT NULL,
    durable_at INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL,
    PRIMARY KEY (fleet_id, wrangler_hash)
);

ALTER TABLE deployments ADD COLUMN asset_session_id TEXT
    REFERENCES asset_upload_sessions(id) ON DELETE SET NULL;
ALTER TABLE deployments ADD COLUMN asset_index_artifact_key TEXT;
ALTER TABLE deployments ADD COLUMN asset_index_sha256 TEXT;
ALTER TABLE deployments ADD COLUMN asset_file_count INTEGER;
ALTER TABLE deployments ADD COLUMN asset_total_bytes INTEGER;
ALTER TABLE deployments ADD COLUMN artifact_state TEXT NOT NULL DEFAULT 'ready'
    CHECK (artifact_state IN ('preparing', 'ready'));

CREATE TABLE deployment_asset_blobs (
    deployment_id TEXT NOT NULL REFERENCES deployments(id) ON DELETE CASCADE,
    sha256 TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    artifact_key TEXT,
    PRIMARY KEY (deployment_id, sha256)
);

CREATE INDEX deployment_asset_blobs_deployment
    ON deployment_asset_blobs(deployment_id);
