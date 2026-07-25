PRAGMA foreign_keys = ON;

-- Export operations contain lifecycle metadata only. The temporary R2
-- credential is staged in the isolated provisioner Durable Object and is
-- erased on acknowledgement or expiry.
CREATE TABLE managed_storage_exports (
    id TEXT PRIMARY KEY,
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    requested_by_user_id TEXT REFERENCES users(id) ON DELETE SET NULL,
    status TEXT NOT NULL
        CHECK (status IN ('pending', 'delivered', 'acknowledged', 'expired', 'failed')),
    requested_at INTEGER NOT NULL,
    delivered_at INTEGER,
    acknowledged_at INTEGER,
    expires_at INTEGER NOT NULL,
    error TEXT
);

-- Failed provider attempts retain the same operation ID for safe retry. A
-- fleet can mint a new operation only after acknowledgement or expiry.
CREATE UNIQUE INDEX managed_storage_exports_one_live
    ON managed_storage_exports(fleet_id)
    WHERE status IN ('pending', 'delivered', 'failed');

CREATE INDEX managed_storage_exports_fleet_requested
    ON managed_storage_exports(fleet_id, requested_at DESC);
