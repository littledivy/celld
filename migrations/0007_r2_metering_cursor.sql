PRAGMA foreign_keys = ON;

-- The recent lookback catches normal provider delay. This cursor separately
-- retains the oldest unconfirmed hour so a scheduler or provider outage
-- longer than that lookback cannot silently create an accounting hole.
CREATE TABLE r2_metering_state (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    next_window_start INTEGER NOT NULL CHECK (next_window_start >= 0),
    latest_closed_window_end INTEGER NOT NULL
        CHECK (latest_closed_window_end >= next_window_start),
    last_run_id TEXT REFERENCES r2_metering_runs(id) ON DELETE SET NULL,
    last_status TEXT NOT NULL
        CHECK (last_status IN ('succeeded', 'partial', 'failed')),
    updated_at INTEGER NOT NULL
);
