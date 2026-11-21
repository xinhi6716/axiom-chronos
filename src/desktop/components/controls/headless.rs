use gpui_kit::App;
use std::{
    cell::Cell,
    panic::{catch_unwind, AssertUnwindSafe},
    rc::Rc,
    sync::mpsc,
    thread,
    time::Duration,
};

/// Runs a test with a real App and no window. Quit is posted to the running
/// event loop so startup cannot discard it.
pub(crate) fn with_headless_app(check: impl FnOnce(&mut App) + Send + 'static) -> thread::Result<()> {
    let (exited, exit) = mpsc::channel();
    let app = thread::spawn(move || {
        let result = Rc::new(Cell::new(None));
        let outcome = result.clone();
        gpui_kit::platform::headless().run(move |cx| {
            outcome.set(Some(catch_unwind(AssertUnwindSafe(|| check(cx)))));
            cx.spawn(async |cx| cx.update(|cx| cx.quit())).detach();
        });
        let _ = exited.send(());
        result
            .take()
            .unwrap_or_else(|| Err(Box::new("headless App callback did not run")))
    });
    if exit.recv_timeout(Duration::from_secs(30)) == Err(mpsc::RecvTimeoutError::Timeout) {
        return Err(Box::new("the headless App event loop did not exit"));
    }
    app.join()?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_the_callback_and_returns_from_the_event_loop() {
        let (called, check) = mpsc::channel();
        let result = with_headless_app(move |cx| {
            let _focus = cx.focus_handle();
            called.send(()).unwrap();
        });
        assert!(result.is_ok(), "headless app returns after running the callback");
        assert_eq!(check.try_recv(), Ok(()), "the headless callback reached a real App");
    }

    #[test]
    fn returns_the_original_callback_panic() {
        let result = with_headless_app(|_| panic!("headless callback failure"));
        let panic = result.err().and_then(|panic| panic.downcast::<&str>().ok());
        assert_eq!(
            panic.as_deref().copied(),
            Some("headless callback failure"),
            "the callback panic survives the event-loop shutdown"
        );
    }
}
