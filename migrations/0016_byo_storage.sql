PRAGMA foreign_keys = ON;

ALTER TABLE fleets ADD COLUMN storage_origin TEXT NOT NULL DEFAULT 'managed_r2'
    CHECK (storage_origin IN ('managed_r2', 'byo'));

ALTER TABLE instance_claims ADD COLUMN storage_origin TEXT NOT NULL DEFAULT 'managed_r2'
    CHECK (storage_origin IN ('managed_r2', 'byo'));
ALTER TABLE instance_claims ADD COLUMN requested_bucket TEXT;
ALTER TABLE instance_claims ADD COLUMN requested_endpoint TEXT;
ALTER TABLE instance_claims ADD COLUMN requested_region TEXT;
