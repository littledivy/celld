//! Host facilities that can affect LTX scheduling or timestamps.

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type HostFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
type BlockingJob = Box<dyn FnOnce() + Send>;
type NowUnixMillis = dyn Fn() -> i64 + Send + Sync;
type FileAge = dyn Fn(&Path) -> io::Result<Duration> + Send + Sync;
type ReadFile = dyn Fn(PathBuf) -> HostFuture<io::Result<Vec<u8>>> + Send + Sync;
type RunBlocking = dyn Fn(BlockingJob) -> HostFuture<Result<(), HostTaskError>> + Send + Sync;

/// A failure to dispatch or join one host blocking job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostTaskError {
    message: String,
}

impl HostTaskError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for HostTaskError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for HostTaskError {}

struct Inner {
    now_unix_millis: Arc<NowUnixMillis>,
    file_age: Arc<FileAge>,
    read_file: Arc<ReadFile>,
    run_blocking: Arc<RunBlocking>,
    #[cfg(celld_internal_tests)]
    drop_compaction_input: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// The clock and executor facilities used by the LTX engine.
///
/// The default uses the host clock, filesystem, and Tokio executor. A caller
/// can inject one object when it needs to own these observations and jobs.
#[derive(Clone)]
pub struct LtxHost {
    inner: Arc<Inner>,
}

impl LtxHost {
    /// Creates an injected host from four cohesive facilities.
    pub fn new<N, A, R, RF, B, BF>(now: N, age: A, read: R, blocking: B) -> Self
    where
        N: Fn() -> i64 + Send + Sync + 'static,
        A: Fn(&Path) -> io::Result<Duration> + Send + Sync + 'static,
        R: Fn(PathBuf) -> RF + Send + Sync + 'static,
        RF: Future<Output = io::Result<Vec<u8>>> + Send + 'static,
        B: Fn(BlockingJob) -> BF + Send + Sync + 'static,
        BF: Future<Output = Result<(), HostTaskError>> + Send + 'static,
    {
        Self {
            inner: Arc::new(Inner {
                now_unix_millis: Arc::new(now),
                file_age: Arc::new(age),
                read_file: Arc::new(move |path| Box::pin(read(path))),
                run_blocking: Arc::new(move |job| Box::pin(blocking(job))),
                #[cfg(celld_internal_tests)]
                drop_compaction_input: Arc::new(|| false),
            }),
        }
    }

    /// Install the S1 compaction tooth. The callback is absent from ordinary
    /// builds and is queried only while a test compaction selects its inputs.
    #[cfg(celld_internal_tests)]
    pub fn with_compaction_input_drop(
        mut self,
        armed: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("a fresh LtxHost has one owner")
            .drop_compaction_input = Arc::new(armed);
        self
    }

    #[cfg(celld_internal_tests)]
    pub(crate) fn drop_compaction_input(&self) -> bool {
        (self.inner.drop_compaction_input)()
    }

    /// Returns the current wall time as Unix milliseconds.
    pub fn now_unix_millis(&self) -> i64 {
        (self.inner.now_unix_millis)()
    }

    /// Returns the age of one file according to the host wall-clock view.
    pub fn file_age(&self, path: &Path) -> io::Result<Duration> {
        (self.inner.file_age)(path)
    }

    /// Reads one compactor input through the host executor.
    pub async fn read_file(&self, path: impl Into<PathBuf>) -> io::Result<Vec<u8>> {
        (self.inner.read_file)(path.into()).await
    }

    /// Runs one CPU or filesystem job through the host blocking executor.
    pub async fn run_blocking<T, F>(&self, operation: F) -> Result<T, HostTaskError>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let (send, receive) = tokio::sync::oneshot::channel();
        let job = Box::new(move || {
            let output = std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation))
                .map_err(|_| HostTaskError::new("the host blocking job panicked"));
            let _ = send.send(output);
        });
        (self.inner.run_blocking)(job).await?;
        receive
            .await
            .map_err(|_| HostTaskError::new("the host blocking job stopped without a result"))?
    }
}

// This is the lower crate's production and stand-alone-test backend. celld
// injects an execution-domain-backed host on every engine path.
#[allow(clippy::disallowed_methods)]
impl Default for LtxHost {
    fn default() -> Self {
        Self::new(
            || {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|duration| duration.as_millis() as i64)
                    .unwrap_or(0)
            },
            |path| {
                let modified = std::fs::metadata(path)?.modified()?;
                Ok(SystemTime::now()
                    .duration_since(modified)
                    .unwrap_or(Duration::ZERO))
            },
            |path| async move { tokio::fs::read(path).await },
            |job| async move {
                tokio::task::spawn_blocking(job)
                    .await
                    .map_err(|error| HostTaskError::new(error.to_string()))
            },
        )
    }
}
