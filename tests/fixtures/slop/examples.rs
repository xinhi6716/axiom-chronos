pub mod parsing {
    /// Returns the record name without surrounding whitespace.
    pub fn record_name(input: &str) -> &str {
        input.trim()
    }
}

pub mod validation {
    use super::parsing::record_name;

    pub fn has_name(input: &str) -> bool {
        !record_name(input).is_empty()
    }
}

pub fn wait_for_event<T>(
    rx: std::sync::mpsc::Receiver<T>,
    deadline: std::time::Duration,
) -> Result<T, std::sync::mpsc::RecvTimeoutError> {
    rx.recv_timeout(deadline)
}

#[test]
fn blank_records_have_no_name() {
    assert!(!validation::has_name("   "));
}
