PRAGMA foreign_keys = ON;

CREATE TABLE fleets (
    id TEXT PRIMARY KEY,
    owner_user_id TEXT NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE environments (
    id TEXT PRIMARY KEY,
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    slug TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (fleet_id, slug)
);

CREATE TABLE instance_claims (
    id TEXT PRIMARY KEY,
    device_code_hash TEXT NOT NULL UNIQUE,
    browser_code_hash TEXT NOT NULL UNIQUE,
    instance_id TEXT NOT NULL,
    instance_name TEXT,
    requested_environment TEXT NOT NULL,
    version TEXT,
    platform TEXT,
    status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'consumed')),
    user_id TEXT REFERENCES users(id) ON DELETE SET NULL,
    fleet_id TEXT REFERENCES fleets(id) ON DELETE CASCADE,
    environment_id TEXT REFERENCES environments(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    approved_at INTEGER,
    consumed_at INTEGER
);

CREATE INDEX instance_claims_expiry ON instance_claims(expires_at);
CREATE INDEX instance_claims_instance ON instance_claims(instance_id);

CREATE TABLE instances (
    id TEXT PRIMARY KEY,
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    name TEXT,
    version TEXT,
    platform TEXT,
    token_hash TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    connected_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL
);

CREATE INDEX instances_fleet ON instances(fleet_id);
CREATE INDEX instances_environment ON instances(environment_id);
