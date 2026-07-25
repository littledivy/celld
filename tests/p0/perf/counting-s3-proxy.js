#!/usr/bin/env node
// Transparent local S3 proxy used by the fixed-host runtime benchmark.
// The data listener preserves Host for SigV4 verification; the stats listener
// exposes cumulative request counts so bench-runtime.sh can diff warm-path
// bucket operations without modifying MinIO.
const http = require("node:http");

const upstreamHost = process.env.S3_UPSTREAM_HOST || "127.0.0.1";
const upstreamPort = Number(process.env.S3_UPSTREAM_PORT || "9000");
const dataPort = Number(process.env.S3_PROXY_PORT || "9500");
const statsPort = Number(process.env.S3_STATS_PORT || "9501");
const operations = Object.create(null);

const data = http.createServer((request, response) => {
  const key = request.method || "UNKNOWN";
  operations[key] = (operations[key] || 0) + 1;
  const upstream = http.request({
    hostname: upstreamHost,
    port: upstreamPort,
    method: request.method,
    path: request.url,
    headers: request.headers,
  }, (upstreamResponse) => {
    response.writeHead(
      upstreamResponse.statusCode || 502,
      upstreamResponse.statusMessage,
      upstreamResponse.headers,
    );
    upstreamResponse.pipe(response);
  });
  upstream.on("error", (error) => {
    if (!response.headersSent) response.writeHead(502);
    response.end(String(error));
  });
  request.pipe(upstream);
});

const stats = http.createServer((request, response) => {
  if (request.url !== "/stats") {
    response.writeHead(404);
    response.end();
    return;
  }
  response.writeHead(200, { "content-type": "application/json" });
  response.end(JSON.stringify({ ops: operations }));
});

data.listen(dataPort, "127.0.0.1");
stats.listen(statsPort, "127.0.0.1");
