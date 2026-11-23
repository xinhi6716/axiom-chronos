use axiom::base::{self, events, read_view};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
};

fn rewrite_keeping_stamp(path: &Path, text: &str) {
    let before = fs::metadata(path).unwrap();
    assert_eq!(before.len(), text.len() as u64, "the rewrite must keep the length");
    let mut file = OpenOptions::new().write(true).open(path).unwrap();
    file.write_all(text.as_bytes()).unwrap();
    file.set_modified(before.modified().unwrap()).unwrap();
    drop(file);
    let after = fs::metadata(path).unwrap();
    assert_eq!(
        (after.len(), after.modified().unwrap()),
        (before.len(), before.modified().unwrap()),
        "fixture must leave the file stamp unchanged"
    );
}

#[test]
fn a_view_rereads_a_map_that_another_writer_changed() {
    let temp = tempfile::tempdir().unwrap();
    let map = temp.path().join("modules.md");
    fs::write(&map, "## first\n").unwrap();
    let _view = read_view::open();
    assert_eq!(read_view::read_to_string(&map).unwrap(), "## first\n");
    fs::write(&map, "## first\n## second\n").unwrap();
    assert_eq!(
        read_view::read_to_string(&map).unwrap(),
        "## first\n## second\n",
        "a view must not return text older than the file on disk"
    );
    fs::remove_file(&map).unwrap();
    assert_eq!(
        read_view::read_to_string(&map).unwrap_err().kind(),
        std::io::ErrorKind::NotFound,
        "a view must report a removed map as missing"
    );
    assert_eq!(read_view::read_optional(&map).unwrap(), None);
}

#[test]
fn a_view_rereads_a_map_this_command_replaced() {
    let temp = tempfile::tempdir().unwrap();
    let map = temp.path().join("modules.md");
    base::atomic_write(&map, b"## aaaa\n").unwrap();
    let _view = read_view::open();
    assert_eq!(read_view::read_to_string(&map).unwrap(), "## aaaa\n");
    base::atomic_write(&map, b"## bbbb\n").unwrap();
    assert_eq!(
        read_view::read_to_string(&map).unwrap(),
        "## bbbb\n",
        "a same-length map written by this command must be read again"
    );
}

#[test]
fn every_command_starts_from_a_fresh_view() {
    let temp = tempfile::tempdir().unwrap();
    let map = temp.path().join("modules.md");
    fs::write(&map, "## aaaa\n").unwrap();
    let outer = read_view::open();
    assert_eq!(read_view::read_to_string(&map).unwrap(), "## aaaa\n");
    rewrite_keeping_stamp(&map, "## bbbb\n");
    {
        let _nested = read_view::open();
        assert_eq!(
            read_view::read_to_string(&map).unwrap(),
            "## bbbb\n",
            "a command nested in another must not reuse the outer command's reads"
        );
    }
    {
        let _loop = read_view::suspend();
        rewrite_keeping_stamp(&map, "## cccc\n");
        assert_eq!(
            read_view::read_to_string(&map).unwrap(),
            "## cccc\n",
            "a suspended view must read the file directly"
        );
    }
    drop(outer);
    rewrite_keeping_stamp(&map, "## dddd\n");
    let _next = read_view::open();
    assert_eq!(
        read_view::read_to_string(&map).unwrap(),
        "## dddd\n",
        "the next command must not see the previous command's reads"
    );
}

#[test]
fn an_event_view_follows_appends_torn_tails_and_truncation() {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path();
    let log = store.join("events.jsonl");
    let _view = read_view::open();
    assert!(events::read_events(store, 0).unwrap().is_empty());
    let first = events::heartbeat(store).unwrap();
    assert_eq!(events::read_events(store, 0).unwrap(), vec![first.clone()]);

    let mut foreign = first.clone();
    foreign.seq = first.seq + 1;
    let mut line = serde_json::to_string(&foreign).unwrap();
    let (head, tail) = line.split_at(line.len() / 2);
    let (head, tail) = (head.to_owned(), tail.to_owned());
    OpenOptions::new().append(true).open(&log).unwrap().write_all(head.as_bytes()).unwrap();
    assert_eq!(
        events::read_events(store, 0).unwrap(),
        vec![first.clone()],
        "a torn foreign append must not be read as an event"
    );
    line = format!("{tail}\n");
    OpenOptions::new().append(true).open(&log).unwrap().write_all(line.as_bytes()).unwrap();
    assert_eq!(
        events::read_events(store, 0).unwrap(),
        vec![first.clone(), foreign.clone()],
        "a view must include an append that another process completed"
    );
    let third = events::heartbeat(store).unwrap();
    assert_eq!(third.seq, foreign.seq + 1, "the next sequence must follow the foreign event");

    let bytes = fs::read(&log).unwrap();
    let first_line = bytes.iter().position(|b| *b == b'\n').unwrap() + 1;
    fs::write(&log, &bytes[..first_line]).unwrap();
    assert_eq!(
        events::read_events(store, 0).unwrap(),
        vec![first],
        "a view must reread a log that became shorter"
    );
}
