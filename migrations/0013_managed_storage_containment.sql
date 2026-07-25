PRAGMA foreign_keys = ON;

-- Hard containment is a separate, human-confirmed provider operation. It does
-- not overload storage_status because a soft suspension and provider
-- revocation have different failure and recovery semantics.
ALTER TABLE fleets ADD COLUMN storage_containment_status TEXT NOT NULL DEFAULT 'none'
    CHECK (storage_containment_status IN ('none', 'in_progress', 'contained'));
ALTER TABLE fleets ADD COLUMN storage_containment_id TEXT;
ALTER TABLE fleets ADD COLUMN storage_contained_at INTEGER;

CREATE TABLE managed_storage_containments (
    id TEXT PRIMARY KEY,
    fleet_id TEXT NOT NULL UNIQUE REFERENCES fleets(id) ON DELETE CASCADE,
    requested_by_user_id TEXT REFERENCES users(id) ON DELETE SET NULL,
    reason TEXT NOT NULL CHECK (
        reason IN (
            'confirmed_credential_compromise',
            'provider_security_incident',
            'approved_billing_containment'
        )
    ),
    export_disposition TEXT NOT NULL CHECK (
        export_disposition IN ('acknowledged_export', 'immediate_security_override')
    ),
    status TEXT NOT NULL
        CHECK (status IN ('pending', 'in_progress', 'partial', 'complete')),
    credential_count INTEGER NOT NULL CHECK (credential_count > 0),
    revoked_count INTEGER NOT NULL DEFAULT 0 CHECK (revoked_count >= 0),
    failed_count INTEGER NOT NULL DEFAULT 0 CHECK (failed_count >= 0),
    requested_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    completed_at INTEGER,
    last_error TEXT
);

CREATE TABLE managed_storage_containment_credentials (
    id TEXT PRIMARY KEY,
    containment_id TEXT NOT NULL
        REFERENCES managed_storage_containments(id) ON DELETE CASCADE,
    installation_id TEXT NOT NULL REFERENCES instances(id) ON DELETE RESTRICT,
    credential_id TEXT NOT NULL,
    credential_kind TEXT NOT NULL CHECK (credential_kind IN ('active', 'pending')),
    operation_id TEXT UNIQUE,
    status TEXT NOT NULL
        CHECK (status IN ('pending', 'revoking', 'revoked', 'failed')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    attempt_started_at INTEGER,
    completed_at INTEGER,
    error TEXT,
    UNIQUE (containment_id, credential_id)
);

CREATE INDEX managed_storage_containment_progress
    ON managed_storage_containment_credentials(containment_id, status, installation_id);

CREATE UNIQUE INDEX fleets_storage_containment_operation
    ON fleets(storage_containment_id)
    WHERE storage_containment_id IS NOT NULL;
