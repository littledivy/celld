PRAGMA foreign_keys = ON;

ALTER TABLE instances ADD COLUMN pending_credential_id TEXT;
ALTER TABLE instances ADD COLUMN pending_token_hash TEXT;
ALTER TABLE instances ADD COLUMN rotation_operation_id TEXT;
ALTER TABLE instances ADD COLUMN rotation_started_at INTEGER;
ALTER TABLE instances ADD COLUMN rotation_delivered_at INTEGER;
ALTER TABLE instances ADD COLUMN rotation_cleanup_started_at INTEGER;
ALTER TABLE instances ADD COLUMN credential_error TEXT;
ALTER TABLE instances ADD COLUMN last_credential_handoff_id TEXT;

-- Initial enrollment has the same ambiguous-response boundary as rotation.
-- Cleanup may claim a staged handoff only before celld has attempted to fetch
-- it. Once delivery starts, time alone can never prove the credential was not
-- durably saved locally.
ALTER TABLE instance_claims ADD COLUMN credential_delivery_started_at INTEGER;
ALTER TABLE instance_claims ADD COLUMN provisioning_cleanup_started_at INTEGER;
ALTER TABLE instance_claims ADD COLUMN provisioning_cleanup_completed_at INTEGER;

CREATE UNIQUE INDEX instances_rotation_operation
    ON instances(rotation_operation_id)
    WHERE rotation_operation_id IS NOT NULL;

CREATE UNIQUE INDEX instances_pending_token_hash
    ON instances(pending_token_hash)
    WHERE pending_token_hash IS NOT NULL;

CREATE UNIQUE INDEX instances_pending_credential
    ON instances(pending_credential_id)
    WHERE pending_credential_id IS NOT NULL;

CREATE INDEX instance_claims_abandoned_provisioning
    ON instance_claims(status, approved_at)
    WHERE status = 'approved'
      AND credential_delivery_started_at IS NULL
      AND provisioning_cleanup_completed_at IS NULL;
