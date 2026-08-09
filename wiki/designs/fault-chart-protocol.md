# Fault chart protocol (05, celld 0.2)

Preregistered procedure for the release fault-injection chart. Written
before the fleet exists so the analysis cannot drift toward whatever the
data happens to show. The first version of this chart measured a dead
ingress port and called it ownership movement (`649b779a`); every step here
exists to make that class of error impossible or visible.

## Claim under test

A well-configured celld deployment — health-checked load balancer in
front, cells spread across the fleet — loses a node with no warning and
clients see a blip measured in seconds, at a load that is a meaningful
fraction of measured capacity. The chart states: offered rate, node
off-time (measured), seconds with client-visible errors, and % of requests
lost.

## Environment

- 13 Vultr `vc2-4c-8gb`, one region, private overlay (tailscale):
  n1–n10 loaded (celld + rpo-writer fixture), n11 haproxy only
  (`lb-setup.sh`: round robin, `GET /health` every 500 ms, fall 2 rise 2),
  n12–n13 drivers. Nothing else runs on n11–n13.
- Drivers get `ulimit -n 65536` and deno; collector runs from a repo
  checkout so the commit is stamped into the data.
- config.env deltas from the 20260804 fleet: `LAB_NODE_COUNT=13`,
  `LAB_LOADED_NODE_COUNT=10`, fresh dated `LAB_PREFIX` and bucket.

## Procedure

1. Provision, setup, overlay (interactive), upload, configure,
   deploy-rpo-writer, start-loaded, lb-setup.sh on n11.
2. **Capacity**: `capacity-sweep.sh` from n12 through the LB
   (c = 256, 512, 1024, 2048), then once against a single node directly to
   price the LB hop. Record the table in the data commit. The knee is the
   last step whose rps gain over the previous step is ≥ 10%.
3. **Rate**: 70% of the knee, rounded down to 5k. If one 4-vCPU driver
   cannot pace it alone (driverBusyMax > 60% in a 60 s trial), split the
   rate across n12 + n13 (`fault-merge.ts`; the second driver runs
   `--control 1` so the schedule fires once).
4. **Control run**: 10 minutes at the chosen rate, `--control 1`, no
   faults. Accept the environment only if: zero seconds with errors,
   driverBusyMax ≤ 60%, lbBusyMax ≤ 70%, no body mismatches, no down
   seconds. A failed control is a configuration bug, not a result.
5. **Fault runs**, 10 minutes each, same rate, victims fixed in advance:
   - A: `--reboot n3@150 --reboot n6@390 --reboot n7@395`
   - B: `--reboot n3@150 --reboot n6@390 --reboot n7@391`
   Three repetitions of whichever schedule reads better; **publish the run
   with the median total failures** and commit all runs' JSON.
6. Render with `fault.ts`; regenerate `wiki/launch/charts/05-fault.svg`
   and correct the fault section of `lab-charts.md` in the same commit as
   the data.

## Instruments, and how each is ruled out

| Threat | Control |
| --- | --- |
| name not actually routed (the 649b779a bug) | startup fixture probe fail-stops; request path `/w/<name>` is what rpo-writer routes |
| wall of wrong-payload 200s | 1 rps body verifier, fail-stops the run |
| driver is the bottleneck | per-second `/proc/stat` on driver in the data; abort threshold above |
| LB is the bottleneck | same, via `--lb-ssh`; single-node sweep prices the hop |
| single event loop saturates | sharded workers; local smoke held 20k rps ± 0.2% on 4 shards |
| ownership luck (victim owned few cells) | failedCells records distinct cells per blip; victims fixed in advance |
| off-time asserted, not measured | 1 s direct health probes; bands drawn only from probe data |
| ambient noise read as fault signal | control run gate |
| clock skew across shards/drivers | shared epoch t0; merge tool flags down-set disagreement between drivers |

## Out of scope, deliberately

Saturation behaviour (the shedding chart owns it), graceful shutdown
(no SIGTERM handler in 0.2 — a planned restart costs what a crash costs;
0.3 material), and multi-region.
