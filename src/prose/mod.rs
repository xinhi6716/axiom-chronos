mod digest;
mod formats;
mod repo;
mod style;
mod text;
mod visuals;

use std::{fs, path::Path};
use text::{sorted, Markdown};
pub(crate) use repo::install_command_factory;

pub enum Profile {
    En,
    ZhTw,
    Owner,
    Docs,
    PrBody,
    Epistemics,
}

pub struct Hit {
    pub rule: String,
    pub line: usize,
    pub excerpt: String,
}

pub fn lint(text: &str, p: Profile) -> Vec<Hit> {
    run(text, p, None, None)
}

/// Run the lint with a local repository for code names and the origin check.
pub fn lint_in_repo(text: &str, p: Profile, project: &Path) -> Vec<Hit> {
    run(text, p, Some(project), None)
}

fn run(text: &str, p: Profile, project: Option<&Path>, source: Option<&Path>) -> Vec<Hit> {
    let doc = Markdown::new(text);
    let mut out = Vec::new();
    style::run(&doc, &p, &mut out);
    visuals::run(&doc, &mut out);
    let root = project.map(repo::root);
    let origin = root
        .as_deref()
        .map(|root| repo::origin(root).unwrap_or_default());
    formats::reply_links(&doc, origin.as_deref(), &mut out);
    match p {
        Profile::Docs => formats::docs(&doc, &mut out),
        Profile::PrBody => formats::pr_body(&doc, &mut out),
        _ => {}
    }
    if let Some(root) = root.as_deref() {
        if matches!(p, Profile::Docs | Profile::PrBody | Profile::En) {
            repo::check_code_names(&doc, root, source, &mut out);
        }
    }
    sorted(out)
}

const JUDGMENT: &str = include_str!("unslop_judgment.toml");

/// Unslop rules no detector can decide, each with the reason a rewrite must still apply them.
pub fn judgment_rules() -> Result<Vec<(String, String)>, String> {
    parse_judgment_rules(JUDGMENT)
}

fn parse_judgment_rules(catalog: &str) -> Result<Vec<(String, String)>, String> {
    let mut entries = catalog
        .lines()
        .enumerate()
        .map(|(n, line)| (n + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'));
    if !matches!(entries.next(), Some((_, "[judgment]"))) {
        return Err("unslop_judgment.toml: expected [judgment]".into());
    }
    let mut rules = Vec::new();
    for (line, entry) in entries {
        let fields = text::rx!(r#"^"([0-9]+)"\s*=\s*("(?:[^"\\]|\\.)*")\s*(?:#.*)?$"#)
            .captures(entry)
            .ok_or_else(|| {
                format!("unslop_judgment.toml line {line}: expected a quoted numeric ID and reason")
            })?;
        let id = &fields[1];
        let reason: String = serde_json::from_str(&fields[2])
            .map_err(|e| format!("unslop_judgment.toml line {line}: {e}"))?;
        if reason.trim().is_empty() {
            return Err(format!(
                "unslop_judgment.toml line {line}: empty reason for {id}"
            ));
        }
        if rules.iter().any(|(seen, _)| seen == id) {
            return Err(format!(
                "unslop_judgment.toml line {line}: duplicate ID {id}"
            ));
        }
        rules.push((id.to_owned(), reason));
    }
    if rules.is_empty() {
        return Err("unslop_judgment.toml lists no rules".into());
    }
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::parse_judgment_rules;

    #[test]
    fn judgment_reason_reaches_the_caller_as_written() {
        let catalog = r#"[judgment]
"10" = "The author uses \"a=b#c\" here.""#;
        assert_eq!(
            parse_judgment_rules(catalog),
            Ok(vec![(
                "10".into(),
                r#"The author uses "a=b#c" here."#.into()
            )]),
            "the caller receives the decoded reason"
        );
    }

    #[test]
    fn malformed_judgment_catalog_fails_explicitly() {
        for (case, input) in [
            ("missing section", r#""10" = "some reason""#),
            (
                "duplicate section",
                "[judgment]\n[judgment]\n\"10\" = \"some reason\"",
            ),
            (
                "duplicate id",
                "[judgment]\n\"10\" = \"one reason\"\n\"10\" = \"another reason\"",
            ),
            ("nonnumeric id", "[judgment]\n\"ten\" = \"some reason\""),
            ("blank reason", "[judgment]\n\"10\" = \"  \""),
            ("malformed value", "[judgment]\n\"10\" = \"one\" \"two\""),
        ] {
            let result = parse_judgment_rules(input);
            assert!(
                matches!(&result, Err(message) if message.contains("unslop_judgment.toml")),
                "{case} must return a catalog error: {result:?}"
            );
        }
    }
}

pub fn against_digest(text: &str, digest: &str) -> Vec<Hit> {
    let doc = Markdown::new(text);
    let mut out = Vec::new();
    visuals::run(&doc, &mut out);
    digest::run(&doc, digest, &mut out);
    sorted(out)
}

pub fn command(args: &[String]) -> i32 {
    match command_inner(args) {
        Ok(hits) => {
            for h in &hits {
                println!("{}: {}: {}", h.line, h.rule, h.excerpt);
            }
            i32::from(!hits.is_empty())
        }
        Err(message) => {
            eprintln!("axiom: lint --prose: {message}");
            eprintln!("usage: axiom lint --prose <file> [--profile en|zh-tw|owner|docs|pr-body|epistemics] [--project <dir>]");
            2
        }
    }
}

fn command_inner(args: &[String]) -> Result<Vec<Hit>, String> {
    let mut file = None;
    let mut profile = None;
    let mut project = None;
    let mut iter = args.iter().map(String::as_str);
    while let Some(flag) = iter.next() {
        let mut value = || {
            iter.next()
                .filter(|x| !x.starts_with("--"))
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        match flag {
            "--prose" if file.is_none() => file = Some(value()?),
            "--project" if project.is_none() => project = Some(value()?),
            "--profile" if profile.is_none() => {
                profile = Some(match value()? {
                    "en" => Profile::En,
                    "zh-tw" => Profile::ZhTw,
                    "owner" => Profile::Owner,
                    "docs" => Profile::Docs,
                    "pr-body" => Profile::PrBody,
                    "epistemics" => Profile::Epistemics,
                    name => return Err(format!("unknown profile {name}")),
                });
            }
            _ => return Err(format!("unexpected argument {flag}")),
        }
    }
    let file = Path::new(file.ok_or("missing --prose <file>")?);
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let project = project.map_or(cwd.clone(), |path| cwd.join(path));
    if !project.is_dir() {
        return Err(format!("not a directory: {}", project.display()));
    }
    let file = project.join(file);
    let input = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(run(
        &input,
        profile.unwrap_or(Profile::En),
        Some(&project),
        Some(&file),
    ))
}
