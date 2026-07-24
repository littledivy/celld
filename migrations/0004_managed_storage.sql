PRAGMA foreign_keys = ON;

ALTER TABLE fleets ADD COLUMN storage_status TEXT NOT NULL DEFAULT 'pending'
    CHECK (storage_status IN ('pending', 'provisioning', 'ready', 'failed', 'suspended'));
ALTER TABLE fleets ADD COLUMN bucket_name TEXT;
ALTER TABLE fleets ADD COLUMN bucket_endpoint TEXT;
ALTER TABLE fleets ADD COLUMN bucket_region TEXT;
ALTER TABLE fleets ADD COLUMN provisioning_operation_id TEXT;
ALTER TABLE fleets ADD COLUMN provisioning_attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE fleets ADD COLUMN provisioning_error TEXT;
ALTER TABLE fleets ADD COLUMN provisioned_at INTEGER;

ALTER TABLE instances ADD COLUMN credential_id TEXT;
ALTER TABLE instances ADD COLUMN credential_status TEXT NOT NULL DEFAULT 'active'
    CHECK (credential_status IN ('active', 'rotating', 'revoked'));
ALTER TABLE instances ADD COLUMN credential_version INTEGER NOT NULL DEFAULT 1;
ALTER TABLE instances ADD COLUMN rotated_at INTEGER;
ALTER TABLE instances ADD COLUMN revoked_at INTEGER;

CREATE TABLE provisioning_attempts (
    id TEXT PRIMARY KEY,
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    installation_id TEXT REFERENCES instances(id) ON DELETE SET NULL,
    operation_id TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('started', 'succeeded', 'failed')),
    error TEXT,
    created_at INTEGER NOT NULL,
    completed_at INTEGER,
    UNIQUE (operation_id)
);

CREATE INDEX provisioning_attempts_fleet_created
    ON provisioning_attempts(fleet_id, created_at DESC);

CREATE TABLE audit_events (
    id TEXT PRIMARY KEY,
    fleet_id TEXT REFERENCES fleets(id) ON DELETE CASCADE,
    installation_id TEXT REFERENCES instances(id) ON DELETE SET NULL,
    actor_user_id TEXT REFERENCES users(id) ON DELETE SET NULL,
    event TEXT NOT NULL,
    details_json TEXT NOT NULL DEFAULT '{}',
    created_at INTEGER NOT NULL
);

CREATE INDEX audit_events_fleet_created
    ON audit_events(fleet_id, created_at DESC);
