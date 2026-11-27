use std::cell::Cell;

thread_local! { static CALLS: Cell<usize> = const { Cell::new(0) }; }

pub(crate) fn record() {
    CALLS.set(CALLS.get() + 1);
}

pub(crate) fn take() -> usize {
    CALLS.replace(0)
}
