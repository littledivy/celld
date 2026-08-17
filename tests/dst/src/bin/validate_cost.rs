//! Throwaway: how long does one validate() take at N resident cells?
use celld_logic::{on_event, CasOutcome, Config, Effect, Event, RestoreOutcome, State};
use std::time::Instant;

fn main() {
    for n in [100usize, 1_000, 10_000, 50_000] {
        let mut state = State::new(
            "bench",
            Config {
                ownership_on_evict: celld_logic::OwnershipOnEvict::Sticky,
                max_resident: n,
                max_evictions: 4,
                max_releases: 4,
                max_outbound_websockets: 32,
                alarm_resident_ms: 0,
                max_activations: n,
                require_node_lease: false,
                peer_protocol: 2,
                operation_deadline_ms: None,
                idle_evict_ms: None,
                pressure: Default::default(),
            },
        );
        for i in 0..n {
            let cell = format!("cell-{i}");
            let mut effects = on_event(
                &mut state,
                Event::Request {
                    request: i as u64,
                    cell: cell.clone(),
                },
            );
            while let Some(effect) = effects.pop() {
                let next = match effect {
                    Effect::ReadOwner { op, .. } => Event::OwnerRead {
                        op,
                        now_ms: 0,
                        result: Ok(None),
                    },
                    Effect::CasOwner { op, .. } => Event::OwnerCasCompleted {
                        op,
                        result: Ok(CasOutcome::Applied),
                    },
                    Effect::Restore { op, .. } => Event::RestoreCompleted {
                        op,
                        result: Ok(RestoreOutcome {
                            restored: false,
                            alarm: None,
                        }),
                    },
                    Effect::StartRuntime { op, .. } => Event::RuntimeStarted {
                        op,
                        isolate: None,
                        result: Ok(()),
                    },
                    Effect::Publish { op, .. } => Event::Published { op, result: Ok(()) },
                    _ => continue,
                };
                effects.extend(on_event(&mut state, next));
            }
        }
        let start = Instant::now();
        let rounds = 200;
        for _ in 0..rounds {
            state.validate().unwrap();
        }
        let validate = start.elapsed() / rounds;

        // What one already-resident DO request costs the actor: a route
        // decision plus the activity completion, which is two drives.
        let start = Instant::now();
        let rounds = 2_000u32;
        for i in 0..rounds {
            let request = 1_000_000 + i as u64;
            on_event(
                &mut state,
                Event::Request {
                    request,
                    cell: "cell-0".into(),
                },
            );
            on_event(&mut state, Event::ActivityFinished { request });
        }
        let per_request = start.elapsed() / rounds;
        println!(
            "{n:>6} cells: validate {validate:>10.1?} | route+finish {per_request:>8.1?} \
             => {:>7.0} rps with validate, {:>8.0} without",
            1.0 / (per_request + validate * 2).as_secs_f64(),
            1.0 / per_request.as_secs_f64(),
        );
    }
}
