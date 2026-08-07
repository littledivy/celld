#!/usr/bin/env python3
"""The third party. Records every side effect it observes, with a timestamp."""
import sys, time, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
SEEN = []
LOCK = threading.Lock()
class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        body = self.rfile.read(n).decode()
        with LOCK:
            SEEN.append((time.time(), self.path, body))
        print("SIDE EFFECT OBSERVED: %s %s" % (self.path, body), flush=True)
        self.send_response(200); self.send_header("Content-Length","2")
        self.end_headers(); self.wfile.write(b"ok")
    def do_GET(self):
        with LOCK:
            body = ("".join("%.3f %s %s\n" % s for s in SEEN)).encode()
        self.send_response(200); self.send_header("Content-Length",str(len(body)))
        self.end_headers(); self.wfile.write(body)
if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
