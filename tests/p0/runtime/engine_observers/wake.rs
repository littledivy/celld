// Copyright 2026 Deno Land Inc. Apache-2.0 license.

impl WakeFlusher {
    pub(crate) fn tracked_due_ms(&self, cell: &str) -> Option<i64> {
        self.tracked_due.lock().unwrap().get(cell).copied()
    }
}
