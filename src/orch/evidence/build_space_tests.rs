use super::*;

const TARGET: &str = "D:/work/target/next-build";

struct Disk {
    target_bytes: u64,
    e_bytes: Option<u64>,
}

impl storage::preflight::Probe for Disk {
    fn volume(&self, path: &Path) -> Res<String> {
        if path == Path::new(TARGET) {
            Ok("D:/".into())
        } else {
            Err(Failure::new("io", "volume unavailable"))
        }
    }

    fn free_bytes(&self, path: &Path) -> Res<u64> {
        if path == Path::new(TARGET) {
            return Ok(self.target_bytes);
        }
        if path == Path::new("E:/") {
            if let Some(bytes) = self.e_bytes {
                return Ok(bytes);
            }
        }
        Err(Failure::new("io", "disk unavailable"))
    }
}

#[test]
fn checks_the_build_volume() {
    let disk = Disk {
        target_bytes: 0,
        e_bytes: Some(200 * 1024 * 1024 * 1024),
    };
    let result = check_build_space_with(Path::new(TARGET), &disk);
    assert!(
        result.is_err_and(|e| e.kind == "disk_space"),
        "the build volume is full"
    );
}

#[test]
fn reports_the_build_path_and_space() {
    let disk = Disk {
        target_bytes: 42 * 1024 * 1024 * 1024,
        e_bytes: Some(0),
    };
    let error = check_build_space_with(Path::new(TARGET), &disk).unwrap_err();
    assert!(error.message.contains(TARGET), "{error}");
    assert!(error.message.contains("volume D:/"), "{error}");
    assert!(error.message.contains("42.0 GiB available"), "{error}");
    assert!(error.message.contains("100 GiB required"), "{error}");
}

#[test]
fn succeeds_with_no_e_drive() {
    let disk = Disk {
        target_bytes: 100 * 1024 * 1024 * 1024,
        e_bytes: None,
    };
    let result = check_build_space_with(Path::new(TARGET), &disk);
    assert!(result.is_ok(), "{result:?}");
}
