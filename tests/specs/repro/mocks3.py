#!/usr/bin/env python3
"""A minimal S3 mock with real conditional-write semantics, plus fault injection.

Enough of the S3 REST surface for celld's `object_store` client: GET/PUT/HEAD/
DELETE, ListObjectsV2 with prefix + delimiter, and the two conditional writes
celld's compare-and-swap depends on:

  If-None-Match: *      -> 412 if the key exists   (PutMode::Create)
  If-Match: "<etag>"    -> 412 if the etag differs (PutMode::Update)

SigV4 signatures are ignored; this is a test double, not a gateway.

Fault injection, via the control port:
  POST /__control/stall_match    body: <substr>   -- hang PUTs whose key contains it
  POST /__control/clear                           -- resume everything
  GET  /__control/log                             -- newline-delimited op log
"""
import hashlib
import re
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs, unquote
from xml.sax.saxutils import escape

LOCK = threading.RLock()  # reentrant: log() is called from inside locked sections
OBJECTS = {}          # key -> (bytes, etag, last_modified)
STALL_MATCHES = []    # PUTs whose key contains any of these hang forever
OPLOG = []


def etag_of(data: bytes) -> str:
    return '"%s"' % hashlib.md5(data).hexdigest()


def iso(ts: float) -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(ts))


def log(line: str) -> None:
    with LOCK:
        OPLOG.append(line)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    # ---- helpers -------------------------------------------------------
    def _key(self) -> str:
        path = urlparse(self.path).path
        # bucket is the first path segment (path-style addressing)
        parts = path.lstrip("/").split("/", 1)
        return unquote(parts[1]) if len(parts) > 1 else ""

    def _send(self, code, body=b"", headers=None):
        self.send_response(code)
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if body:
            self.wfile.write(body)

    def _error(self, code, s3code):
        body = (
            '<?xml version="1.0" encoding="UTF-8"?><Error><Code>%s</Code>'
            "<Message>%s</Message></Error>" % (s3code, s3code)
        ).encode()
        self._send(code, body, {"Content-Type": "application/xml"})

    # ---- control plane -------------------------------------------------
    def _control(self, path):
        global STALL_MATCHES
        if path == "/__control/stall_match":
            n = int(self.headers.get("Content-Length", 0))
            frag = self.rfile.read(n).decode()
            with LOCK:
                STALL_MATCHES.append(frag)
            self._send(200, b"ok")
        elif path == "/__control/clear":
            with LOCK:
                STALL_MATCHES = []
            self._send(200, b"ok")
        elif path == "/__control/log":
            with LOCK:
                body = ("\n".join(OPLOG) + "\n").encode()
            self._send(200, body)
        elif path == "/__control/keys":
            with LOCK:
                body = ("\n".join(sorted(OBJECTS)) + "\n").encode()
            self._send(200, body)
        else:
            self._send(404, b"no such control")

    # ---- S3 ------------------------------------------------------------
    def do_GET(self):
        parsed = urlparse(self.path)
        if parsed.path.startswith("/__control/"):
            return self._control(parsed.path)
        q = parse_qs(parsed.query)
        if q.get("list-type") == ["2"] or "prefix" in q or "delimiter" in q:
            return self._list(q)
        key = self._key()
        with LOCK:
            entry = OBJECTS.get(key)
        if entry is None:
            return self._error(404, "NoSuchKey")
        data, etag, lm = entry
        headers = {
            "ETag": etag,
            "Last-Modified": time.strftime(
                "%a, %d %b %Y %H:%M:%S GMT", time.gmtime(lm)),
            "Content-Type": "application/octet-stream",
            "x-amz-request-id": "mock",
            "Accept-Ranges": "bytes",
        }
        # LTX restore reads with Range; object_store rejects a 200 to a ranged
        # request ("Received non-partial response when range requested").
        rng = self.headers.get("Range")
        m = re.match(r"bytes=(\d*)-(\d*)$", rng or "")
        if m:
            total = len(data)
            start_s, end_s = m.group(1), m.group(2)
            if start_s == "":                       # suffix range: last N bytes
                start, end = max(0, total - int(end_s)), total - 1
            else:
                start = int(start_s)
                end = int(end_s) if end_s else total - 1
            end = min(end, total - 1)
            if start > end or start >= total:
                return self._error(416, "InvalidRange")
            chunk = data[start:end + 1]
            headers["Content-Range"] = "bytes %d-%d/%d" % (start, end, total)
            log("GET %s [%d-%d/%d]" % (key, start, end, total))
            return self._send(206, chunk, headers)
        log("GET %s" % key)
        self._send(200, data, headers)

    def do_HEAD(self):
        key = self._key()
        with LOCK:
            entry = OBJECTS.get(key)
        if entry is None:
            return self._error(404, "NoSuchKey")
        data, etag, lm = entry
        self.send_response(200)
        self.send_header("ETag", etag)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Last-Modified", time.strftime(
            "%a, %d %b %Y %H:%M:%S GMT", time.gmtime(lm)))
        self.end_headers()

    def do_PUT(self):
        key = self._key()
        n = int(self.headers.get("Content-Length", 0))
        data = self.rfile.read(n) if n else b""

        with LOCK:
            stalls = list(STALL_MATCHES)
        for p in stalls:
            if p in key:
                log("STALL PUT %s" % key)
                # Hang forever: the client's own timeout decides.
                while True:
                    time.sleep(3600)

        inm = self.headers.get("If-None-Match")
        im = self.headers.get("If-Match")
        with LOCK:
            existing = OBJECTS.get(key)
            if inm == "*" and existing is not None:
                log("412 create %s" % key)
                return self._error(412, "PreconditionFailed")
            if im is not None:
                if existing is None or existing[1] != im:
                    log("412 update %s" % key)
                    return self._error(412, "PreconditionFailed")
            etag = etag_of(data)
            OBJECTS[key] = (data, etag, time.time())
        log("PUT %s (%d bytes)" % (key, len(data)))
        self._send(200, b"", {"ETag": etag, "x-amz-request-id": "mock"})

    def do_DELETE(self):
        key = self._key()
        with LOCK:
            OBJECTS.pop(key, None)
        log("DELETE %s" % key)
        self._send(204)

    def do_POST(self):
        parsed = urlparse(self.path)
        if parsed.path.startswith("/__control/"):
            return self._control(parsed.path)
        self._error(501, "NotImplemented")

    def _list(self, q):
        prefix = q.get("prefix", [""])[0]
        delimiter = q.get("delimiter", [""])[0]
        with LOCK:
            keys = sorted(k for k in OBJECTS if k.startswith(prefix))
            entries = {k: OBJECTS[k] for k in keys}
        contents, common = [], set()
        for k in keys:
            if delimiter:
                rest = k[len(prefix):]
                if delimiter in rest:
                    common.add(prefix + rest.split(delimiter, 1)[0] + delimiter)
                    continue
            data, etag, lm = entries[k]
            contents.append(
                "<Contents><Key>%s</Key><LastModified>%s</LastModified>"
                "<ETag>%s</ETag><Size>%d</Size>"
                "<StorageClass>STANDARD</StorageClass></Contents>"
                % (escape(k), iso(lm), escape(etag), len(data)))
        body = (
            '<?xml version="1.0" encoding="UTF-8"?>'
            '<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">'
            "<Name>bucket</Name><Prefix>%s</Prefix><KeyCount>%d</KeyCount>"
            "<MaxKeys>1000</MaxKeys><Delimiter>%s</Delimiter>"
            "<IsTruncated>false</IsTruncated>%s%s</ListBucketResult>"
            % (escape(prefix), len(contents), escape(delimiter),
               "".join(contents),
               "".join("<CommonPrefixes><Prefix>%s</Prefix></CommonPrefixes>"
                       % escape(p) for p in sorted(common)))
        ).encode()
        self._send(200, body, {"Content-Type": "application/xml"})


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 9111
    srv = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    srv.daemon_threads = True
    print("mock s3 on %d" % port, flush=True)
    srv.serve_forever()
