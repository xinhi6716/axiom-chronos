use super::Finding;
use crate::base::{self, Failure, Res};
use std::{collections::BTreeMap, ops::RangeInclusive, path::Path};

pub(super) fn diff(repo: &Path, from: &str, to: &str, scope: &[String], lines: bool) -> Res<String> {
    let mut git = base::proc::cmd("git");
    git.current_dir(repo).args(["--literal-pathspecs", "diff", "--no-ext-diff", "--no-textconv", "--no-renames", "--no-color"]);
    if lines {
        git.arg("--unified=0");
    }
    let output = git.args([from, to, "--"]).args(scope).output()
        .map_err(|e| Failure::new("selfcheck", e.to_string()))?;
    if !output.status.success() {
        return Err(Failure::new("selfcheck", "cannot read diff"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn interval(input: &str, separator: char) -> Option<(usize, usize)> {
    let (start, rest) = input.split_once(separator).unwrap_or((input, ""));
    let start = start.parse().ok()?;
    let rest = if rest.is_empty() {
        if separator == ',' { 1 } else { start }
    } else {
        rest.parse().ok()?
    };
    Some((start, rest))
}

/// A deletion touches both lines adjacent to its hunk, when present.
fn changed_lines(diff: &str) -> Option<Vec<RangeInclusive<usize>>> {
    let mut ranges = Vec::new();
    for line in diff.lines().filter(|line| line.starts_with("@@ ")) {
        let range = line.split_whitespace().nth(2)?.strip_prefix('+')?;
        let (start, count) = interval(range, ',')?;
        let end = start.checked_add(count.saturating_sub(1).max(usize::from(count == 0)))?;
        ranges.push(start..=end);
    }
    (!ranges.is_empty()).then_some(ranges)
}

pub(super) fn unchanged(
    repo: &Path,
    prior: &str,
    tree: &str,
    before: &BTreeMap<String, String>,
    files: &BTreeMap<String, String>,
    touched: &mut BTreeMap<String, Option<Vec<RangeInclusive<usize>>>>,
    finding: &Finding,
) -> Res<bool> {
    let Some((reference, _)) = finding.reference.split_once("::")
        .filter(|(_, case)| !case.trim().is_empty() && !finding.detail.trim().is_empty())
    else { return Ok(false) };
    let (path, span) = reference.rsplit_once(':').map_or((reference, None), |(path, lines)| (path, Some(lines)));
    let path = path.replace('\\', "/");
    let (Some(old), Some(now)) = (before.get(&path), files.get(&path)) else { return Ok(false) };
    if old == now {
        return Ok(true);
    }
    let Some((start, end)) = span.and_then(|s| interval(s, '-')).filter(|(start, end)| 0 < *start && start <= end)
    else { return Ok(false) };
    let blob = base::proc::cmd("git").current_dir(repo).args(["cat-file", "blob", now]).output()
        .map_err(|e| Failure::new("selfcheck", e.to_string()))?;
    if !blob.status.success() || end > blob.stdout.split_inclusive(|b| *b == b'\n').count() {
        return Ok(false);
    }
    if !touched.contains_key(&path) {
        let delta = diff(repo, prior, tree, std::slice::from_ref(&path), true)?;
        touched.insert(path.clone(), changed_lines(&delta));
    }
    Ok(touched[&path].as_ref().is_some_and(|ranges|
        !ranges.iter().any(|range| start <= *range.end() && *range.start() <= end)
    ))
}
