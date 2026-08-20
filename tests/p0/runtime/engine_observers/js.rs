// Copyright 2026 Deno Land Inc. Apache-2.0 license.

pub(crate) fn tracked_wake_due_ms(cell: &str) -> Option<i64> {
    asyncrt::services()
        .wake_entry()
        .gate
        .get()
        .and_then(|gate| gate.flusher.tracked_due_ms(cell))
}

pub(crate) fn wake_covered_for_test(cell: &str, due_ms: i64) -> bool {
    asyncrt::services()
        .wake_entry()
        .gate
        .get()
        .is_some_and(|gate| gate.flusher.covered(cell, due_ms))
}

/// `__loader_count()` -> live loaded-worker count, for eviction tests.
fn op_loader_count(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let n = loader_registry().lock().unwrap().len();
    rv.set(v8::Number::new(scope, n as f64).into());
}

/// Lets a test fill the heap to a share instead of to a byte count.
fn op_test_heap_share(
    scope: &mut v8::PinScope,
    _args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue<v8::Value>,
) {
    let limit = scope
        .get_slot::<Arc<HeapLimitState>>()
        .map(|state| state.limit)
        .unwrap_or(0);
    let share = heap_share(scope, limit);
    rv.set(v8::Number::new(scope, share).into());
}
