//! Stateless V8 runtime adapter.
//!
//! Lifecycle code publishes or drops this handle. Warm requests go directly
//! to the already-published worker queue; they do not round-trip through the
//! core actor when no lifecycle decision is required.

use crate::asyncrt;
use crate::js::{self, HttpResponse, Worker, WorkerConfig, WorkerConfigOptions};
use anyhow::{anyhow, Context};
use std::sync::{mpsc, Arc, Mutex, Once};

struct Job {
    url: String,
    method: String,
    body: Vec<u8>,
    headers: Vec<(String, String)>,
    reply: tokio::sync::oneshot::Sender<anyhow::Result<HttpResponse>>,
}

#[derive(Clone)]
pub struct StatelessRuntime {
    tx: mpsc::Sender<Job>,
}

impl StatelessRuntime {
    /// Initialize V8 once and publish a shared queue only after every isolate
    /// has compiled the module successfully.
    pub fn start(source: String, workers: usize, node: String) -> anyhow::Result<Self> {
        if workers == 0 {
            return Err(anyhow!("stateless runtime requires at least one worker"));
        }
        static V8_INIT: Once = Once::new();
        V8_INIT.call_once(js::Engine::init);

        let config = Arc::new(WorkerConfig::new(WorkerConfigOptions {
            src: source,
            script_name: "celld2-main".into(),
            do_classes: Vec::new(),
            bindings: Vec::new(),
            r2_bindings: Vec::new(),
            ai_binding: None,
            vars: Vec::new(),
            node,
            text: Vec::new(),
            compat: js::Compat::default(),
        }));
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

        for worker_index in 0..workers {
            let config = config.clone();
            let jobs = rx.clone();
            let ready = ready_tx.clone();
            std::thread::Builder::new()
                .name(format!("celld2-worker-{worker_index}"))
                .spawn(move || {
                    asyncrt::init();
                    let mut worker = match Worker::load_config(config, &[]) {
                        Ok(worker) => {
                            let _ = ready.send(Ok(()));
                            worker
                        }
                        Err(error) => {
                            let _ = ready.send(Err(format!("{error:#}")));
                            return;
                        }
                    };
                    loop {
                        let job = {
                            let receiver = jobs.lock().expect("stateless worker queue poisoned");
                            receiver.recv()
                        };
                        let Ok(job) = job else {
                            break;
                        };
                        if let Err(error) = worker.fetch_and_reply_id(
                            &job.url,
                            &job.method,
                            &job.body,
                            &job.headers,
                            None,
                            job.reply,
                        ) {
                            tracing::warn!(%error, worker_index, "stateless Worker reload failed");
                        }
                    }
                })
                .with_context(|| format!("spawn stateless worker {worker_index}"))?;
        }
        drop(ready_tx);
        for _ in 0..workers {
            match ready_rx
                .recv()
                .context("stateless Worker exited during startup")?
            {
                Ok(()) => {}
                Err(error) => return Err(anyhow!("stateless Worker failed to load: {error}")),
            }
        }
        Ok(Self { tx })
    }

    pub async fn fetch(
        &self,
        url: String,
        method: String,
        body: Vec<u8>,
        headers: Vec<(String, String)>,
    ) -> anyhow::Result<HttpResponse> {
        let (reply, receive) = tokio::sync::oneshot::channel();
        self.tx
            .send(Job {
                url,
                method,
                body,
                headers,
                reply,
            })
            .map_err(|_| anyhow!("stateless Worker pool stopped"))?;
        receive.await.context("stateless Worker dropped response")?
    }
}
