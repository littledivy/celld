PRAGMA foreign_keys = ON;

CREATE TABLE r2_usage_alerts (
    id TEXT PRIMARY KEY,
    fleet_id TEXT NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    window_start INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (
        kind IN ('class_a_hourly', 'class_b_hourly', 'stored_bytes', 'unclassified')
    ),
    observed_value INTEGER NOT NULL CHECK (observed_value >= 0),
    threshold INTEGER NOT NULL CHECK (threshold >= 0),
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'acknowledged')),
    first_observed_at INTEGER NOT NULL,
    last_observed_at INTEGER NOT NULL
);

CREATE INDEX r2_usage_alerts_status_time
    ON r2_usage_alerts(status, last_observed_at DESC);
CREATE INDEX r2_usage_alerts_fleet_time
    ON r2_usage_alerts(fleet_id, last_observed_at DESC);
