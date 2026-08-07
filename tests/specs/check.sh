#!/usr/bin/env bash
# Run Heyang Zhou's TLA+ specs of the lease/persistence protocol against
# their expected verdicts. On-demand, not CI: the specs are a dated snapshot
# (see README.md's provenance and delta ledger), and the point of this
# script is that re-running them after a protocol change is one command.
#
#   ./check.sh          the fast set (~15s)
#   ./check.sh --full   adds CelldLeaseFixed (~6 min) and ThreeNodeFixed
#                       (much longer); both must pass exhaustively
#
# Expected FAIL configs are teeth: each models a bug the protocol had
# (BUG-1..4, the pre-C1/C2/C3 gate) or a deliberately broken checker, and a
# model that stops catching it has lost its tooth.
set -euo pipefail
cd "$(dirname "$0")"

JAR_URL=https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar
JAR_SHA256=e22f8ffb4bacdea0a871f444dd94fe5fb0d8013b3388ae39e82e26f852c735d5

if [ ! -f tla2tools.jar ]; then
  echo "fetching tla2tools.jar (v1.8.0)"
  curl -fsSL -o tla2tools.jar "$JAR_URL"
fi
echo "$JAR_SHA256  tla2tools.jar" | shasum -a 256 -c - >/dev/null

# config  module  expectation
FAST_SET=(
  "SmallFixed.cfg            CelldLease.tla          pass"
  "CelldLease.cfg            CelldLease.tla          fail"  # shipped pre-fix: BUG-1/BUG-2 split brain
  "SmallShipped.cfg          CelldLease.tla          fail"  # same, small config
  "ReviewGap.cfg             CelldLease.tla          fail"  # BUG-3: expired install
  "CelldNodeLifecycle.cfg    CelldNodeLifecycle.tla  pass"
  "LifecycleLazy.cfg         CelldNodeLifecycle.tla  pass"
  "ZombieNode.cfg            CelldNodeLifecycle.tla  fail"  # BUG-4: dead-forever node
  "Proposed.cfg              CelldPersistence.tla    pass"  # C1+C2+C3 (shipped 2026-08-06)
  "ProposedSplitBrain.cfg    CelldPersistence.tla    pass"  # ... even under split brain
  "CelldPersistence.cfg      CelldPersistence.tla    fail"  # pre-C1/C2/C3 defaults: FailedIsNotServed
  "GateOnlySplitBrain.cfg    CelldPersistence.tla    fail"
  "only-owncheck.cfg         CelldPersistence.tla    fail"  # C1 alone is not enough
  "MissCellRpc.cfg           CelldPersistence.tla    fail"  # ungated channels are load-bearing
  "MissWsSelf.cfg            CelldPersistence.tla    fail"
  "BrokenEpochPrefixFence.cfg    CelldPersistence.tla fail" # checker self-tests, on the FIXED base:
  "BrokenRestorePicksLowest.cfg  CelldPersistence.tla fail" #   each isolates its own break
  "BrokenReuseAnySnapshot.cfg    CelldPersistence.tla fail"
  "BrokenPreviousEpochReuse.cfg  CelldPersistence.tla pass" # belt-and-braces: the took_over guard is redundant under epoch monotonicity (upstream README)
  "SealedRestore.cfg             CelldPersistence.tla pass" # the epoch seal: post-seal stale uploads never resurrect
  "UnsealedRestore.cfg           CelldPersistence.tla fail" # same protocol without the seal: the empty-epoch resurrection
)
FULL_SET=(
  "CelldLeaseFixed.cfg       CelldLease.tla          pass"
  "ThreeNodeFixed.cfg        CelldLease.tla          pass"
)

set_name=("${FAST_SET[@]}")
if [ "${1:-}" = "--full" ]; then
  set_name+=("${FULL_SET[@]}")
fi

failures=0
for entry in "${set_name[@]}"; do
  read -r config module expected <<<"$entry"
  start=$(date +%s)
  if java -XX:+UseParallelGC -cp tla2tools.jar tlc2.TLC -workers auto \
    -deadlock -config "$config" "$module" >/tmp/tlc-check.txt 2>&1; then
    got=pass
  else
    got=fail
  fi
  elapsed=$(($(date +%s) - start))
  if [ "$got" = "$expected" ]; then
    echo "ok   $config ($got, ${elapsed}s)"
  else
    echo "BAD  $config: expected $expected, got $got (${elapsed}s)"
    tail -20 /tmp/tlc-check.txt
    failures=$((failures + 1))
  fi
done

if [ "$failures" -ne 0 ]; then
  echo "$failures config(s) off their expected verdict"
  exit 1
fi
echo "all verdicts as expected"
