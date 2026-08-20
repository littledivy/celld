// The ack fence at the gate: which proof source requires C1's ownership
// read before the response is released.
//
// The decisions under test are the shipping ones — `State::durable_reached`
// and `State::ownership_verified` — and the rules are
// tests/specs/CelldAckFence.tla's:
//
//   INV-FLEET-DIRECT   a fleet proof releases with no ownership read: the
//     follower ensemble arbitrated it (a takeover seals a member before it
//     restores, so a stale owner's ack-all fails closed);
//   INV-BUCKET-READS   a bucket proof reveals nothing until the record is
//     re-read and still names this node at this epoch — the bucket stores,
//     it does not arbitrate;
//   INV-MOVED-RESETS   a record that moved fails the write like an unproven
//     proof: refuse and reset, never acknowledge into an orphaned lineage.

use crate::{config, one, op, resident_local, without_wake_entry_effects};
use celld_logic::{on_event, Channel, Effect, Event, Failure, ProofSource, RequestError, State};

fn gated(state: &mut State) -> celld_logic::OpId {
    resident_local(state, 7, "a");
    let gate = one(on_event(
        state,
        Event::Output {
            request: 7,
            channel: Channel::Response,
            position: Some(5),
        },
    ));
    op(&gate)
}

#[test]
fn a_fleet_proof_releases_without_an_ownership_read() {
    let mut state = State::new("n1", config(1));
    let gate_op = gated(&mut state);
    let effects = without_wake_entry_effects(on_event(
        &mut state,
        Event::DurableReached {
            op: gate_op,
            result: Ok(5),
            source: ProofSource::Fleet,
        },
    ));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::VerifyOwnership { .. })),
        "a fleet proof is already arbitrated; got {effects:?}"
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Release {
                request: 7,
                channel: Channel::Response,
                result: Ok(())
            }
        )),
        "the response releases directly; got {effects:?}"
    );
    state.validate().unwrap();
}

#[test]
fn a_bucket_proof_verifies_ownership_before_releasing() {
    let mut state = State::new("n1", config(1));
    let gate_op = gated(&mut state);
    let verify = one(on_event(
        &mut state,
        Event::DurableReached {
            op: gate_op,
            result: Ok(5),
            source: ProofSource::Bucket,
        },
    ));
    assert_eq!(
        verify,
        Effect::VerifyOwnership {
            op: gate_op,
            cell: "a".into(),
            epoch: 1,
        },
        "nothing is revealed on a bucket proof until C1 answers"
    );
    let effects = without_wake_entry_effects(on_event(
        &mut state,
        Event::OwnershipVerified {
            op: gate_op,
            result: Ok(()),
        },
    ));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Release {
                request: 7,
                channel: Channel::Response,
                result: Ok(())
            }
        )),
        "a confirmed record releases the response; got {effects:?}"
    );
    state.validate().unwrap();
}

#[test]
fn a_moved_record_refuses_the_ack_and_resets_the_cell() {
    let mut state = State::new("n1", config(1));
    let gate_op = gated(&mut state);
    let _ = on_event(
        &mut state,
        Event::DurableReached {
            op: gate_op,
            result: Ok(5),
            source: ProofSource::Bucket,
        },
    );
    let effects = on_event(
        &mut state,
        Event::OwnershipVerified {
            op: gate_op,
            result: Err(Failure::Definite),
        },
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Release {
                request: 7,
                channel: Channel::Response,
                result: Err(RequestError::DurabilityUnproven)
            }
        )),
        "an orphaned-epoch write must fail to the caller; got {effects:?}"
    );
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::StopRuntime { .. })),
        "the cell resets so the next read cannot serve the refused write; \
         got {effects:?}"
    );
    state.validate().unwrap();
}

#[test]
fn a_duplicate_verification_answer_is_ignored() {
    let mut state = State::new("n1", config(1));
    let gate_op = gated(&mut state);
    let _ = on_event(
        &mut state,
        Event::DurableReached {
            op: gate_op,
            result: Ok(5),
            source: ProofSource::Bucket,
        },
    );
    let _ = on_event(
        &mut state,
        Event::OwnershipVerified {
            op: gate_op,
            result: Ok(()),
        },
    );
    assert!(
        on_event(
            &mut state,
            Event::OwnershipVerified {
                op: gate_op,
                result: Ok(()),
            },
        )
        .is_empty(),
        "the versioned-op discipline holds for the verification round trip"
    );
    state.validate().unwrap();
}
