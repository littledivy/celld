#!/usr/bin/env bash
# Run Heyang Zhou's TLA+ specs of the lease/persistence protocol against
# their expected verdicts. On-demand, not CI: the specs are a dated snapshot
# (see README.md's provenance and delta ledger), and the point of this
# script is that re-running them after a protocol change is one command.
#
#   ./check.sh          the bounded fast set
#   ./check.sh --full   adds CelldLeaseFixed (~77 min under the fold spec)
#   CELLD_TLC_BIG_HOST=1 adds ThreeNodeFixed (needs a big host)
#                       and both additions must pass exhaustively
#
# Expected FAIL configs are teeth: each models a bug the protocol had
# (BUG-1..4, the pre-C1/C2/C3 gate) or a deliberately broken checker, and a
# model that stops catching it has lost its tooth.
set -euo pipefail
cd "$(dirname "$0")"

JAR_URL=https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar
# Upstream's v1.8.0 is a rolling pre-release whose assets get rebuilt; the
# pin tracks the current asset (last verified 2026-08-13, asset updated
# upstream 2026-08-11) and the pinned VERDICTS below are the real oracle —
# a TLC that disagrees with them fails this script loudly.
JAR_SHA256=ab323b79802aedc3203b3f9af37c6aca3ed43f4e0225b36f2aa77b26de46c05f

if [ ! -f tla2tools.jar ]; then
  echo "fetching tla2tools.jar (v1.8.0)"
  curl -fsSL -o tla2tools.jar "$JAR_URL"
fi
echo "$JAR_SHA256  tla2tools.jar" | shasum -a 256 -c - >/dev/null

# config  module  expectation  optional-exact-violation
FAST_SET=(
  "SmallFixed.cfg            CelldLease.tla          pass"
  "CelldLease.cfg            CelldLease.tla          fail"  # shipped pre-fix: BUG-1/BUG-2 split brain
  "SmallShipped.cfg          CelldLease.tla          fail"  # same, small config
  "ReviewGap.cfg             CelldLease.tla          fail NeverInstallExpiredLease"  # BUG-3: expired install
  "CelldNodeLifecycle.cfg    CelldNodeLifecycle.tla  pass"
  "ZombieNode.cfg            CelldNodeLifecycle.tla  fail"  # BUG-4: dead-forever node
  "BrokenLeaseTakeoverSkipsGate.cfg CelldLease.tla      fail NoTailLoss" # the folded takeover gate: a seize over an open log loses the tail
  "BrokenLeaseRenewalDropsLog.cfg CelldLease.tla        fail NoTailLoss" # renewals must carry the folded log fields through unchanged
  "BrokenLeaseInstallOverOpen.cfg CelldLease.tla        fail NoTailLoss" # recovery-before-install: an install may not erase an open predecessor log
  "BrokenLeaseGcDeletesOpenLog.cfg CelldLease.tla       fail NoTailLoss" # dead-lease GC must tombstone a folded record, never delete it
  "BrokenLeaseFenceOnLiveStore.cfg CelldLease.tla       fail ServingWithinPublishedLease" # #89: a throttled renewal buys no serving grace
  "Proposed.cfg              CelldPersistence.tla    pass"  # C1+C2+C3 (shipped 2026-08-06)
  "BrokenResponseEventDelta.cfg CelldPersistence.tla fail"  # #138: a reader starts inside the durability window
  "BrokenWsEventDelta.cfg    CelldPersistence.tla    fail"  # #145: a hibernatable frame trails only its own handler's write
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
  "CelldWriterGeneration.cfg     CelldWriterGeneration.tla pass" # every wake takes a fresh transaction-ID namespace (#158)
  "BrokenEvictionReusesEpoch.cfg CelldWriterGeneration.tla fail" # same-epoch wake mixes two LTX lineages in one remote prefix
  "CelldAckFence.cfg             CelldAckFence.tla    pass" # PROPOSED ack fence: ensemble arbitrates fleet proofs, C1 keeps bucket proofs
  "AckFenceV0.cfg                CelldAckFence.tla    fail" # v0 as shipped (history): the resume-vs-release race lost an acked write DESPITE C1
  "BrokenResumeReusesEpoch.cfg   CelldAckFence.tla    fail" # the released fast path needs the resume fix
  "BrokenBucketAckSkipsRead.cfg  CelldAckFence.tla    fail" # C1 stays load-bearing on the bucket path
  "AckFenceBeltAndBraces.cfg     CelldAckFence.tla    pass" # alternative fix: released takeovers recover (needs released_by)
  "CelldLogTier.cfg              CelldLogTier.tla     pass" # PROPOSED in-fleet log tier (wiki/designs/optimizing-writes.md)
  "BrokenLogZombieAppend.cfg     CelldLogTier.tla     fail" # obligation #2: follower seal marks are load-bearing
  "BrokenLogReconfigNoFlush.cfg  CelldLogTier.tla     fail" # the empty join requires the force-tier
  "BrokenLogTakeoverBlind.cfg    CelldLogTier.tla     fail" # takeover must consult the log record
  "BrokenLogAckLocal.cfg         CelldLogTier.tla     fail" # the E1 seal trap: gate-off without the tier
  "BrokenLogCertifyUnsealed.cfg  CelldLogTier.tla     fail" # certify only from a sealed member
  "BrokenLogBundleCreditNoCheck.cfg CelldLogTier.tla  fail" # bundle credits require the post-PUT record check (bundle_credit_allowed)
  "BrokenLogBundleGcBlind.cfg    CelldLogTier.tla     fail" # bundle GC deletes only per-cell-covered bundles (bundle_deletable)
  "BrokenLogRecoveryEpochFilter.cfg CelldLogTier.tla  fail" # recovery gathers EVERY retained bundle, not one epoch's
  "BrokenLogFragmentGcOpen.cfg   CelldLogTier.tla     fail" # fragment GC never collects the open current-epoch witness (fragment_closed)
  "BrokenLogGracefulSealBundleOnly.cfg CelldLogTier.tla fail" # the graceful seal requires per-cell coverage; bundle credit is not enough
  "BrokenLogSealAmnesiac.cfg     CelldLogTier.tla     fail" # the no-witness seal must consult the activation flag: loss is a record, never silent
  "CelldIsolatePool.cfg           CelldIsolatePool.tla pass" # the slot lifecycle: dispatch takes the affiliation (denoland/celld#147)
  "BrokenPoolNoAffiliation.cfg   CelldIsolatePool.tla fail" # #147 as filed: a suspended event with no claim resumes into a freed heap
)
FULL_SET=(
  "CelldLeaseFixed.cfg       CelldLease.tla          pass"
)
# ThreeNodeFixed diverges on 16GB-class hosts under the fold-era spec:
# the three-node product of the folded log actions passes 450 million
# distinct states with a growing queue even at MaxClock 4 with
# ModelRestarts FALSE. Its coverage — two live peers racing to recover
# one dead open log — needs a big host: CELLD_TLC_BIG_HOST=1 adds it.
BIG_HOST_SET=(
  "ThreeNodeFixed.cfg        CelldLease.tla          pass"
)

set_name=("${FAST_SET[@]}")
if [ "${1:-}" = "--full" ]; then
  set_name+=("${FULL_SET[@]}")
fi
if [ "${CELLD_TLC_BIG_HOST:-0}" = "1" ]; then
  set_name+=("${BIG_HOST_SET[@]}")
fi

failures=0
for entry in "${set_name[@]}"; do
  read -r config module expected expected_violation <<<"$entry"
  start=$(date +%s)
  rm -rf states 2>/dev/null || true
  if java -XX:+UseParallelGC -cp tla2tools.jar tlc2.TLC -workers auto \
    -deadlock -config "$config" "$module" >/tmp/tlc-check.txt 2>&1; then
    got=pass
  else
    got=fail
  fi
  elapsed=$(($(date +%s) - start))
  valid_failure=true
  if [ "$expected" = fail ] && [ "$got" = fail ]; then
    if ! grep -Fq " is violated." /tmp/tlc-check.txt &&
      ! grep -Fq " were violated." /tmp/tlc-check.txt; then
      valid_failure=false
    elif [ -n "$expected_violation" ] &&
      ! grep -Fq "$expected_violation is violated." /tmp/tlc-check.txt; then
      valid_failure=false
    fi
  fi
  if [ "$got" = "$expected" ] && [ "$valid_failure" = true ]; then
    echo "ok   $config ($got, ${elapsed}s)"
  else
    echo "BAD  $config: expected $expected, got $got (${elapsed}s)"
    if [ "$got" = fail ] && [ "$valid_failure" = false ]; then
      echo "     TLC did not report the expected property violation"
    fi
    tail -20 /tmp/tlc-check.txt
    failures=$((failures + 1))
  fi
done

if [ "$failures" -ne 0 ]; then
  echo "$failures config(s) off their expected verdict"
  exit 1
fi
echo "all verdicts as expected"

# TLC state dirs are append-only and filled a 228GB disk once (2026-08-17):
# they are pure scratch, deleted after every full run.
rm -rf states */states 2>/dev/null || true
