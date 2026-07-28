PRAGMA foreign_keys = ON;

-- The operator console and its backends are gone: usage alerts and their
-- acknowledgement, the product funnel, lazy-lease shadow triage, and hard
-- containment. Nothing reads or writes these tables any more.
--
-- This is irreversible. The rows are product analytics and advisory canary
-- evidence; none of them ever participated in a lease, ownership, fencing,
-- routing, billing, or serving decision, so no authority is lost with them.

DROP INDEX IF EXISTS product_funnel_events_stage_time;
DROP INDEX IF EXISTS product_funnel_events_fleet_time;
DROP TABLE IF EXISTS product_funnel_events;

DROP INDEX IF EXISTS r2_usage_alerts_status_time;
DROP INDEX IF EXISTS r2_usage_alerts_fleet_time;
DROP TABLE IF EXISTS r2_usage_alerts;

DROP INDEX IF EXISTS lazy_lease_shadow_events_status_time;
DROP TABLE IF EXISTS lazy_lease_shadow_events;
DROP INDEX IF EXISTS lazy_lease_shadow_gaps_status_time;
DROP TABLE IF EXISTS lazy_lease_shadow_gaps;

-- Child first: containment credentials reference containments.
DROP INDEX IF EXISTS managed_storage_containment_progress;
DROP TABLE IF EXISTS managed_storage_containment_credentials;
DROP TABLE IF EXISTS managed_storage_containments;
DROP INDEX IF EXISTS fleets_storage_containment_operation;

-- fleets.storage_containment_status, storage_containment_id, and
-- storage_contained_at are dead but stay. SQLite cannot DROP COLUMN a column
-- carrying a CHECK constraint, so removing them means rebuilding `fleets` and
-- every foreign key pointing at it. That risk buys nothing: the columns keep
-- their 'none'/NULL defaults and no code reads them.
