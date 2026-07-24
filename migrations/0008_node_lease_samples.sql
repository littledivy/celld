PRAGMA foreign_keys = ON;

-- Advisory operational history only. Bucket node leases and cell ownership
-- remain the sole authority; these cumulative samples are for cost and
-- diagnostics and may be delayed or missing.
CREATE TABLE node_lease_samples (
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    installation_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    node_session_id TEXT NOT NULL,
    window_start INTEGER NOT NULL,
    window_end INTEGER NOT NULL CHECK (window_end > window_start),
    reported_active INTEGER NOT NULL CHECK (reported_active IN (0, 1)),
    reported_active_cells INTEGER NOT NULL
        CHECK (reported_active_cells >= 0),
    lease_active_ms INTEGER NOT NULL CHECK (lease_active_ms >= 0),
    class_a_writes INTEGER NOT NULL CHECK (class_a_writes >= 0),
    class_b_reads INTEGER NOT NULL CHECK (class_b_reads >= 0),
    observed_at INTEGER NOT NULL,
    PRIMARY KEY (fleet_id, node_session_id, window_start)
);

CREATE INDEX node_lease_samples_fleet_time
    ON node_lease_samples(fleet_id, window_start DESC);
