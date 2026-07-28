PRAGMA foreign_keys = ON;

-- An environment is one fleet application. Script names remain deployment
-- metadata, but no longer partition several independently current apps.
ALTER TABLE environments ADD COLUMN current_deployment_id TEXT;

-- Preserve the application operators were most recently serving before this
-- invariant became explicit. Failed and merely queued uploads never become
-- current.
UPDATE environments
   SET current_deployment_id = (
       SELECT deployments.id
         FROM deployments
        WHERE deployments.environment_id = environments.id
          AND deployments.status = 'deployed'
        ORDER BY deployments.completed_at DESC, deployments.created_at DESC
        LIMIT 1
   );

CREATE INDEX environments_current_deployment
    ON environments(current_deployment_id);
