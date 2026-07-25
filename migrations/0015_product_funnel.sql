PRAGMA foreign_keys = ON;

-- Product analytics only. These rows are deliberately outside every runtime,
-- storage, ownership, fencing, routing, and billing decision.
CREATE TABLE product_funnel_events (
    id TEXT PRIMARY KEY,
    stage TEXT NOT NULL CHECK (
        stage IN (
            'managed_start',
            'enrollment',
            'second_local_node',
            'first_deploy',
            'first_durable_cell',
            'allowance_pressure',
            'paid'
        )
    ),
    subject_kind TEXT NOT NULL CHECK (subject_kind IN ('installation', 'fleet')),
    subject_id TEXT NOT NULL,
    fleet_id TEXT REFERENCES fleets(id) ON DELETE CASCADE,
    installation_id TEXT,
    source TEXT NOT NULL,
    source_event_id TEXT,
    occurred_at INTEGER NOT NULL,
    recorded_at INTEGER NOT NULL,
    UNIQUE (stage, subject_kind, subject_id),
    CHECK (
        (
            subject_kind = 'installation'
            AND installation_id = subject_id
            AND stage IN ('managed_start', 'enrollment')
        )
        OR
        (
            subject_kind = 'fleet'
            AND fleet_id = subject_id
            AND installation_id IS NULL
            AND stage IN (
                'second_local_node',
                'first_deploy',
                'first_durable_cell',
                'allowance_pressure',
                'paid'
            )
        )
    ),
    CHECK (stage != 'enrollment' OR fleet_id IS NOT NULL)
);

CREATE INDEX product_funnel_events_stage_time
    ON product_funnel_events(stage, occurred_at);
CREATE INDEX product_funnel_events_fleet_time
    ON product_funnel_events(fleet_id, occurred_at)
    WHERE fleet_id IS NOT NULL;

-- Backfill only facts already represented durably. Presence-based stages are
-- intentionally not inferred from historical installations or activity.
INSERT OR IGNORE INTO product_funnel_events (
    id, stage, subject_kind, subject_id, fleet_id, installation_id,
    source, source_event_id, occurred_at, recorded_at
)
SELECT
    'managed_start:installation:' || instance_id,
    'managed_start',
    'installation',
    instance_id,
    NULL,
    instance_id,
    'migration_instance_claim',
    NULL,
    MIN(created_at),
    MIN(created_at)
FROM instance_claims
GROUP BY instance_id;

INSERT OR IGNORE INTO product_funnel_events (
    id, stage, subject_kind, subject_id, fleet_id, installation_id,
    source, source_event_id, occurred_at, recorded_at
)
SELECT
    'enrollment:installation:' || id,
    'enrollment',
    'installation',
    id,
    fleet_id,
    id,
    'migration_instance',
    id,
    connected_at,
    connected_at
FROM instances;

INSERT OR IGNORE INTO product_funnel_events (
    id, stage, subject_kind, subject_id, fleet_id, installation_id,
    source, source_event_id, occurred_at, recorded_at
)
SELECT
    'first_deploy:fleet:' || environments.fleet_id,
    'first_deploy',
    'fleet',
    environments.fleet_id,
    environments.fleet_id,
    NULL,
    'migration_deployment',
    NULL,
    MIN(deployments.created_at),
    MIN(deployments.created_at)
FROM deployments
JOIN environments ON environments.id = deployments.environment_id
GROUP BY environments.fleet_id;

INSERT OR IGNORE INTO product_funnel_events (
    id, stage, subject_kind, subject_id, fleet_id, installation_id,
    source, source_event_id, occurred_at, recorded_at
)
SELECT
    'allowance_pressure:fleet:' || fleet_id,
    'allowance_pressure',
    'fleet',
    fleet_id,
    fleet_id,
    NULL,
    'migration_usage_alert',
    NULL,
    MIN(first_observed_at),
    MIN(first_observed_at)
FROM r2_usage_alerts
WHERE kind != 'unclassified'
GROUP BY fleet_id;
