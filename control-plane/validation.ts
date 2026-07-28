const ENVIRONMENT_PATTERN = /^[a-z][a-z0-9-]{0,31}$/;

export function normalizeEnvironment(value: unknown): string | null {
  const environment = value === undefined || value === null || value === ""
    ? "prod"
    : stringValue(value, 32);
  return environment && ENVIRONMENT_PATTERN.test(environment) ? environment : null;
}

function stringValue(value: unknown, maxLength: number): string | null {
  if (typeof value !== "string") return null;
  const result = value.trim();
  return result && result.length <= maxLength ? result : null;
}
