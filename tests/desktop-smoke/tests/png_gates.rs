#[path = "png_support/mod.rs"]
mod png_support;
#[path = "release_support/mod.rs"]
mod release_support;

#[cfg(test)]
mod rules {
    use super::*;
    use serde_json::{json, Value};
    use std::{fs, path::Path};
    struct Fixture {
        dir: tempfile::TempDir,
        manifest: Value,
        cases: Vec<(String, String, String, String, String)>,
    }
    fn image(invert: bool) -> png_support::Png {
        let mut rgba = Vec::new();
        for i in 0..400 {
            let v = if (i % 20 < 10) ^ invert { 40 } else { 200 };
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
        png_support::Png {
            width: 20,
            height: 20,
            rgba,
        }
    }
    fn entry(root: &Path, phase: &str, view: &str, png: &png_support::Png) -> Value {
        let bytes = png.encode().unwrap();
        let file = format!("files/{phase}/{view}.png");
        fs::write(root.join(&file), &bytes).unwrap();
        json!({"view":view,"state":"live","lang":"en","theme":"dark","size":"20x20","dpi":96,"source_id":"new","commit":"abc","scenario":"test","file":file,"sha256":png_support::hash(&bytes),"width":png.width,"height":png.height})
    }
    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        for p in ["before", "after"] {
            fs::create_dir_all(dir.path().join("files").join(p)).unwrap();
        }
        let before = entry(dir.path(), "before", "run", &image(false));
        let after = entry(dir.path(), "after", "run", &image(false));
        Fixture {
            dir,
            manifest: json!({"thresholds":{"run":0.02},"baseline":[before],"current":[after],"approvals":[]}),
            cases: vec![(
                "run".into(),
                "live".into(),
                "en".into(),
                "dark".into(),
                "20x20".into(),
            )],
        }
    }
    impl Fixture {
        fn check(&self) -> Result<(), String> {
            png_support::validate(self.dir.path(), &self.manifest, &self.cases, "new")
        }
    }
    #[test]
    fn passing_case() {
        assert!(fixture().check().is_ok());
    }
    #[test]
    fn wrong_size() {
        let mut f = fixture();
        f.manifest["current"][0]["width"] = json!(21);
        assert!(f.check().unwrap_err().contains("size"));
    }
    #[test]
    fn blank_or_near_uniform() {
        for v in [0, 5] {
            let mut f = fixture();
            let mut p = image(false);
            for (i, c) in p.rgba.chunks_exact_mut(4).enumerate() {
                c[..3].fill(if i % 2 == 0 { 0 } else { v });
            }
            f.manifest["current"][0] = entry(f.dir.path(), "after", "run", &p);
            assert!(f.check().is_err());
        }
    }
    #[test]
    fn duplicate_hash_across_targets() {
        let mut f = fixture();
        let b = entry(f.dir.path(), "before", "other", &image(false));
        let a = entry(f.dir.path(), "after", "other", &image(false));
        f.manifest["baseline"].as_array_mut().unwrap().push(b);
        f.manifest["current"].as_array_mut().unwrap().push(a);
        f.manifest["thresholds"]["other"] = json!(0.02);
        f.cases.push((
            "other".into(),
            "live".into(),
            "en".into(),
            "dark".into(),
            "20x20".into(),
        ));
        assert!(f.check().is_err());
    }
    #[test]
    fn missing_file() {
        let f = fixture();
        fs::remove_file(f.dir.path().join("files/after/run.png")).unwrap();
        assert!(f.check().is_err());
    }
    #[test]
    fn hash_mismatch() {
        let mut f = fixture();
        f.manifest["current"][0]["sha256"] = json!("bad");
        assert!(f.check().is_err());
    }
    #[test]
    fn old_source_id() {
        let mut f = fixture();
        f.manifest["current"][0]["source_id"] = json!("old");
        assert!(f.check().is_err());
    }
    #[test]
    fn diff_over_threshold_without_approval() {
        let mut f = fixture();
        f.manifest["current"][0] = entry(f.dir.path(), "after", "run", &image(true));
        assert!(f.check().is_err());
        f.manifest["approvals"] =
            json!([{"view":"run","reason":"changed","source_id":"new","commit":"abc"}]);
        assert!(f.check().is_ok());
    }
    #[test]
    fn missing_folder() {
        let f = fixture();
        fs::remove_dir_all(f.dir.path().join("files/after")).unwrap();
        assert!(f.check().is_err());
    }
    #[test]
    fn pilot_filter_selects_four_views() {
        let matrix = release_support::load_matrix();
        let mut ids: Vec<_> = png_support::matrix_cases(&matrix, true)
            .into_iter()
            .map(|c| c.0)
            .collect();
        ids.sort();
        assert_eq!(ids, ["dialog.composer", "focus.graph", "mini", "run"]);
    }
    #[test]
    fn diff_channel_tolerance_and_size() {
        let a = image(false);
        let mut b = image(false);
        b.rgba[0] += 8;
        assert_eq!(a.diff(&b), 0.0);
        b.rgba[0] += 1;
        assert_eq!(a.diff(&b), 1.0 / 400.0);
        b.width = 10;
        assert_eq!(a.diff(&b), 1.0);
    }

    #[test]
    fn parity_mode_requires_zero_diff() {
        let mut f = fixture();
        let mut changed = image(false);
        changed.rgba[0] += 1;
        f.manifest["current"][0] = entry(f.dir.path(), "after", "run", &changed);
        f.manifest["approvals"] =
            json!([{"view":"run","reason":"accepted change","source_id":"new","commit":"abc"}]);
        assert!(f.check().is_ok(), "the fixture is within the normal threshold");
        let error = png_support::validate_parity(f.dir.path(), &f.manifest, &f.cases, "new")
            .expect_err("parity must refuse a nonzero diff even with an approval");
        assert!(error.contains("run/live/en/dark/20x20"), "{error}");
        let identical = fixture();
        assert!(png_support::validate_parity(
            identical.dir.path(), &identical.manifest, &identical.cases, "new"
        ).is_ok());
    }

    #[test]
    fn review_coverage_requires_matching_hash_and_closed_findings() {
        let f = fixture();
        let sha = f.manifest["baseline"][0]["sha256"].as_str().unwrap();
        let case = "run/live/en/dark/20x20";
        let coverage = format!("- case {case} {sha} H1");
        let check = |text: &str| {
            png_support::review::validate_coverage(text, &f.manifest, |commit| commit == "123abcd")
        };
        assert!(check("").expect_err("an unreviewed baseline must fail").contains(case));
        let fixed = "- H1 [run.png] sidebar: clipped label -> fixed 123abcd";
        assert!(check(&format!("{fixed}\n{coverage}")).is_ok());
        let bad_sha = "1".repeat(64);
        assert!(check(&format!("{fixed}\n- case {case} {bad_sha} H1")).is_err());
        assert!(check(&format!("{coverage}\n- H1 [run.png] sidebar: clipped label")).is_err());
        assert!(check(&format!("{coverage}\n- H1 [run.png] sidebar: clipped label -> fixed 765abcd")).is_err());
        assert!(check(&format!("{coverage}\n- H1 [run.png] sidebar: clipped label -> recorded: follow-up")).is_err());
        assert!(check(&format!("{coverage}\n- H1 [run.png] sidebar: clipped label -> recorded: AM-2026-11-24-185 review")).is_ok());
    }

    #[test]
    fn capture_noise_compares_matching_images_from_one_build() {
        let a = fixture();
        let b = fixture();
        let mut changed = image(false);
        changed.rgba[0] += 9;
        let mut earlier = a.manifest["current"].as_array().unwrap().clone();
        earlier[0]["binary_id"] = json!("fixture-build");
        let mut later = [entry(b.dir.path(), "after", "run", &changed)];
        later[0]["binary_id"] = json!("fixture-build");
        let reference = (a.dir.path(), earlier.as_slice());
        let diff = png_support::compare_same_build(reference, (b.dir.path(), &later), "after").unwrap();
        assert_eq!(diff, [("run/live/en/dark/20x20".into(), 1.0 / 400.0)], "the same-build noise must measure the changed pixel");
        later[0]["binary_id"] = json!("different-build");
        assert!(png_support::compare_same_build(reference, (b.dir.path(), &later), "after").is_err());
    }
}
#[cfg(windows)]
mod evidence {
    use super::*;
    #[test]
    #[ignore = "checks real PNG evidence retained by the Windows capture runners"]
    fn complete_current_matrix() {
        let repo = release_support::repo();
        let source = release_support::source_id(&repo).expect("clean application source required");
        let root = repo.join("tests/desktop-smoke/captures/png");
        let manifest =
            serde_json::from_slice(&std::fs::read(root.join("manifest.json")).expect("manifest"))
                .expect("manifest JSON");
        let review = std::fs::read_to_string(root.join("../visual-review-3.0.md"))
            .expect("visual review");
        png_support::review::validate_coverage(&review, &manifest, |commit| {
            axiom::base::proc::cmd("git").current_dir(&repo)
                .args(["cat-file", "-e", &format!("{commit}^{{commit}}")])
                .output().is_ok_and(|out| out.status.success())
        }).expect("complete reviewed baseline");
        png_support::review::validate_pair_manifest(&review, &manifest)
            .expect("before/after pairs for fixed findings");
        let root = root.canonicalize().expect("PNG directory");
        let verified_bytes = |path: &std::path::Path, digest: &str| {
            let file = root.join(path).canonicalize().unwrap_or_else(|error| {
                panic!("pair {}: {error}", path.display())
            });
            assert!(file.starts_with(&root), "pair must stay inside the PNG directory");
            let bytes = std::fs::read(&file).unwrap();
            assert_eq!(png_support::hash(&bytes), digest, "pair checksum for {}", path.display());
            bytes
        };
        let pairs = manifest["pairs"].as_array().unwrap();
        for pair in pairs {
            let verify_png = |entry| {
                let (path, digest) = png_support::review::pair_file(entry).unwrap();
                png_support::Png::decode(&verified_bytes(path, digest)).expect("valid PNG pair");
            };
            let id = pair["finding"].as_str().unwrap();
            if let Some(records) = png_support::review::before_records(id, &pair["before"]).unwrap() {
                for (path, digest) in records {
                    let text = String::from_utf8(verified_bytes(path, digest)).expect("UTF-8 pair record");
                    assert!(!text.trim().is_empty(), "empty pair record for {}", path.display());
                }
            } else {
                verify_png(&pair["before"]);
            }
            verify_png(&pair["after"]);
        }
        eprintln!("Verified reviewed coverage and {} before/after pairs", pairs.len());
        let cases = png_support::matrix_cases(&release_support::load_matrix(), false);
        let result = if std::env::var("CAPTURE_PARITY").as_deref() == Ok("1") {
            png_support::validate_parity(&root, &manifest, &cases, &source)
        } else {
            png_support::validate(&root, &manifest, &cases, &source)
        };
        if let Err(error) = result {
            panic!("PNG evidence: {error}");
        }
    }
}
