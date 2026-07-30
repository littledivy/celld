const releaseTargets = [
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "aarch64-unknown-linux-gnu",
  "x86_64-unknown-linux-gnu",
] as const;

export type ReleaseTarget = (typeof releaseTargets)[number];
export type ReleaseComponent = "celld" | "litestream";
const releaseDocuments = [
  "LICENSE",
  "LITESTREAM_LICENSE",
  "third-party-notices.md",
  "SECURITY.md",
  "support.md",
  "limitations.md",
] as const;

interface ReleaseArtifact {
  component: ReleaseComponent;
  target: ReleaseTarget;
  name: string;
  url: string;
  sha256: string;
  size: number;
}

interface ReleaseDocument {
  name: (typeof releaseDocuments)[number];
  url: string;
  sha256: string;
  size: number;
}

export interface ReleaseManifest {
  schema: 3;
  commit: string;
  published_at: string;
  artifacts: ReleaseArtifact[];
  documents: ReleaseDocument[];
}

export function validateCommit(commit: string): string {
  if (!/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(commit)) {
    throw new Error(`invalid commit SHA: ${commit}`);
  }
  return commit;
}

export async function createReleaseFiles(
  directory: string,
  commit: string,
  publishedAt = new Date().toISOString(),
): Promise<ReleaseManifest> {
  validateCommit(commit);
  const artifacts: ReleaseArtifact[] = [];
  const documents: ReleaseDocument[] = [];

  for (const component of ["celld", "litestream"] as const) {
    for (const target of releaseTargets) {
      const name = `${component}-${target}.gz`;
      const bytes = await Deno.readFile(`${directory}/${name}`);
      const digest = await crypto.subtle.digest("SHA-256", bytes);
      artifacts.push({
        component,
        target,
        name,
        url: `https://celld.dev/releases/${commit}/${name}`,
        sha256: hex(new Uint8Array(digest)),
        size: bytes.byteLength,
      });
    }
  }

  for (const name of releaseDocuments) {
    const bytes = await Deno.readFile(`${directory}/${name}`);
    const digest = await crypto.subtle.digest("SHA-256", bytes);
    documents.push({
      name,
      url: `https://celld.dev/releases/${commit}/${name}`,
      sha256: hex(new Uint8Array(digest)),
      size: bytes.byteLength,
    });
  }

  const manifest: ReleaseManifest = {
    schema: 3,
    commit,
    published_at: publishedAt,
    artifacts,
    documents,
  };
  const checksums = [
    ...artifacts.map((artifact) => `${artifact.sha256}  ${artifact.name}`),
    ...documents.map((document) => `${document.sha256}  ${document.name}`),
  ].join("\n") + "\n";
  await Deno.writeTextFile(`${directory}/SHA256SUMS`, checksums);
  await Deno.writeTextFile(
    `${directory}/release.json`,
    `${JSON.stringify(manifest, null, 2)}\n`,
  );
  return manifest;
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

if (import.meta.main) {
  if (Deno.args.length !== 2) {
    console.error("usage: release_manifest.ts <artifact-directory> <commit-sha>");
    Deno.exit(2);
  }
  await createReleaseFiles(Deno.args[0], Deno.args[1]);
}
