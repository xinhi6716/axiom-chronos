use axiom::storage::archive::{self, SUFFIX};
use flate2::{write::GzEncoder, Compression};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::{Duration, SystemTime},
};

fn gzip(path: &Path, bytes: &[u8]) {
    let mut encoder = GzEncoder::new(
        fs::File::create(archive::archived_path(path)).unwrap(),
        Compression::default(),
    );
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap();
}

#[test]
fn compress_round_trip_and_plain_wins() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("data");
    let bytes = b"hello\0\xff archive\n";
    fs::write(&path, bytes).unwrap();
    let result = archive::compress(&path).unwrap();
    let gz = archive::archived_path(&path);
    assert_eq!(SUFFIX, ".gz");
    assert_eq!(result.original_bytes, bytes.len() as u64);
    assert_eq!(result.archived_bytes, fs::metadata(&gz).unwrap().len());
    assert!(!path.exists());
    assert!(gz.is_file());
    assert!(archive::exists(&path));
    assert_eq!(archive::read(&path).unwrap(), bytes);
    assert_eq!(
        archive::read_to_string(&path).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    fs::write(&path, b"plain").unwrap();
    assert_eq!(archive::read_to_string(&path).unwrap(), "plain");
    assert_eq!(archive::read(&path).unwrap(), b"plain");
    assert!(!archive::restore(&path).unwrap());
    assert!(gz.exists());
}

#[test]
fn read_and_restore_fallback() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("item.txt");
    assert!(!archive::exists(&path));
    assert_eq!(
        archive::read(&path).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert!(!archive::restore(&path).unwrap());
    gzip(&path, b"archived text");
    assert_eq!(archive::read_to_string(&path).unwrap(), "archived text");
    assert!(archive::restore(&path).unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"archived text");
    assert!(!archive::archived_path(&path).exists());
    assert!(!archive::restore(&path).unwrap());
    fs::remove_file(&path).unwrap();
    fs::write(archive::archived_path(&path), b"invalid gzip").unwrap();
    assert!(archive::restore(&path).is_err());
    assert!(!path.exists());
    assert!(archive::archived_path(&path).exists());
}

#[test]
fn list_filters_sorts_and_deduplicates() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a.log");
    let b = t.path().join("b.log");
    fs::write(&a, b"plain").unwrap();
    gzip(&a, b"archive");
    gzip(&b, b"archive");
    fs::write(t.path().join("c.txt"), b"other").unwrap();
    fs::create_dir(t.path().join("d.log")).unwrap();
    assert_eq!(
        archive::list(t.path(), ".log").unwrap(),
        vec![a.clone(), b.clone()]
    );
    assert_eq!(
        archive::list(t.path(), "").unwrap(),
        vec![a, b, t.path().join("c.txt")]
    );
    assert!(archive::list(t.path(), ".missing").unwrap().is_empty());
    assert!(archive::list(&t.path().join("missing"), ".log").is_err());
}

#[test]
fn eligible_checks_age_and_file_type() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("old");
    fs::write(&path, b"x").unwrap();
    let now = SystemTime::now();
    assert!(!archive::eligible(&path, now, 1));
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(now - Duration::from_secs(2 * 86400))
        .unwrap();
    assert!(archive::eligible(&path, now, 1));
    assert!(!archive::eligible(&path, now, 3));
    assert!(!archive::eligible(&path, now, u64::MAX));
    let gz = t.path().join("old.gz");
    fs::rename(&path, &gz).unwrap();
    assert!(!archive::eligible(&gz, now, 1));
    assert!(!archive::eligible(t.path(), now, 0));
    assert!(!archive::eligible(&path, now, 0));
}

#[test]
fn compression_rejects_non_regular_and_gzip() {
    let t = tempfile::tempdir().unwrap();
    let gz = t.path().join("file.gz");
    fs::write(&gz, b"unchanged").unwrap();
    assert!(archive::compress(&gz).is_err());
    assert_eq!(fs::read(&gz).unwrap(), b"unchanged");
    assert!(archive::compress(t.path()).is_err());
    let plain = t.path().join("file");
    fs::write(&plain, b"source").unwrap();
    let link = t.path().join("link");
    #[cfg(unix)]
    let made_link = std::os::unix::fs::symlink(&plain, &link).is_ok();
    #[cfg(windows)]
    let made_link = std::os::windows::fs::symlink_file(&plain, &link).is_ok();
    #[cfg(not(any(unix, windows)))]
    let made_link = false;
    if made_link {
        assert!(archive::compress(&link).is_err());
        assert!(!archive::eligible(
            &link,
            SystemTime::now() + Duration::from_secs(86400),
            0
        ));
        assert_eq!(fs::read(&plain).unwrap(), b"source");
        assert!(!archive::archived_path(&link).exists());
    }
}

#[test]
fn compression_failure_preserves_original() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("data");
    fs::write(&path, b"keep me").unwrap();
    fs::create_dir(archive::archived_path(&path)).unwrap();
    assert!(archive::compress(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"keep me");
    assert!(archive::archived_path(&path).is_dir());
    assert!(fs::read_dir(t.path()).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .ends_with(".tmp")));
}

#[test]
fn compression_preserves_independent_identical_archive() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("data");
    let bytes = b"same logical data";
    fs::write(&path, bytes).unwrap();
    gzip(&path, bytes);
    let gz = archive::archived_path(&path);
    let independent = fs::read(&gz).unwrap();

    assert!(
        archive::compress(&path).is_err(),
        "compression must refuse an independently published gzip even when its payload matches"
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read(&gz).unwrap(), independent);
}

#[cfg(windows)]
fn interrupt_after_publish(path: &Path, bytes: &[u8]) -> Vec<u8> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    fs::write(path, bytes).unwrap();
    let unlink_blocker = fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .unwrap();
    assert!(
        archive::compress(path).is_err(),
        "the Windows sharing fault must prevent source unlink"
    );
    assert_eq!(archive::read(path).unwrap(), bytes);
    let published = fs::read(archive::archived_path(path))
        .expect("the verified gzip must exist before the Windows unlink fault");
    drop(unlink_blocker);
    published
}

#[cfg(windows)]
#[test]
fn resumes_owned_publication_without_rewriting_gzip() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("data");
    let bytes = b"recoverable original";
    let published = interrupt_after_publish(&path, bytes);
    let gz = archive::archived_path(&path);
    let timestamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options()
        .write(true)
        .open(&gz)
        .unwrap()
        .set_modified(timestamp)
        .unwrap();

    let result = archive::compress(&path).unwrap();
    assert_eq!(
        fs::metadata(&gz).unwrap().modified().unwrap(),
        timestamp,
        "restart must complete the same gzip publication without replacing it"
    );
    assert!(!path.exists());
    assert_eq!(fs::read(&gz).unwrap(), published);
    assert_eq!(archive::read(&path).unwrap(), bytes);
    assert_eq!(result.original_bytes, bytes.len() as u64);
    assert_eq!(result.archived_bytes, published.len() as u64);
    assert!(archive::compress(&path).is_err());
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn recovery_refuses_a_copy_of_the_interrupted_archive() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("data");
    let bytes = b"preserve both";
    let published = interrupt_after_publish(&path, bytes);
    let gz = archive::archived_path(&path);
    let copy = t.path().join("copy");
    fs::write(&copy, &published).unwrap();
    fs::rename(&copy, &gz).unwrap();

    assert!(
        archive::compress(&path).is_err(),
        "archive ownership must not transfer to an independent byte-for-byte copy"
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read(&gz).unwrap(), published);
}

#[cfg(windows)]
#[test]
fn recovery_refuses_changed_source_bytes() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("data");
    let bytes = b"original bytes";
    let published = interrupt_after_publish(&path, bytes);
    let gz = archive::archived_path(&path);
    fs::write(&path, b"changed source").unwrap();

    assert!(
        archive::compress(&path).is_err(),
        "recovery must refuse to unlink a source whose bytes changed"
    );
    assert_eq!(fs::read(&path).unwrap(), b"changed source");
    assert_eq!(fs::read(&gz).unwrap(), published);
}

#[cfg(windows)]
#[test]
fn recovery_refuses_archive_with_trailing_bytes() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("data");
    let bytes = b"original bytes";
    interrupt_after_publish(&path, bytes);
    let gz = archive::archived_path(&path);
    fs::OpenOptions::new()
        .append(true)
        .open(&gz)
        .unwrap()
        .write_all(b"unexpected suffix")
        .unwrap();
    let damaged = fs::read(&gz).unwrap();
    assert!(
        archive::compress(&path).is_err(),
        "recovery must refuse to unlink a source when its archive has trailing data"
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read(&gz).unwrap(), damaged);
}
