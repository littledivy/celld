# Telemetry

celld can record traces and logs for the requests it serves. The
feature is off by default, and the off state costs nothing. Set
`CELLD_OTEL=1` to turn it on.

The default sink is the fleet bucket. celld writes Parquet files under
the `telemetry/` prefix, so a fleet with a bucket has observability
with no other service. DuckDB can query these files directly. An
alternative sink sends the same data to an OpenTelemetry collector.

The schema is version `v0-unstable`. The column names can change
before a stable release, and each file carries the schema version in
its object metadata.

## Configuration

| variable | default | effect |
| --- | --- | --- |
| `CELLD_OTEL` | off | Turns telemetry on. |
| `CELLD_OTEL_SINK` | `bucket` | `bucket` writes Parquet to the fleet bucket. `otlp` sends OTLP/HTTP protobuf to a collector instead. |
| `CELLD_OTEL_BUCKET` | the fleet bucket | A different bucket for the Parquet files, on the same endpoint and credentials. |
| `CELLD_OTEL_RETENTION` | `30d` | celld deletes telemetry files older than this. `none` disables the deletion, so your own lifecycle rules can control the data. |
| `OTEL_TRACES_SAMPLER` | `parentbased_always_on` | A standard sampler name. `traceidratio` with `OTEL_TRACES_SAMPLER_ARG` records a fraction of the traces. |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | `http://localhost:4318` | The collector base URL, for the `otlp` sink. `OTEL_EXPORTER_OTLP_HEADERS` and `OTEL_EXPORTER_OTLP_TIMEOUT` also apply. |
| `OTEL_SERVICE_NAME` | `celld` | The service name in the exported resource. |

The `bucket` sink requires the node to have a fleet bucket
(`CELLD_BUCKET`). The `otlp` sink works on a node without one.

## What celld records

celld records a span for each request a stateless Worker serves, for
each event a cell serves (a fetch, an alarm, an RPC, a WebSocket
message), for each outbound `fetch()`, and for each cell start. A
span carries the request id, the cell, the isolate, the
queue wait, the outbound URL and status, and the durability facts the
runtime already knows.

celld also records each `console.log` line as a log record. The log
record carries the trace id and the span id of the handler that wrote
it, so a query can join the logs to the traces. The correlation
survives `await`.

celld reads the W3C `traceparent` header on incoming requests, so its
spans join the trace of the system in front of it. celld sends a
`traceparent` header on outbound `fetch()`, so downstream systems can
join too. A Worker call to a Durable Object stays in one trace.

The sampler decides at the start of a request. An unsampled request
records nothing and costs almost nothing. Under load, telemetry sheds
before requests do, and celld counts what it sheds.

celld records no metrics yet. This is a known gap, not a silent one:
the spans carry the durations and the queue waits, so many questions
a metric answers have an answer in the traces, and a metrics signal
can come later without a change to the trace schema.

## Query the bucket with DuckDB

```sql
INSTALL httpfs; LOAD httpfs;
CREATE SECRET celld_telemetry (
  TYPE s3, KEY_ID '...', SECRET '...',
  ENDPOINT 's3.example.com', URL_STYLE 'path'
);
CREATE VIEW traces AS SELECT * FROM
  read_parquet('s3://YOUR-BUCKET/telemetry/traces/*/*/*/*/*/*.parquet');
CREATE VIEW logs AS SELECT * FROM
  read_parquet('s3://YOUR-BUCKET/telemetry/logs/*/*/*/*/*/*.parquet');

-- The slowest requests.
SELECT name, duration_us, trace_id FROM traces
  ORDER BY duration_us DESC LIMIT 20;

-- Every log line, inside the span that wrote it.
SELECT l.body, t.name, t.duration_us FROM logs l
  JOIN traces t ON l.trace_id = t.trace_id AND l.span_id = t.span_id;
```

An S3-compatible endpoint such as minio needs `URL_STYLE 'path'` in
the secret, and a plain-HTTP endpoint also needs `USE_SSL false`. AWS
itself does not need either.

The files are partitioned by node and by hour:
`telemetry/traces/<node>/<yyyy>/<mm>/<dd>/<hh>/<id>.parquet`. A query
that reads one day therefore touches only that day's files.
