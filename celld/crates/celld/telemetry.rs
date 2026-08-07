// Copyright 2026 Deno Land Inc. Apache-2.0 license.

//! Telemetry: wide events out of the shell, Parquet into the bucket.
//!
//! `wiki/designs/otel.md` is the design; this is v1's substrate. Off by
//! default, and off is structural: `init` never runs, `start_trace`
//! finds no globals and answers `None`, and no event is ever built.
//! Sampling is decided at trace creation for the same reason — an
//! unsampled request builds nothing.
//!
//! The hot path never blocks. `record` is a `try_send`; a full channel
//! increments a drop counter. Under saturation celld sheds telemetry,
//! counted, never requests. The pipeline is ordinary tasks on the shared
//! runtime — no dedicated thread (the Deno pattern needs one because its
//! main loop is a current-thread runtime; celld's is not) — and encoding
//! runs on `spawn_blocking`, the `prune_local_cache` treatment.

use crate::bucket::Bucket;
use anyhow::anyhow;
use anyhow::bail;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

/// Where telemetry objects live, under the sink bucket.
pub const TRACES_PREFIX: &str = "telemetry/traces";
pub const LOGS_PREFIX: &str = "telemetry/logs";

/// A `console.log` body larger than this is truncated: log records are
/// telemetry, not blob storage, and one runaway line must not dominate a
/// batch.
const LOG_BODY_CAP: usize = 8 * 1024;

/// The schema is not frozen. Stamped on every object so a reader knows
/// what contract the columns follow; the DuckDB page documents it.
const SCHEMA_VERSION: &str = "v0-unstable";

/// Buffered spans before the hot path starts shedding. Sized for a flush
/// interval's worth of a busy node, not for bursts — bursts shed.
const CHANNEL_CAPACITY: usize = 8_192;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Retention {
    Days(u32),
    /// "Never delete, my lifecycle rules own this."
    None,
}

impl Retention {
    fn label(self) -> String {
        match self {
            Retention::Days(days) => format!("{days}d"),
            Retention::None => "none".to_string(),
        }
    }
}

#[derive(Debug)]
pub struct Config {
    /// `CELLD_OTEL_BUCKET`, same endpoint/region/credentials as the
    /// fleet bucket. `None` means the fleet bucket itself.
    pub bucket_override: Option<String>,
    pub sample_ratio: f64,
    pub retention: Retention,
    pub flush: Duration,
}

impl Config {
    /// `None` when `CELLD_OTEL` is unset or off — the default, and the
    /// only zero-cost state.
    pub fn from_env() -> anyhow::Result<Option<Config>> {
        Self::from_lookup(|name| {
            std::env::var(name)
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
    }

    fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Option<Config>> {
        match get("CELLD_OTEL").as_deref() {
            Some("1") | Some("on") | Some("true") => {}
            Some("0") | Some("off") | Some("false") | None => return Ok(None),
            Some(other) => bail!("CELLD_OTEL must be on or off, not {other:?}"),
        }
        match get("CELLD_OTEL_SINK").as_deref() {
            None | Some("bucket") => {}
            Some("otlp") => bail!(
                "CELLD_OTEL_SINK=otlp is not in this build yet; the bucket \
                 sink is the only sink"
            ),
            Some(other) => bail!("unknown CELLD_OTEL_SINK {other:?}"),
        }
        let sample_ratio = match get("OTEL_TRACES_SAMPLER").as_deref() {
            None | Some("parentbased_always_on") | Some("always_on") => 1.0,
            Some("always_off") => 0.0,
            Some("traceidratio") | Some("parentbased_traceidratio") => {
                let arg = get("OTEL_TRACES_SAMPLER_ARG")
                    .ok_or_else(|| anyhow!("OTEL_TRACES_SAMPLER_ARG is required"))?;
                let ratio: f64 = arg
                    .parse()
                    .map_err(|_| anyhow!("OTEL_TRACES_SAMPLER_ARG: {arg:?}"))?;
                if !(0.0..=1.0).contains(&ratio) {
                    bail!("OTEL_TRACES_SAMPLER_ARG must be in [0, 1]: {arg}");
                }
                ratio
            }
            Some(other) => bail!("unsupported OTEL_TRACES_SAMPLER {other:?}"),
        };
        let retention = match get("CELLD_OTEL_RETENTION").as_deref() {
            None => Retention::Days(30),
            Some("none") => Retention::None,
            Some(value) => {
                let days = value
                    .strip_suffix('d')
                    .and_then(|days| days.parse::<u32>().ok())
                    .filter(|days| *days > 0)
                    .ok_or_else(|| {
                        anyhow!("CELLD_OTEL_RETENTION must be <n>d or none: {value:?}")
                    })?;
                Retention::Days(days)
            }
        };
        let flush = get("CELLD_OTEL_FLUSH_MS")
            .map(|value| {
                value
                    .parse::<u64>()
                    .ok()
                    .filter(|ms| *ms > 0)
                    .ok_or_else(|| anyhow!("CELLD_OTEL_FLUSH_MS: {value:?}"))
            })
            .transpose()?
            .map(Duration::from_millis)
            .unwrap_or(Duration::from_secs(5));
        Ok(Some(Config {
            bucket_override: get("CELLD_OTEL_BUCKET")
                .map(|name| name.trim_start_matches("s3://").to_string()),
            sample_ratio,
            retention,
            flush,
        }))
    }
}

/// Span kinds, numbered as the OTLP proto numbers them so the later OTLP
/// sink is a transcription, not a mapping.
pub const KIND_INTERNAL: u8 = 1;
pub const KIND_SERVER: u8 = 2;
pub const KIND_CLIENT: u8 = 3;

/// A sampled trace's identity. Existence means "record this one":
/// `start_trace` answered the sampling question at creation, so a `None`
/// costs nothing downstream.
#[derive(Clone, Copy, Debug)]
pub struct TraceIds {
    pub trace_id: [u8; 16],
    pub span_id: [u8; 8],
}

/// One wide event. Flat on purpose: every field is a Parquet column, and
/// the column names are the schema contract (`otel.md`).
pub struct Span {
    pub ids: TraceIds,
    pub parent_span_id: Option<[u8; 8]>,
    pub name: &'static str,
    pub kind: u8,
    pub start_unix_us: i64,
    pub duration_us: i64,
    pub ok: bool,
    pub error: Option<String>,
    pub request_id: Option<String>,
    pub cell: Option<String>,
    pub epoch: Option<u64>,
    pub isolate: Option<u64>,
    pub queue_wait_us: Option<i64>,
    pub url: Option<String>,
    pub http_status: Option<u16>,
}

/// One captured console line, correlated to the trace whose turn (or
/// whose promise continuation — that is what CPED buys) produced it.
pub struct Log {
    pub trace_id: Option<[u8; 16]>,
    pub span_id: Option<[u8; 8]>,
    pub time_unix_us: i64,
    pub body: String,
}

impl Span {
    pub fn new(ids: TraceIds, name: &'static str, kind: u8) -> Span {
        Span {
            ids,
            parent_span_id: None,
            name,
            kind,
            start_unix_us: 0,
            duration_us: 0,
            ok: true,
            error: None,
            request_id: None,
            cell: None,
            epoch: None,
            isolate: None,
            queue_wait_us: None,
            url: None,
            http_status: None,
        }
    }
}

enum Event {
    Span(Span),
    Log(Log),
}

struct Telemetry {
    tx: tokio::sync::mpsc::Sender<Event>,
    dropped: AtomicU64,
    /// `sample_ratio` scaled to u64: a trace records when the first eight
    /// bytes of its random id land at or under this.
    sample_threshold: u64,
}

static TELEMETRY: OnceLock<Telemetry> = OnceLock::new();

pub fn active() -> bool {
    TELEMETRY.get().is_some()
}

/// Decide a new trace at its creation. `None` means off or unsampled,
/// and the caller builds nothing at all.
pub fn start_trace() -> Option<TraceIds> {
    let telemetry = TELEMETRY.get()?;
    let trace_id: [u8; 16] = rand::random();
    let head = u64::from_be_bytes(trace_id[..8].try_into().unwrap());
    if head > telemetry.sample_threshold {
        return None;
    }
    Some(TraceIds {
        trace_id,
        span_id: rand::random(),
    })
}

/// A child's identity inside an already-sampled trace: same trace, fresh
/// span id. The parent's existence *is* the sampling decision.
pub fn child_ids(parent: &TraceIds) -> TraceIds {
    TraceIds {
        trace_id: parent.trace_id,
        span_id: rand::random(),
    }
}

/// Queue a finished span. Never blocks: a full channel counts a drop —
/// telemetry sheds, requests do not.
pub fn record(span: Span) {
    send(Event::Span(span));
}

/// Queue a captured console line, truncated to the cap.
pub fn record_log(mut log: Log) {
    cap_body(&mut log.body);
    send(Event::Log(log));
}

fn cap_body(body: &mut String) {
    if body.len() <= LOG_BODY_CAP {
        return;
    }
    let mut end = LOG_BODY_CAP;
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    body.truncate(end);
}

fn send(event: Event) {
    let Some(telemetry) = TELEMETRY.get() else {
        return;
    };
    if telemetry.tx.try_send(event).is_err() {
        telemetry.dropped.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn now_unix_us() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as i64
}

/// Start the pipeline. Called at most once, from startup, only when the
/// operator turned telemetry on and a bucket exists.
pub fn init(config: &Config, bucket: Bucket, node: String, region: String) {
    let (tx, rx) = tokio::sync::mpsc::channel(CHANNEL_CAPACITY);
    let telemetry = Telemetry {
        tx,
        dropped: AtomicU64::new(0),
        sample_threshold: (config.sample_ratio * u64::MAX as f64) as u64,
    };
    if TELEMETRY.set(telemetry).is_err() {
        panic!("telemetry initialized twice");
    }
    tracing::info!(
        retention = %config.retention.label(),
        sample_ratio = config.sample_ratio,
        bucket = %bucket.name,
        "telemetry on; Parquet to the bucket"
    );
    tokio::spawn(pump(
        rx,
        bucket,
        node,
        region,
        config.retention,
        config.flush,
    ));
}

/// Drain the channel into Parquet objects — one per signal per flush
/// interval with traffic. Encode on the blocking pool; PUT as ordinary
/// async I/O.
async fn pump(
    mut rx: tokio::sync::mpsc::Receiver<Event>,
    bucket: Bucket,
    node: String,
    region: String,
    retention: Retention,
    flush: Duration,
) {
    let retention_label = retention.label();
    let mut batch: Vec<Event> = Vec::new();
    loop {
        let deadline = tokio::time::Instant::now() + flush;
        loop {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(event)) => {
                    batch.push(event);
                    if batch.len() >= CHANNEL_CAPACITY {
                        break;
                    }
                }
                Ok(None) => return, // sender is static; process is ending
                Err(_) => break,    // interval elapsed
            }
        }
        if batch.is_empty() {
            continue;
        }
        let mut spans = Vec::new();
        let mut logs = Vec::new();
        for event in batch.drain(..) {
            match event {
                Event::Span(span) => spans.push(span),
                Event::Log(log) => logs.push(log),
            }
        }
        let node_ = node.clone();
        let region_ = region.clone();
        let encoded = tokio::task::spawn_blocking(move || {
            let spans = (!spans.is_empty())
                .then(|| encode_spans(&spans, &node_, &region_))
                .transpose()?;
            let logs = (!logs.is_empty())
                .then(|| encode_logs(&logs, &node_, &region_))
                .transpose()?;
            anyhow::Ok((spans, logs))
        })
        .await;
        let (span_bytes, log_bytes) = match encoded {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(error)) => {
                tracing::warn!(%error, "telemetry batch lost: encode failed");
                continue;
            }
            Err(error) => {
                tracing::warn!(%error, "telemetry batch lost: encoder panicked");
                continue;
            }
        };
        let meta = [
            ("celld-retention", retention_label.as_str()),
            ("celld-schema", SCHEMA_VERSION),
        ];
        for (prefix, bytes) in [(TRACES_PREFIX, span_bytes), (LOGS_PREFIX, log_bytes)] {
            let Some(bytes) = bytes else { continue };
            let key = object_key(prefix, &node, now_unix_us());
            if let Err(error) = bucket.put_with_meta(&key, bytes, &meta).await {
                tracing::warn!(%error, key, "telemetry batch lost: put failed");
            }
        }
        let dropped = TELEMETRY
            .get()
            .map(|telemetry| telemetry.dropped.swap(0, Ordering::Relaxed))
            .unwrap_or(0);
        if dropped > 0 {
            tracing::warn!(dropped, "telemetry shed under load");
        }
    }
}

/// `<prefix>/<node>/<yyyy/mm/dd/hh>/<flush_us>-<rand>.parquet`.
/// Partitioned by arrival at the flush, which is what retention prunes
/// by; event timestamps stay exact inside the file.
fn object_key(prefix: &str, node: &str, unix_us: i64) -> String {
    let seconds = unix_us / 1_000_000;
    let (y, m, d) = civil_from_days(seconds.div_euclid(86_400));
    let hour = seconds.rem_euclid(86_400) / 3_600;
    let tag: u32 = rand::random();
    format!("{prefix}/{node}/{y:04}/{m:02}/{d:02}/{hour:02}/{unix_us}-{tag:08x}.parquet")
}

/// Days since the Unix epoch to a civil date (Howard Hinnant's
/// `civil_from_days`, public domain construction).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// The Parquet schema, in message-type form because the text *is* the
/// documentation: these column names are the contract the DuckDB page
/// teaches, and changing one means changing that page (`otel.md`).
const MESSAGE_TYPE: &str = "
message celld_span {
  required binary node (STRING);
  required binary region (STRING);
  required binary trace_id (STRING);
  required binary span_id (STRING);
  optional binary parent_span_id (STRING);
  required binary name (STRING);
  required int32 kind (INTEGER(8,false));
  required int64 start_unix_us;
  required int64 duration_us;
  required boolean ok;
  optional binary error (STRING);
  optional binary request_id (STRING);
  optional binary cell (STRING);
  optional int64 epoch;
  optional int64 isolate;
  optional int64 queue_wait_us;
  optional binary url (STRING);
  optional int32 http_status (INTEGER(16,false));
}";

/// The logs signal: one row per captured console line, joined to traces
/// on `trace_id`.
const LOG_MESSAGE_TYPE: &str = "
message celld_log {
  required binary node (STRING);
  required binary region (STRING);
  optional binary trace_id (STRING);
  optional binary span_id (STRING);
  required int64 time_unix_us;
  required binary body (STRING);
}";

/// The native column-writer API rather than the arrow one: the schema is
/// flat primitives, and skipping the `arrow` feature keeps the whole
/// arrow crate stack out of the binary.
fn encode_spans(spans: &[Span], node: &str, region: &str) -> anyhow::Result<Vec<u8>> {
    use parquet::basic::Compression;
    use parquet::basic::ZstdLevel;
    use parquet::data_type::BoolType;
    use parquet::data_type::ByteArray;
    use parquet::data_type::ByteArrayType;
    use parquet::data_type::Int32Type;
    use parquet::data_type::Int64Type;
    use parquet::file::properties::WriterProperties;
    use parquet::file::writer::SerializedFileWriter;
    use parquet::schema::parser::parse_message_type;
    use parquet::schema::types::ColumnPath;
    use std::sync::Arc;

    let schema = Arc::new(parse_message_type(MESSAGE_TYPE)?);
    let properties = Arc::new(
        WriterProperties::builder()
            .set_compression(Compression::ZSTD(ZstdLevel::default()))
            // Point lookups by trace id are the one query a
            // time-partitioned scan is bad at; the bloom filter is what
            // makes them cheap.
            .set_column_bloom_filter_enabled(ColumnPath::from("trace_id"), true)
            .build(),
    );
    let mut writer = SerializedFileWriter::new(Vec::new(), schema, properties)?;
    let mut group = writer.next_row_group()?;

    // Columns are written in schema order; each macro arm consumes the
    // next one. Optionals carry definition levels (1 present, 0 null)
    // and pack only the present values, as the format requires.
    macro_rules! column {
        ($type:ty, req $values:expr) => {{
            let mut column = group.next_column()?.expect("schema column");
            let values = $values;
            column.typed::<$type>().write_batch(&values, None, None)?;
            column.close()?;
        }};
        ($type:ty, opt $values:expr) => {{
            let mut column = group.next_column()?.expect("schema column");
            let options = $values;
            let levels: Vec<i16> = options.iter().map(|value| value.is_some() as i16).collect();
            let values: Vec<_> = options.into_iter().flatten().collect();
            column
                .typed::<$type>()
                .write_batch(&values, Some(&levels), None)?;
            column.close()?;
        }};
    }
    let text = |value: &str| ByteArray::from(value.as_bytes().to_vec());
    let each = spans.iter();

    column!(ByteArrayType, req each.clone().map(|_| text(node)).collect::<Vec<_>>());
    column!(ByteArrayType, req each.clone().map(|_| text(region)).collect::<Vec<_>>());
    column!(ByteArrayType, req each.clone().map(|s| text(&hex(&s.ids.trace_id))).collect::<Vec<_>>());
    column!(ByteArrayType, req each.clone().map(|s| text(&hex(&s.ids.span_id))).collect::<Vec<_>>());
    column!(ByteArrayType, opt each.clone().map(|s| s.parent_span_id.map(|id| text(&hex(&id)))).collect::<Vec<_>>());
    column!(ByteArrayType, req each.clone().map(|s| text(s.name)).collect::<Vec<_>>());
    column!(Int32Type, req each.clone().map(|s| s.kind as i32).collect::<Vec<_>>());
    column!(Int64Type, req each.clone().map(|s| s.start_unix_us).collect::<Vec<_>>());
    column!(Int64Type, req each.clone().map(|s| s.duration_us).collect::<Vec<_>>());
    column!(BoolType, req each.clone().map(|s| s.ok).collect::<Vec<_>>());
    column!(ByteArrayType, opt each.clone().map(|s| s.error.as_deref().map(text)).collect::<Vec<_>>());
    column!(ByteArrayType, opt each.clone().map(|s| s.request_id.as_deref().map(text)).collect::<Vec<_>>());
    column!(ByteArrayType, opt each.clone().map(|s| s.cell.as_deref().map(text)).collect::<Vec<_>>());
    column!(Int64Type, opt each.clone().map(|s| s.epoch.map(|v| v as i64)).collect::<Vec<_>>());
    column!(Int64Type, opt each.clone().map(|s| s.isolate.map(|v| v as i64)).collect::<Vec<_>>());
    column!(Int64Type, opt each.clone().map(|s| s.queue_wait_us).collect::<Vec<_>>());
    column!(ByteArrayType, opt each.clone().map(|s| s.url.as_deref().map(text)).collect::<Vec<_>>());
    column!(Int32Type, opt each.clone().map(|s| s.http_status.map(|v| v as i32)).collect::<Vec<_>>());

    group.close()?;
    Ok(writer.into_inner()?)
}

fn encode_logs(logs: &[Log], node: &str, region: &str) -> anyhow::Result<Vec<u8>> {
    use parquet::basic::Compression;
    use parquet::basic::ZstdLevel;
    use parquet::data_type::ByteArray;
    use parquet::data_type::ByteArrayType;
    use parquet::data_type::Int64Type;
    use parquet::file::properties::WriterProperties;
    use parquet::file::writer::SerializedFileWriter;
    use parquet::schema::parser::parse_message_type;
    use parquet::schema::types::ColumnPath;
    use std::sync::Arc;

    let schema = Arc::new(parse_message_type(LOG_MESSAGE_TYPE)?);
    let properties = Arc::new(
        WriterProperties::builder()
            .set_compression(Compression::ZSTD(ZstdLevel::default()))
            .set_column_bloom_filter_enabled(ColumnPath::from("trace_id"), true)
            .build(),
    );
    let mut writer = SerializedFileWriter::new(Vec::new(), schema, properties)?;
    let mut group = writer.next_row_group()?;

    macro_rules! column {
        ($type:ty, req $values:expr) => {{
            let mut column = group.next_column()?.expect("schema column");
            let values = $values;
            column.typed::<$type>().write_batch(&values, None, None)?;
            column.close()?;
        }};
        ($type:ty, opt $values:expr) => {{
            let mut column = group.next_column()?.expect("schema column");
            let options = $values;
            let levels: Vec<i16> = options.iter().map(|value| value.is_some() as i16).collect();
            let values: Vec<_> = options.into_iter().flatten().collect();
            column
                .typed::<$type>()
                .write_batch(&values, Some(&levels), None)?;
            column.close()?;
        }};
    }
    let text = |value: &str| ByteArray::from(value.as_bytes().to_vec());
    let each = logs.iter();

    column!(ByteArrayType, req each.clone().map(|_| text(node)).collect::<Vec<_>>());
    column!(ByteArrayType, req each.clone().map(|_| text(region)).collect::<Vec<_>>());
    column!(ByteArrayType, opt each.clone().map(|l| l.trace_id.map(|id| text(&hex(&id)))).collect::<Vec<_>>());
    column!(ByteArrayType, opt each.clone().map(|l| l.span_id.map(|id| text(&hex(&id)))).collect::<Vec<_>>());
    column!(Int64Type, req each.clone().map(|l| l.time_unix_us).collect::<Vec<_>>());
    column!(ByteArrayType, req each.clone().map(|l| text(&l.body)).collect::<Vec<_>>());

    group.close()?;
    Ok(writer.into_inner()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn config(vars: &[(&str, &str)]) -> anyhow::Result<Option<Config>> {
        let map: HashMap<&str, &str> = vars.iter().copied().collect();
        Config::from_lookup(|name| map.get(name).map(|value| value.to_string()))
    }

    #[test]
    fn off_by_default_and_off_is_none() {
        assert!(config(&[]).unwrap().is_none());
        assert!(config(&[("CELLD_OTEL", "off")]).unwrap().is_none());
    }

    #[test]
    fn on_defaults_to_bucket_thirty_days_full_sampling() {
        let config = config(&[("CELLD_OTEL", "1")]).unwrap().unwrap();
        assert_eq!(config.retention, Retention::Days(30));
        assert_eq!(config.sample_ratio, 1.0);
        assert!(config.bucket_override.is_none());
    }

    #[test]
    fn otlp_sink_is_refused_until_built() {
        assert!(config(&[("CELLD_OTEL", "1"), ("CELLD_OTEL_SINK", "otlp")]).is_err());
    }

    #[test]
    fn retention_parses_days_and_none() {
        let days = config(&[("CELLD_OTEL", "1"), ("CELLD_OTEL_RETENTION", "7d")]);
        assert_eq!(days.unwrap().unwrap().retention, Retention::Days(7));
        let none = config(&[("CELLD_OTEL", "1"), ("CELLD_OTEL_RETENTION", "none")]);
        assert_eq!(none.unwrap().unwrap().retention, Retention::None);
        assert!(config(&[("CELLD_OTEL", "1"), ("CELLD_OTEL_RETENTION", "0d")]).is_err());
    }

    #[test]
    fn sampler_ratio_parses_and_bounds() {
        let half = config(&[
            ("CELLD_OTEL", "1"),
            ("OTEL_TRACES_SAMPLER", "traceidratio"),
            ("OTEL_TRACES_SAMPLER_ARG", "0.5"),
        ]);
        assert_eq!(half.unwrap().unwrap().sample_ratio, 0.5);
        assert!(config(&[
            ("CELLD_OTEL", "1"),
            ("OTEL_TRACES_SAMPLER", "traceidratio"),
            ("OTEL_TRACES_SAMPLER_ARG", "1.5"),
        ])
        .is_err());
    }

    #[test]
    fn civil_dates_partition_correctly() {
        // 2026-08-07 is day 20672 of the epoch.
        assert_eq!(civil_from_days(20_672), (2026, 8, 7));
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn parquet_roundtrips_the_schema() {
        use parquet::file::reader::FileReader;
        use parquet::file::reader::SerializedFileReader;

        let ids = TraceIds {
            trace_id: [0xab; 16],
            span_id: [0xcd; 8],
        };
        let mut span = Span::new(ids, "celld.fetch", KIND_SERVER);
        span.duration_us = 1_234;
        span.request_id = Some("r-1".into());
        span.queue_wait_us = Some(56);
        let bytes = encode_spans(&[span], "n1", "lab").unwrap();

        let reader = SerializedFileReader::new(bytes::Bytes::from(bytes)).unwrap();
        assert_eq!(reader.metadata().file_metadata().num_rows(), 1);
        let rows: Vec<_> = reader
            .get_row_iter(None)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let row = rows[0].to_string();
        assert!(row.contains(&"ab".repeat(16)), "{row}");
        assert!(row.contains("duration_us: 1234"), "{row}");
        assert!(row.contains("request_id: \"r-1\""), "{row}");
        assert!(row.contains("parent_span_id: null"), "{row}");
    }

    #[test]
    fn logs_roundtrip_with_trace_correlation() {
        use parquet::file::reader::FileReader;
        use parquet::file::reader::SerializedFileReader;

        let log = Log {
            trace_id: Some([0xab; 16]),
            span_id: None,
            time_unix_us: 42,
            body: "otel-log-line".into(),
        };
        let bytes = encode_logs(&[log], "n1", "lab").unwrap();
        let reader = SerializedFileReader::new(bytes::Bytes::from(bytes)).unwrap();
        let rows: Vec<_> = reader
            .get_row_iter(None)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let row = rows[0].to_string();
        assert!(row.contains("otel-log-line"), "{row}");
        assert!(row.contains(&"ab".repeat(16)), "{row}");
        assert!(row.contains("span_id: null"), "{row}");
    }

    #[test]
    fn log_bodies_are_capped_on_a_char_boundary() {
        let mut body = "x".repeat(LOG_BODY_CAP + 100);
        cap_body(&mut body);
        assert_eq!(body.len(), LOG_BODY_CAP);
        // A multi-byte char straddling the cap truncates short, not split.
        let mut multibyte = "x".repeat(LOG_BODY_CAP - 1);
        multibyte.push('é');
        multibyte.push_str(&"y".repeat(50));
        cap_body(&mut multibyte);
        assert!(multibyte.len() < LOG_BODY_CAP);
        assert!(multibyte.is_char_boundary(multibyte.len()));
    }

    #[test]
    fn object_keys_partition_by_hour() {
        // 2026-08-07T14:00:07Z, in microseconds.
        let key = object_key(TRACES_PREFIX, "n1", 1_786_111_207_000_000);
        assert!(
            key.starts_with("telemetry/traces/n1/2026/08/07/14/"),
            "{key}"
        );
        assert!(key.ends_with(".parquet"));
    }
}
