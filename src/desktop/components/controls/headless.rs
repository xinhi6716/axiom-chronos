use gpui_kit::App;

pub(crate) fn with_headless_app(
    _check: impl FnOnce(&mut App) + Send + 'static,
) -> std::thread::Result<()> {
    Err(Box::new("not_implemented"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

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
