use std::path::Path;

pub(super) const CARGO_RULE: &str = "Use cargo test --test <file stem> for integration tests, or cargo test --lib <filter> for a Rust test in src/. The library filter must select the source module or the named case.";

pub(super) fn runs_test(step: &[String], file: &str, case: &str) -> bool {
    let file = Path::new(file);
    let program = Path::new(&step[0]).file_stem().and_then(|p| p.to_str());
    if program == Some("cargo") {
        return cargo_test(step, file, case);
    }
    if step
        .iter()
        .any(|arg| ["-c", "-e", "--eval", "--command"].contains(&arg.as_str()))
    {
        return false;
    }
    step.iter()
        .skip(1)
        .any(|argument| Path::new(argument) == file)
}

fn cargo_test(step: &[String], file: &Path, case: &str) -> bool {
    if step.get(1).is_none_or(|s| s != "test") {
        return false;
    }
    let mut split = step[2..].splitn(2, |arg| arg == "--");
    let cargo = split.next().unwrap_or_default();
    let harness = split.next().unwrap_or_default();
    if cargo
        .iter()
        .any(|arg| matches!(arg.as_str(), "--no-run" | "--help" | "-h"))
        || harness
            .iter()
            .any(|arg| matches!(arg.as_str(), "--list" | "--help" | "-h"))
    {
        return false;
    }
    if cargo.windows(2).any(|pair| {
        pair[0] == "--test"
            && file
                .file_stem()
                .is_some_and(|name| name == pair[1].as_str())
    }) {
        return true;
    }
    let mut args = cargo.iter().map(String::as_str);
    let mut lib = false;
    let mut filter = None;
    while let Some(arg) = args.next() {
        match arg {
            "--lib" => lib = true,
            "--features" | "-F" | "--package" | "-p" | "--manifest-path" | "--target"
            | "--target-dir" | "--jobs" | "-j" | "--profile" | "--config" | "--color"
            | "--exclude" | "--test" | "--bin" | "--example" | "--bench" | "-Z" => {
                if args.next().is_none_or(|value| value.starts_with('-')) {
                    return false;
                }
            }
            flag if flag.starts_with('-') => {}
            name if filter.is_none() && !name.is_empty() => filter = Some(name),
            _ => return false,
        }
    }
    let Some(filter) = filter.filter(|_| lib) else {
        return false;
    };
    library_filter(file, case, filter, harness)
}

fn library_filter(file: &Path, case: &str, filter: &str, harness: &[String]) -> bool {
    let Ok(file) = file.strip_prefix("src") else {
        return false;
    };
    if file.extension().is_none_or(|ext| ext != "rs")
        || file == Path::new("main.rs")
        || file.starts_with("bin")
        || harness
            .iter()
            .any(|arg| arg == "--skip" || arg.starts_with("--skip="))
    {
        return false;
    }
    let stem = file.with_extension("");
    let module = if file == Path::new("lib.rs") {
        Path::new("")
    } else if stem.ends_with("mod") {
        stem.parent().unwrap_or(Path::new(""))
    } else {
        &stem
    };
    let module = module
        .iter()
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join("::");
    let prefix = if module.is_empty() {
        String::new()
    } else {
        format!("{module}::")
    };
    let selects = |name: &str| {
        if harness.iter().any(|arg| arg == "--exact") {
            name == filter
        } else {
            name.contains(filter)
        }
    };
    if case.starts_with(&prefix) && case.contains("::") {
        selects(case)
    } else {
        selects(&format!("{prefix}{case}")) || selects(&format!("{prefix}tests::{case}"))
    }
}
