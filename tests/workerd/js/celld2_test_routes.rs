// SPDX-License-Identifier: Apache-2.0
//
// The Durable Object test-route dispatcher, for celld2.
//
// `web_platform.rs` needs somewhere for `env.NS.get(id).fetch()` to land, and
// in celld that comes from the actor-SQLite runtime fixture. The rest of that
// fixture is built on celld's internals -- `crate::ownership`, `crate::s3`,
// `crate::proxy`, `crate::PeerClient` -- which celld2 does not have and should
// not grow: those decisions moved into the deterministic core, which is the
// whole point of the rewrite. Porting the fixture would mean recreating the
// architecture it was written against.
//
// So this is that file's first 138 lines and nothing else: the part that is
// about routing a DO call in-process, which both engines do the same way.
// Taken verbatim so it stays diffable against the original.

use super::{
    init_engine_for_tests, next_do_request_id, parse_request_id, request_id_string, CellJob,
    Compat, DoCallReq, FetchRequest, RpcCallReq, Worker, WorkerConfig,
    WorkerConfigOptions,
};
use crate::{asyncrt, storage};
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};

static NEXT_DATABASE: AtomicU64 = AtomicU64::new(1);
static TEST_ROUTES: OnceLock<Mutex<HashMap<String, std::sync::mpsc::Sender<CellJob>>>> =
    OnceLock::new();
static INSTALL_TEST_ROUTES: Once = Once::new();
// These process-global routes model the production router, but individual
// cases install and remove entries from the same map. Running those cases in
// parallel lets one teardown remove or shadow another case's route, turning a
// one-second cancellation assertion into the five-minute handler budget (or a
// permanently waiting subrequest). Production requests do not mutate a test
// route registry, so serialize only this fixture family.
static TEST_ROUTE_CASE: Mutex<()> = Mutex::new(());

fn lock_test_route_case() -> std::sync::MutexGuard<'static, ()> {
    TEST_ROUTE_CASE.lock().unwrap()
}

pub(super) fn test_routes(
) -> &'static Mutex<HashMap<String, std::sync::mpsc::Sender<CellJob>>> {
    TEST_ROUTES.get_or_init(|| Mutex::new(HashMap::new()))
}

#[test]
fn cancellation_request_ids_are_unique_and_lossless_across_the_js_http_boundary() {
    let first = next_do_request_id();
    let second = next_do_request_id();
    assert_ne!(first, second);
    assert_eq!(parse_request_id(&request_id_string(first)), Some(first));
    assert_eq!(parse_request_id(&request_id_string(second)), Some(second));
    assert_eq!(request_id_string(first).len(), 32);
}

/// Resolve a route for `scope`: exact match, then a per-class wildcard
/// (`Class:*`) for callers that cannot know the hashed id ahead of time, then
/// the global wildcard. Shared by the fetch and RPC routers — they had
/// diverged, so a class-wildcard route worked for `fetch()` but not for an
/// RPC method on the same object.
fn resolve_test_route(
    routes: &HashMap<String, std::sync::mpsc::Sender<CellJob>>,
    scope: &str,
) -> Option<std::sync::mpsc::Sender<CellJob>> {
    if let Some(route) = routes.get(scope) {
        return Some(route.clone());
    }
    if let Some((class, _)) = scope.split_once(':') {
        if let Some(route) = routes.get(&format!("{class}:*")) {
            return Some(route.clone());
        }
    }
    routes.get("*").cloned()
}

pub(super) fn install_test_routes() {
    INSTALL_TEST_ROUTES.call_once(|| {
        let (do_sender, mut do_receiver) =
            tokio::sync::mpsc::unbounded_channel::<DoCallReq>();
        super::set_do_call_tx(do_sender);
        std::thread::spawn(move || {
            while let Some(request) = do_receiver.blocking_recv() {
                let routes = test_routes().lock().unwrap();
                let route = resolve_test_route(&routes, &request.scope);
                drop(routes);
                let Some(route) = route else {
                    let _ = request
                        .reply
                        .send(Err(anyhow::anyhow!("no test route for {}", request.scope)));
                    continue;
                };
                if let (Some(request_id), Some(cancel)) =
                    (request.request_id, request.cancel)
                {
                    // Deliver the abort through the global PENDING_ABORTS set,
                    // which every run loop polls once per 10ms turn and cannot
                    // miss. An in-band AbortFetch on the route, by contrast, has
                    // to be drained off the shared receiver at the right moment
                    // and is lost under load — leaving a producing request hung.
                    // Holding no Sender clone here also keeps teardown race-free.
                    std::thread::spawn(move || {
                        if cancel.blocking_recv().is_ok() {
                            super::abort_request(request_id);
                        }
                    });
                }
                let _ = route.send(CellJob::Fetch {
                    request_id: request.request_id,
                    scope: request.scope,
                    name: request.name,
                    url: request.url,
                    method: request.method,
                    body: request.body,
                    headers: request.headers,
                    reply: request.reply,
                });
            }
        });

        let (rpc_sender, mut rpc_receiver) =
            tokio::sync::mpsc::unbounded_channel::<RpcCallReq>();
        super::set_rpc_call_tx(rpc_sender);
        std::thread::spawn(move || {
            while let Some(request) = rpc_receiver.blocking_recv() {
                let routes = test_routes().lock().unwrap();
                let route = resolve_test_route(&routes, &request.scope);
                drop(routes);
                let Some(route) = route else {
                    let _ = request
                        .reply
                        .send(Err(anyhow::anyhow!("no test route for {}", request.scope)));
                    continue;
                };
                let _ = route.send(CellJob::Rpc {
                    scope: request.scope,
                    name: request.name,
                    method: request.method,
                    args: request.args,
                    reply: request.reply,
                });
            }
        });
    });
}
