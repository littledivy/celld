//! Unit tests for celld_logic::cell, kept private — celld/ ships verbatim.

#[cfg(test)]
mod tests {
    use celld_logic::cell::*;

    fn owned_by(node: &str, epoch: u64) -> Owner {
        Owner {
            node: node.into(),
            epoch,
        }
    }

    #[test]
    fn absent_record_is_not_acquirable() {
        assert_eq!(acquire(None, "a", None), Acquire::GiveUp);
    }

    #[test]
    fn own_record_advances_epoch_without_takeover() {
        let o = owned_by("a", 7);
        assert_eq!(
            acquire(Some(&o), "a", None),
            Acquire::Take {
                epoch: 8,
                takeover: false
            }
        );
    }

    #[test]
    fn foreign_record_needs_liveness_then_defers_or_seizes() {
        let o = owned_by("b", 4);
        assert_eq!(acquire(Some(&o), "a", None), Acquire::NeedLiveness);
        assert_eq!(acquire(Some(&o), "a", Some(true)), Acquire::Defer);
        assert_eq!(
            acquire(Some(&o), "a", Some(false)),
            Acquire::Take {
                epoch: 5,
                takeover: true
            }
        );
    }

    #[test]
    fn relinquish_only_when_the_record_is_still_ours() {
        assert_eq!(
            relinquish(Some(&owned_by("a", 3)), "a", 3),
            Some(Owner {
                node: String::new(),
                epoch: 3
            })
        );
        // epoch advanced under us, or another node took over: not ours
        assert_eq!(relinquish(Some(&owned_by("a", 4)), "a", 3), None);
        assert_eq!(relinquish(Some(&owned_by("b", 3)), "a", 3), None);
        assert_eq!(relinquish(None, "a", 3), None);
    }
}
