// The in-process S3 fixture the black-box suites share: enough of the
// S3 API for celld's object_store client — conditional puts, ranged
// gets, user metadata, listing — plus the fault hooks the durability
// tests turn. Extracted from celld.ts so other harnesses (the
// telemetry export tests) can drive celld against it too.

export interface StoredObject {
  body: Uint8Array;
  etag: string;
  mtime: Date;
  metadata: Record<string, string>;
}

interface MultipartUpload {
  key: string;
  metadata: Record<string, string>;
  parts: Map<number, { body: Uint8Array; etag: string }>;
}

function userMetadata(headers: Headers): Record<string, string> {
  return Object.fromEntries(
    [...headers.entries()].filter(([name]) => name.startsWith("x-amz-meta-")),
  );
}

function objectHeaders(object: StoredObject): Record<string, string> {
  return {
    ETag: object.etag,
    "Content-Length": String(object.body.length),
    "Last-Modified": object.mtime.toUTCString(),
    ...object.metadata,
  };
}

export interface NodeLeaseWriteObservation {
  key: string;
  attemptedAtMs: number;
  expiresMs: number | null;
  committedAtMs: number | null;
  completedAtMs: number | null;
  responseStatus: number | null;
  error: string | null;
}

export function nodeLeaseTraceCoversWindow(
  writes: readonly NodeLeaseWriteObservation[],
  startedAtMs: number,
  endedAtMs: number,
): boolean {
  const intervals = writes
    .filter((write) => write.committedAtMs !== null && write.expiresMs !== null)
    .map((write) => ({
      committedAtMs: write.committedAtMs!,
      expiresMs: write.expiresMs!,
    }))
    .sort((left, right) => left.committedAtMs - right.committedAtMs);
  let coveredUntil = startedAtMs;
  for (const interval of intervals) {
    if (interval.expiresMs <= coveredUntil) continue;
    if (interval.committedAtMs > coveredUntil) return false;
    coveredUntil = Math.max(coveredUntil, interval.expiresMs);
    if (coveredUntil > endedAtMs) return true;
  }
  return coveredUntil > endedAtMs;
}

function rangeResponse(
  body: Uint8Array,
  rangeHeader: string,
  headers: Record<string, string>,
): Response | null {
  // ltx opens LTX objects with ranged reads; object_store requires a real
  // 206 with Content-Range, not a 200 with the whole body.
  const m = /^bytes=(\d+)?-(\d+)?$/.exec(rangeHeader);
  if (!m || (m[1] === undefined && m[2] === undefined)) return null;
  let start: number;
  let end: number;
  if (m[1] === undefined) {
    start = Math.max(0, body.length - Number(m[2]));
    end = body.length - 1;
  } else {
    start = Number(m[1]);
    end = m[2] === undefined ? body.length - 1 : Math.min(Number(m[2]), body.length - 1);
  }
  if (start > end || start >= body.length) {
    return new Response(null, {
      status: 416,
      headers: { "Content-Range": `bytes */${body.length}` },
    });
  }
  const slice = body.slice(start, end + 1);
  return new Response(slice.buffer as ArrayBuffer, {
    status: 206,
    headers: {
      ...headers,
      "Content-Range": `bytes ${start}-${end}/${body.length}`,
      "Content-Length": String(slice.length),
    },
  });
}

export class S3Fixture {
  readonly objects = new Map<string, StoredObject>();
  readonly preconditions: Array<{
    key: string;
    ifMatch: string | null;
    ifNoneMatch: string | null;
  }> = [];
  readonly requests: Array<{ method: string; key: string }> = [];
  readonly nodeLeaseWrites: NodeLeaseWriteObservation[] = [];
  readonly signedAccessKeys = new Set<string>();
  readonly multipartUploads = new Map<string, MultipartUpload>();
  readonly server: Deno.HttpServer;
  failAfterCommitKey: string | null = null;
  delayedGet: { key: string; milliseconds: number } | null = null;
  stallNodeLeaseWrites = false;
  /// Hold wake-entry writes open so a caller waiting on one can be observed
  /// waiting. Released writes go on to succeed normally.
  stallWakeWrites = false;
  /// Reject replica writes, so a cell's epoch prefix stays empty however hard
  /// the replicator tries -- the state of a cell the watcher never registered.
  failReplicaWrites = false;
  /// Hold replica writes open after the request body arrives. This exposes the
  /// interval in which the cell has committed a write but cannot release it.
  stallReplicaWrites = false;
  /// Reject replica reads: a restore that cannot fetch its LTX objects must
  /// surface a failure instead of wedging or fabricating empty state.
  failReplicaReads = false;
  /// Hang replica reads instead of answering them. A store that stops
  /// answering cannot be distinguished from a slow one by retrying, so the
  /// caller needs a deadline of its own. Release with
  /// `releaseStalledReplicaReads`.
  stallReplicaReads = false;
  /// Accept `If-Match` / `If-None-Match` and then ignore them: every write
  /// applies and answers a fresh etag. This is DigitalOcean Spaces
  /// (denoland/celld#137), the failure the conformance probe exists for --
  /// the store never refuses, so two nodes can hold one lease.
  ignoreWritePreconditions = false;
  /// Answer a server error where a clean 412 is owed. celld reads any
  /// non-precondition failure as "may have committed" and reconciles, so this
  /// is the shape that produces a self-fence loop. Writes that owe no
  /// rejection still apply, so a probe reaches the rejection steps.
  failWritePreconditions = false;
  requiredSignedAccessKey: string | null = null;
  requiredSignedSessionToken: string | null = null;
  readonly stalledNodeLeaseWrites: Array<() => void> = [];
  readonly stalledWakeWrites: Array<() => void> = [];
  readonly stalledReplicaWrites: Array<() => void> = [];
  readonly stalledReplicaReads: Array<() => void> = [];
  #etag = 1;
  #upload = 1;

  constructor() {
    this.server = Deno.serve(
      { hostname: "127.0.0.1", port: 0, onListen() {} },
      (request) => this.fetch(request),
    );
  }

  origin(): string {
    const address = this.server.addr as Deno.NetAddr;
    return `http://${address.hostname}:${address.port}`;
  }

  seed(key: string, value: unknown): void {
    this.objects.set(key, {
      body: new TextEncoder().encode(JSON.stringify(value)),
      etag: `"seed-${this.#etag++}"`,
      mtime: new Date(),
      metadata: {},
    });
  }

  putText(key: string, value: string): void {
    this.objects.set(key, {
      body: new TextEncoder().encode(value),
      etag: `"seed-${this.#etag++}"`,
      mtime: new Date(),
      metadata: {},
    });
  }

  putBytes(key: string, body: Uint8Array): void {
    this.objects.set(key, {
      body,
      etag: `"seed-${this.#etag++}"`,
      mtime: new Date(),
      metadata: {},
    });
  }

  read(key: string): Record<string, unknown> {
    const object = this.objects.get(key);
    if (!object) throw new Error(`missing ${key}`);
    return JSON.parse(new TextDecoder().decode(object.body));
  }

  releaseStalledNodeLeaseWrites(): void {
    for (const release of this.stalledNodeLeaseWrites.splice(0)) release();
  }

  releaseStalledReplicaWrites(): void {
    for (const release of this.stalledReplicaWrites.splice(0)) release();
  }

  releaseStalledReplicaReads(): void {
    for (const release of this.stalledReplicaReads.splice(0)) release();
  }

  async fetch(request: Request): Promise<Response> {
    const authorization = request.headers.get("authorization");
    const accessKey = /Credential=([^/,\s]+)/.exec(authorization ?? "")?.[1];
    if (accessKey) this.signedAccessKeys.add(accessKey);
    if (
      authorization && this.requiredSignedAccessKey &&
      !authorization.includes(`Credential=${this.requiredSignedAccessKey}/`)
    ) {
      return new Response("<Error><Code>InvalidAccessKeyId</Code></Error>", {
        status: 403,
        headers: { "Content-Type": "application/xml" },
      });
    }
    if (
      authorization && this.requiredSignedSessionToken &&
      request.headers.get("x-amz-security-token") !== this.requiredSignedSessionToken
    ) {
      return new Response("<Error><Code>InvalidToken</Code></Error>", {
        status: 403,
        headers: { "Content-Type": "application/xml" },
      });
    }
    const url = new URL(request.url);
    const prefix = "/managed-test/";
    // object_store addresses the bucket root without a trailing slash.
    if (url.pathname !== "/managed-test" && !url.pathname.startsWith(prefix)) {
      return new Response(null, { status: 404 });
    }
    const key = url.pathname === "/managed-test"
      ? ""
      : decodeURIComponent(url.pathname.slice(prefix.length));
    this.requests.push({ method: request.method, key });
    if (request.method === "GET" && url.searchParams.get("list-type") === "2") {
      const requestedPrefix = url.searchParams.get("prefix") ?? "";
      const delimiter = url.searchParams.get("delimiter");
      const matching = [...this.objects.keys()]
        .filter((storedKey) => storedKey.startsWith(requestedPrefix))
        .sort();
      const commonPrefixes = delimiter
        ? [
          ...new Set(matching.flatMap((storedKey) => {
            const suffix = storedKey.slice(requestedPrefix.length);
            const boundary = suffix.indexOf(delimiter);
            return boundary < 0
              ? []
              : [`${requestedPrefix}${suffix.slice(0, boundary + delimiter.length)}`];
          })),
        ]
        : [];
      // object_store's parser requires Size and LastModified on every entry
      // (aws-sdk tolerated their absence).
      const contents = matching
        .filter((storedKey) =>
          !delimiter || !storedKey.slice(requestedPrefix.length).includes(delimiter)
        )
        .map((storedKey) => {
          const object = this.objects.get(storedKey)!;
          return `<Contents><Key>${storedKey}</Key>` +
            `<Size>${object.body.length}</Size>` +
            `<LastModified>${object.mtime.toISOString()}</LastModified>` +
            `<ETag>${object.etag.replaceAll('"', "&quot;")}</ETag></Contents>`;
        })
        .join("");
      const prefixes = commonPrefixes
        .map((storedKey) => `<CommonPrefixes><Prefix>${storedKey}</Prefix></CommonPrefixes>`)
        .join("");
      return new Response(
        `<?xml version="1.0" encoding="UTF-8"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>managed-test</Name><IsTruncated>false</IsTruncated>${contents}${prefixes}</ListBucketResult>`,
        { headers: { "Content-Type": "application/xml" } },
      );
    }
    if (request.method === "HEAD") {
      if (key === "") return new Response(null);
      const object = this.objects.get(key);
      if (!object) {
        return new Response("<Error><Code>NoSuchKey</Code></Error>", {
          status: 404,
          headers: { "Content-Type": "application/xml" },
        });
      }
      return new Response(null, {
        headers: objectHeaders(object),
      });
    }
    if (request.method === "GET") {
      if (this.stallReplicaReads && key.includes("/ltx/")) {
        await new Promise<void>((resolve) => this.stalledReplicaReads.push(resolve));
      }
      if (this.failReplicaReads && key.includes("/ltx/")) {
        return new Response("<Error><Code>InternalError</Code></Error>", {
          status: 500,
          headers: { "Content-Type": "application/xml" },
        });
      }
      if (this.delayedGet?.key === key) {
        await new Promise((resolve) => setTimeout(resolve, this.delayedGet!.milliseconds));
      }
      const object = this.objects.get(key);
      if (!object) {
        return new Response("<Error><Code>NoSuchKey</Code></Error>", {
          status: 404,
          headers: { "Content-Type": "application/xml" },
        });
      }
      const rangeHeader = request.headers.get("Range");
      if (rangeHeader) {
        const partial = rangeResponse(object.body, rangeHeader, {
          ...objectHeaders(object),
        });
        if (partial) return partial;
      }
      return new Response(object.body.slice().buffer as ArrayBuffer, {
        headers: objectHeaders(object),
      });
    }
    if (request.method === "POST" && url.searchParams.has("uploads")) {
      const uploadId = `fixture-upload-${this.#upload++}`;
      this.multipartUploads.set(uploadId, {
        key,
        metadata: userMetadata(request.headers),
        parts: new Map(),
      });
      return new Response(
        `<?xml version="1.0" encoding="UTF-8"?><InitiateMultipartUploadResult><Bucket>managed-test</Bucket><Key>${key}</Key><UploadId>${uploadId}</UploadId></InitiateMultipartUploadResult>`,
        { headers: { "Content-Type": "application/xml" } },
      );
    }
    if (
      request.method === "PUT" && url.searchParams.has("partNumber") &&
      url.searchParams.has("uploadId")
    ) {
      const uploadId = url.searchParams.get("uploadId")!;
      const upload = this.multipartUploads.get(uploadId);
      if (!upload || upload.key !== key) {
        return new Response("<Error><Code>NoSuchUpload</Code></Error>", {
          status: 404,
          headers: { "Content-Type": "application/xml" },
        });
      }
      const partNumber = Number(url.searchParams.get("partNumber"));
      const etag = `"part-${this.#etag++}"`;
      upload.parts.set(partNumber, {
        body: new Uint8Array(await request.arrayBuffer()),
        etag,
      });
      return new Response(null, { headers: { ETag: etag } });
    }
    if (request.method === "POST" && url.searchParams.has("uploadId")) {
      const uploadId = url.searchParams.get("uploadId")!;
      const upload = this.multipartUploads.get(uploadId);
      if (!upload || upload.key !== key) {
        return new Response("<Error><Code>NoSuchUpload</Code></Error>", {
          status: 404,
          headers: { "Content-Type": "application/xml" },
        });
      }
      const body = [...upload.parts.entries()].sort(([left], [right]) => left - right)
        .map(([, part]) => part.body);
      const size = body.reduce((total, part) => total + part.length, 0);
      const merged = new Uint8Array(size);
      let offset = 0;
      for (const part of body) {
        merged.set(part, offset);
        offset += part.length;
      }
      const stored: StoredObject = {
        body: merged,
        etag: `"multipart-${this.#etag++}"`,
        mtime: new Date(),
        metadata: upload.metadata,
      };
      this.objects.set(key, stored);
      this.multipartUploads.delete(uploadId);
      return new Response(
        `<?xml version="1.0" encoding="UTF-8"?><CompleteMultipartUploadResult><Location>${this.origin()}/managed-test/${key}</Location><Bucket>managed-test</Bucket><Key>${key}</Key><ETag>${stored.etag}</ETag></CompleteMultipartUploadResult>`,
        { headers: { "Content-Type": "application/xml" } },
      );
    }
    if (request.method === "POST" && url.searchParams.has("delete")) {
      const body = await request.text();
      const keys = [...body.matchAll(/<Key>([^<]+)<\/Key>/g)].map((match) => match[1]);
      for (const deleted of keys) this.objects.delete(deleted);
      const deleted = keys.map((item) => `<Deleted><Key>${item}</Key></Deleted>`).join("");
      return new Response(
        `<?xml version="1.0" encoding="UTF-8"?><DeleteResult>${deleted}</DeleteResult>`,
        { headers: { "Content-Type": "application/xml" } },
      );
    }
    if (request.method === "PUT") {
      if (this.failReplicaWrites && key.includes("/ltx/")) {
        return new Response("<Error><Code>InternalError</Code></Error>", {
          status: 500,
          headers: { "Content-Type": "application/xml" },
        });
      }
      const attemptedAtMs = Date.now();
      const nodeLeaseWrite: NodeLeaseWriteObservation | null = key.startsWith("nodes/")
        ? {
          key,
          attemptedAtMs,
          expiresMs: null,
          committedAtMs: null,
          completedAtMs: null,
          responseStatus: null,
          error: null,
        }
        : null;
      if (nodeLeaseWrite) this.nodeLeaseWrites.push(nodeLeaseWrite);
      let body: Uint8Array;
      try {
        body = new Uint8Array(await request.arrayBuffer());
        if (nodeLeaseWrite) nodeLeaseWrite.expiresMs = nodeLeaseExpiry(body);
      } catch (error) {
        if (nodeLeaseWrite) {
          nodeLeaseWrite.completedAtMs = Date.now();
          nodeLeaseWrite.error = error instanceof Error
            ? `${error.name}: ${error.message}`
            : String(error);
        }
        throw error;
      }
      if (this.stallReplicaWrites && key.includes("/ltx/")) {
        await new Promise<void>((resolve) => this.stalledReplicaWrites.push(resolve));
      }
      const completeNodeLeaseWrite = (status: number) => {
        if (!nodeLeaseWrite) return;
        nodeLeaseWrite.completedAtMs = Date.now();
        nodeLeaseWrite.responseStatus = status;
      };
      if (this.stallWakeWrites && key.startsWith("wake/")) {
        await new Promise<void>((resolve) => this.stalledWakeWrites.push(resolve));
      }
      if (this.stallNodeLeaseWrites && key.startsWith("nodes/")) {
        await new Promise<void>((resolve) => this.stalledNodeLeaseWrites.push(resolve));
        completeNodeLeaseWrite(503);
        return new Response("<Error><Code>ServiceUnavailable</Code></Error>", {
          status: 503,
          headers: { "Content-Type": "application/xml" },
        });
      }
      const current = this.objects.get(key);
      const ifMatch = request.headers.get("If-Match");
      const ifNoneMatch = request.headers.get("If-None-Match");
      this.preconditions.push({ key, ifMatch, ifNoneMatch });
      const owesRejection = (ifNoneMatch === "*" && current) ||
        (ifMatch && ifMatch !== current?.etag);
      if (owesRejection && this.failWritePreconditions) {
        completeNodeLeaseWrite(500);
        return new Response("<Error><Code>InternalError</Code></Error>", {
          status: 500,
          headers: { "Content-Type": "application/xml" },
        });
      }
      if (owesRejection && !this.ignoreWritePreconditions) {
        completeNodeLeaseWrite(412);
        return new Response("<Error><Code>PreconditionFailed</Code></Error>", {
          status: 412,
          headers: { "Content-Type": "application/xml" },
        });
      }
      const stored: StoredObject = {
        body,
        etag: `"put-${this.#etag++}"`,
        mtime: new Date(),
        metadata: userMetadata(request.headers),
      };
      this.objects.set(key, stored);
      if (nodeLeaseWrite) nodeLeaseWrite.committedAtMs = stored.mtime.getTime();
      if (this.failAfterCommitKey === key) {
        this.failAfterCommitKey = null;
        completeNodeLeaseWrite(500);
        return new Response("<Error><Code>InternalError</Code></Error>", {
          status: 500,
          headers: { "Content-Type": "application/xml" },
        });
      }
      completeNodeLeaseWrite(200);
      return new Response(null, { headers: { ETag: stored.etag } });
    }
    if (request.method === "DELETE") {
      const uploadId = url.searchParams.get("uploadId");
      if (uploadId) this.multipartUploads.delete(uploadId);
      this.objects.delete(key);
      return new Response(null, { status: 204 });
    }
    return new Response(null, { status: 405 });
  }
}

function nodeLeaseExpiry(body: Uint8Array): number | null {
  try {
    const value = JSON.parse(new TextDecoder().decode(body)) as { expires_ms?: unknown };
    return typeof value.expires_ms === "number" && Number.isFinite(value.expires_ms)
      ? value.expires_ms
      : null;
  } catch {
    return null;
  }
}
