PRAGMA foreign_keys = ON;

-- Analytics attribution must remain one bucket to one fleet. R2 bucket names
-- are account-global, but retain the invariant in D1 as well.
CREATE UNIQUE INDEX fleets_bucket_name_unique
    ON fleets(bucket_name)
    WHERE bucket_name IS NOT NULL;

CREATE TABLE r2_usage_windows (
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    window_start INTEGER NOT NULL,
    window_end INTEGER NOT NULL,
    class_a_operations INTEGER NOT NULL DEFAULT 0 CHECK (class_a_operations >= 0),
    class_b_operations INTEGER NOT NULL DEFAULT 0 CHECK (class_b_operations >= 0),
    free_operations INTEGER NOT NULL DEFAULT 0 CHECK (free_operations >= 0),
    unclassified_operations INTEGER NOT NULL DEFAULT 0
        CHECK (unclassified_operations >= 0),
    payload_bytes INTEGER NOT NULL DEFAULT 0 CHECK (payload_bytes >= 0),
    metadata_bytes INTEGER NOT NULL DEFAULT 0 CHECK (metadata_bytes >= 0),
    object_count INTEGER NOT NULL DEFAULT 0 CHECK (object_count >= 0),
    upload_count INTEGER NOT NULL DEFAULT 0 CHECK (upload_count >= 0),
    observed_at INTEGER NOT NULL,
    PRIMARY KEY (fleet_id, window_start),
    CHECK (window_end > window_start)
);

CREATE INDEX r2_usage_windows_time
    ON r2_usage_windows(window_start, window_end);

-- Keep the provider dimensions, rather than only the current billing
-- classification, so a corrected rate card can replay old windows.
CREATE TABLE r2_usage_actions (
    fleet_id TEXT NOT NULL,
    window_start INTEGER NOT NULL,
    action_type TEXT NOT NULL,
    action_status TEXT NOT NULL,
    requests INTEGER NOT NULL CHECK (requests >= 0),
    PRIMARY KEY (fleet_id, window_start, action_type, action_status),
    FOREIGN KEY (fleet_id, window_start)
        REFERENCES r2_usage_windows(fleet_id, window_start)
        ON DELETE CASCADE
);

CREATE TABLE r2_metering_runs (
    id TEXT PRIMARY KEY,
    started_at INTEGER NOT NULL,
    completed_at INTEGER,
    first_window_start INTEGER NOT NULL,
    last_window_end INTEGER NOT NULL,
    windows_attempted INTEGER NOT NULL CHECK (windows_attempted >= 0),
    windows_succeeded INTEGER NOT NULL DEFAULT 0 CHECK (windows_succeeded >= 0),
    status TEXT NOT NULL CHECK (status IN ('running', 'succeeded', 'partial', 'failed')),
    error TEXT
);

CREATE INDEX r2_metering_runs_started
    ON r2_metering_runs(started_at DESC);
