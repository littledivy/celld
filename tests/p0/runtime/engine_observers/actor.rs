// Copyright 2026 Deno Land Inc. Apache-2.0 license.

impl Actor {
    /// Return the privileged O4 projection for an internal conformance assertion.
    pub(crate) fn presence_snapshot_for_test(&self) -> celld_logic::PresenceSnapshot {
        self.state.presence_snapshot()
    }

    /// Return the exact lifecycle phase for an internal conformance assertion.
    pub(crate) fn phase_for_test(&self, cell: &str) -> Option<celld_logic::Phase> {
        self.state.phase(cell).cloned()
    }

    /// Report whether the real response or WebSocket barrier still owns a
    /// request. An internal conformance harness uses this O1 boundary when the
    /// caller has vanished, because readiness cannot reveal `Release`.
    pub(crate) fn response_held_for_test(&self, request: u64) -> bool {
        self.gated_responses
            .keys()
            .chain(self.ws_gated.keys())
            .any(|held| held.request == request)
    }
}
