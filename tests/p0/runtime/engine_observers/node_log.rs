// Copyright 2026 Deno Land Inc. Apache-2.0 license.

impl NodeLogManager {
    pub(crate) fn batch_in_flight_for_world(&self) -> bool {
        self.inner
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|shipper| Self::shipper_batch_in_flight(shipper))
    }
}
