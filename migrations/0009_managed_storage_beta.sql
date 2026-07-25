PRAGMA foreign_keys = ON;

-- A cohort ceiling bounds the number of direct-credential fleets admitted to
-- the private beta. It is an exposure control, not a per-user R2 quota.
CREATE TABLE managed_storage_beta_admissions (
    user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    admitted_at INTEGER NOT NULL
);

-- Preserve access for fleets admitted before the ceiling existed.
INSERT INTO managed_storage_beta_admissions (user_id, admitted_at)
SELECT owner_user_id, created_at
  FROM fleets;
