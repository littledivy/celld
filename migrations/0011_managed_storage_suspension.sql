PRAGMA foreign_keys = ON;

-- A soft suspension is a CMCP provisioning hold, not a storage-path authority.
-- Existing bucket credentials keep working so delayed provider observations
-- cannot turn a control-plane action into a fleet outage.
ALTER TABLE fleets ADD COLUMN storage_suspended_at INTEGER;
ALTER TABLE fleets ADD COLUMN storage_suspension_reason TEXT
    CHECK (
        storage_suspension_reason IS NULL OR
        storage_suspension_reason IN (
            'usage_review',
            'billing_review',
            'provider_incident',
            'manual_safety_hold'
        )
    );
ALTER TABLE fleets ADD COLUMN storage_policy_version INTEGER NOT NULL DEFAULT 0
    CHECK (storage_policy_version >= 0);
