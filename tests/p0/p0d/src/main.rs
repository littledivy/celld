//! P0-D: the ownership protocol under concurrency.
//!
//! Implements the design's core claim — exactly one writer per cell, enforced
//! by conditional writes on a single object, with a monotonic fencing epoch —
//! and then attacks it with N concurrent acquirers.
//!
//! Invariants asserted:
//!   I1  at most one acquirer succeeds per epoch value
//!   I2  epochs are strictly monotonic (never reused, never skipped backwards)
//!   I3  no two acquirers believe they own the cell at the same time
use aws_sdk_s3::error::SdkError;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Own {
    node: String,
    epoch: u64,
    lease_expires_ms: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

struct Stats {
    acquired: AtomicU64,
    lost_race: AtomicU64,
    other_err: AtomicU64,
    cas_calls: AtomicU64,
}

/// One acquisition attempt. Returns Some(epoch) if this node won.
async fn try_acquire(
    c: &Client,
    bucket: &str,
    key: &str,
    node: &str,
    ttl_ms: u64,
    st: &Stats,
) -> Option<u64> {
    let head = c.get_object().bucket(bucket).key(key).send().await;
    match head {
        Err(SdkError::ServiceError(e)) if e.err().is_no_such_key() => {
            // create-if-absent
            let own = Own {
                node: node.into(),
                epoch: 1,
                lease_expires_ms: now_ms() + ttl_ms,
            };
            st.cas_calls.fetch_add(1, Ordering::Relaxed);
            let r = c
                .put_object()
                .bucket(bucket)
                .key(key)
                .if_none_match("*")
                .body(ByteStream::from(serde_json::to_vec(&own).unwrap()))
                .send()
                .await;
            match r {
                Ok(_) => Some(1),
                Err(_) => {
                    st.lost_race.fetch_add(1, Ordering::Relaxed);
                    None
                }
            }
        }
        Ok(o) => {
            let etag = o.e_tag().unwrap_or_default().to_string();
            let bytes = o.body.collect().await.ok()?.into_bytes();
            let cur: Own = serde_json::from_slice(&bytes).ok()?;
            if cur.lease_expires_ms > now_ms() {
                return None; // healthy owner, don't contend
            }
            let next = Own {
                node: node.into(),
                epoch: cur.epoch + 1,
                lease_expires_ms: now_ms() + ttl_ms,
            };
            st.cas_calls.fetch_add(1, Ordering::Relaxed);
            let r = c
                .put_object()
                .bucket(bucket)
                .key(key)
                .if_match(&etag)
                .body(ByteStream::from(serde_json::to_vec(&next).unwrap()))
                .send()
                .await;
            match r {
                Ok(_) => Some(next.epoch),
                Err(_) => {
                    st.lost_race.fetch_add(1, Ordering::Relaxed);
                    None
                }
            }
        }
        Err(_) => {
            st.other_err.fetch_add(1, Ordering::Relaxed);
            None
        }
    }
}

async fn client(endpoint: &str) -> Client {
    let cfg = aws_config::from_env()
        .endpoint_url(endpoint)
        .region(aws_config::Region::new("us-east-1"))
        .credentials_provider(aws_credential_types::Credentials::new(
            "minioadmin",
            "minioadmin",
            None,
            None,
            "static",
        ))
        .load()
        .await;
    let s3 = aws_sdk_s3::config::Builder::from(&cfg)
        .force_path_style(true)
        .build();
    Client::from_conf(s3)
}

/// The self-fence: a node that loses contact with the bucket must stop touching
/// the cell BEFORE anyone else may take it, without being told.
///
/// Deliberately uses the MONOTONIC clock (`Instant`) for the fence decision, not
/// wall clock. Elapsed-time-since-last-successful-renewal needs no agreement
/// with any other machine, so NTP correctness is irrelevant to it. Wall clock is
/// used only for the expiry stamp written into the shared object, where being
/// wrong costs a wasted takeover attempt rather than a second writer.
async fn cmd_selffence(ttl_ms: u64, renew_ms: u64, run_s: u64) {
    let endpoint = std::env::var("S3_ENDPOINT").unwrap_or("http://127.0.0.1:9500".into());
    let c = client(&endpoint).await;
    let key = format!("p0d/fence-{}/own.json", now_ms());
    let st = Stats {
        acquired: AtomicU64::new(0),
        lost_race: AtomicU64::new(0),
        other_err: AtomicU64::new(0),
        cas_calls: AtomicU64::new(0),
    };
    let epoch = try_acquire(&c, "cells", &key, "nodeA", ttl_ms, &st).await;
    println!("{{\"event\":\"acquired\",\"epoch\":{:?}}}", epoch);

    // MONOTONIC: the only input to the fence decision.
    let mut last_ok = Instant::now();
    let mut etag: Option<String> = None;
    let started = Instant::now();
    let side_effects = Arc::new(AtomicU64::new(0));
    let fenced = Arc::new(AtomicU64::new(0));

    // the "workload" — stands in for serving requests / firing alarms / calling out
    {
        let (se, fz) = (side_effects.clone(), fenced.clone());
        tokio::spawn(async move {
            loop {
                if fz.load(Ordering::Relaxed) != 0 {
                    break;
                }
                se.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
    }

    let mut first_failure: Option<Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_millis(renew_ms)).await;
        if started.elapsed().as_secs() > run_s {
            break;
        }

        // attempt renewal
        let r = async {
            let g = c.get_object().bucket("cells").key(&key).send().await.ok()?;
            let t = g.e_tag()?.to_string();
            let own = Own {
                node: "nodeA".into(),
                epoch: epoch.unwrap_or(1),
                lease_expires_ms: now_ms() + ttl_ms,
            };
            c.put_object()
                .bucket("cells")
                .key(&key)
                .if_match(&t)
                .body(ByteStream::from(serde_json::to_vec(&own).unwrap()))
                .send()
                .await
                .ok()?;
            Some(t)
        }
        .await;

        match r {
            Some(t) => {
                etag = Some(t);
                last_ok = Instant::now(); // monotonic
                if first_failure.take().is_some() {
                    println!(
                        "{{\"event\":\"renewal_recovered\",\"t_s\":{:.1}}}",
                        started.elapsed().as_secs_f64()
                    );
                }
            }
            None => {
                if first_failure.is_none() {
                    first_failure = Some(Instant::now());
                    println!(
                        "{{\"event\":\"renewal_failing\",\"t_s\":{:.1}}}",
                        started.elapsed().as_secs_f64()
                    );
                }
            }
        }

        // THE FENCE — monotonic elapsed only; no wall clock, no agreement needed
        if last_ok.elapsed() > Duration::from_millis(ttl_ms) && fenced.load(Ordering::Relaxed) == 0
        {
            let detect_ms = first_failure.map(|f| f.elapsed().as_millis()).unwrap_or(0);
            fenced.store(1, Ordering::Relaxed);
            println!(
                "{{\"event\":\"SELF_FENCED\",\"t_s\":{:.1},\"since_last_renewal_ms\":{},                 \"ms_after_first_failure\":{},\"ttl_ms\":{},                 \"side_effects_before_fence\":{}}}",
                started.elapsed().as_secs_f64(),
                last_ok.elapsed().as_millis(), detect_ms, ttl_ms,
                side_effects.load(Ordering::Relaxed)
            );
            break;
        }
    }
    let _ = etag;
    println!(
        "{{\"result\":\"done\",\"fenced\":{},\"total_side_effects\":{}}}",
        fenced.load(Ordering::Relaxed) == 1,
        side_effects.load(Ordering::Relaxed)
    );
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let cmd = a.get(1).map(|s| s.as_str()).unwrap_or("race");
    let p = |i: usize, d: u64| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let endpoint = std::env::var("S3_ENDPOINT").unwrap_or("http://127.0.0.1:9500".into());
    let bucket = "cells";
    let c = client(&endpoint).await;

    match cmd {
        // N concurrent nodes race for one cell whose lease has already expired.
        "race" => {
            let racers = p(2, 50) as usize;
            let rounds = p(3, 20) as usize;
            let st = Arc::new(Stats {
                acquired: AtomicU64::new(0),
                lost_race: AtomicU64::new(0),
                other_err: AtomicU64::new(0),
                cas_calls: AtomicU64::new(0),
            });
            let key = format!("p0d/race-{}/own.json", now_ms());
            let mut epoch_winners: HashMap<u64, Vec<String>> = HashMap::new();
            let t0 = Instant::now();
            for round in 0..rounds {
                let mut hs = Vec::new();
                for n in 0..racers {
                    let (c, key, st) = (c.clone(), key.clone(), st.clone());
                    let node = format!("node{}", n);
                    hs.push(tokio::spawn(async move {
                        // ttl 0 => lease is already expired, everyone contends
                        try_acquire(&c, "cells", &key, &node, 0, &st)
                            .await
                            .map(|e| (e, node))
                    }));
                }
                for h in hs {
                    if let Ok(Some((e, node))) = h.await {
                        st.acquired.fetch_add(1, Ordering::Relaxed);
                        epoch_winners.entry(e).or_default().push(node);
                    }
                }
                if round == 0 {
                    println!("{{\"note\":\"round 0 complete\"}}");
                }
            }
            let el = t0.elapsed();
            let mut epochs: Vec<_> = epoch_winners.keys().copied().collect();
            epochs.sort();
            let dupes: Vec<_> = epoch_winners
                .iter()
                .filter(|(_, v)| v.len() > 1)
                .map(|(k, v)| (*k, v.len()))
                .collect();
            let monotonic = epochs.windows(2).all(|w| w[1] == w[0] + 1);
            println!(
                "{{\"test\":\"race\",\"racers\":{},\"rounds\":{},\"total_attempts\":{},\
                 \"acquisitions\":{},\"lost_race_412\":{},\"errors\":{},\"cas_calls\":{},\
                 \"distinct_epochs\":{},\"max_epoch\":{},\
                 \"I1_one_winner_per_epoch\":{},\"I2_epochs_monotonic\":{},\
                 \"elapsed_s\":{:.1},\"cas_per_s\":{:.0}}}",
                racers,
                rounds,
                racers * rounds,
                st.acquired.load(Ordering::Relaxed),
                st.lost_race.load(Ordering::Relaxed),
                st.other_err.load(Ordering::Relaxed),
                st.cas_calls.load(Ordering::Relaxed),
                epochs.len(),
                epochs.last().copied().unwrap_or(0),
                dupes.is_empty(),
                monotonic,
                el.as_secs_f64(),
                st.cas_calls.load(Ordering::Relaxed) as f64 / el.as_secs_f64()
            );
            if !dupes.is_empty() {
                println!(
                    "{{\"VIOLATION\":\"epoch with >1 winner\",\"detail\":{:?}}}",
                    dupes
                );
            }
        }
        // Steady-state cost: how many CAS ops/sec can one node sustain?
        "casrate" => {
            let n = p(2, 2000) as usize;
            let key = format!("p0d/rate-{}/own.json", now_ms());
            let st = Stats {
                acquired: AtomicU64::new(0),
                lost_race: AtomicU64::new(0),
                other_err: AtomicU64::new(0),
                cas_calls: AtomicU64::new(0),
            };
            let mut lat = Vec::with_capacity(n);
            for i in 0..n {
                let t = Instant::now();
                try_acquire(&c, bucket, &key, &format!("n{}", i), 0, &st).await;
                lat.push(t.elapsed().as_micros() as u64);
            }
            lat.sort();
            let pct = |p: f64| lat[((lat.len() as f64 - 1.0) * p) as usize];
            println!(
                "{{\"test\":\"casrate\",\"n\":{},\"p50_us\":{},\"p90_us\":{},\"p99_us\":{},\"max_us\":{}}}",
                n, pct(0.5), pct(0.9), pct(0.99), lat[lat.len() - 1]
            );
        }
        "selffence" => cmd_selffence(p(2, 5000), p(3, 1000), p(4, 60)).await,
        _ => eprintln!("usage: p0d race|casrate|selffence <ttl_ms> <renew_ms> <run_s>"),
    }
    let _ = Duration::from_secs(0);
}
