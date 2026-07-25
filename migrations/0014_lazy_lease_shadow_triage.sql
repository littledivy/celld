PRAGMA foreign_keys = ON;

-- Advisory canary evidence only. These rows must never participate in lease,
-- ownership, routing, fencing, or serving decisions.
CREATE TABLE lazy_lease_shadow_events (
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    installation_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    node_session_id TEXT NOT NULL,
    sequence INTEGER NOT NULL CHECK (sequence > 0),
    observed_at INTEGER NOT NULL,
    snapshot_json TEXT NOT NULL,
    expected_json TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'corpus_added')),
    corpus_case TEXT,
    triaged_at INTEGER,
    triaged_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    PRIMARY KEY (fleet_id, node_session_id, sequence),
    CHECK (
        (status = 'pending' AND corpus_case IS NULL AND triaged_at IS NULL AND triaged_by IS NULL)
        OR
        (status = 'corpus_added' AND corpus_case IS NOT NULL
          AND triaged_at IS NOT NULL)
    )
);

CREATE INDEX lazy_lease_shadow_events_status_time
    ON lazy_lease_shadow_events(status, observed_at DESC);

-- A nonzero value means the runtime's bounded replay buffer overflowed. The
-- soak cannot complete until the affected session is investigated, even if
-- individual older events happened to reach CMCP before they were evicted.
CREATE TABLE lazy_lease_shadow_gaps (
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    environment_id TEXT NOT NULL REFERENCES environments(id) ON DELETE CASCADE,
    installation_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
    node_session_id TEXT NOT NULL,
    dropped_count INTEGER NOT NULL CHECK (dropped_count > 0),
    first_observed_at INTEGER NOT NULL,
    last_observed_at INTEGER NOT NULL,
    status TEXT NOT NULL DEFAULT 'open'
        CHECK (status IN ('open', 'session_invalidated')),
    replacement_node_session_id TEXT,
    resolved_at INTEGER,
    resolved_by TEXT REFERENCES users(id) ON DELETE SET NULL,
    PRIMARY KEY (fleet_id, node_session_id),
    CHECK (
        (status = 'open' AND replacement_node_session_id IS NULL
          AND resolved_at IS NULL AND resolved_by IS NULL)
        OR
        (status = 'session_invalidated' AND replacement_node_session_id IS NOT NULL
          AND resolved_at IS NOT NULL)
    )
);

CREATE INDEX lazy_lease_shadow_gaps_status_time
    ON lazy_lease_shadow_gaps(status, last_observed_at DESC);
