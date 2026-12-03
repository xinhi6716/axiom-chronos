use crate::base::{proc::cmd, Failure, Res};
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

pub(super) fn error(kind: &str, detail: impl Into<String>) -> Failure {
    Failure::new(kind, detail)
}

pub(super) fn io(path: impl AsRef<Path>, problem: std::io::Error) -> Failure {
    error("slop_io", format!("{}: {problem}", path.as_ref().display()))
}

pub(super) struct Git<'a>(pub &'a Path);

impl Git<'_> {
    pub fn text(&self, args: &[&str]) -> Res<String> {
        self.text_with_no_match(args, false)
    }

    fn text_with_no_match(&self, args: &[&str], allow_no_match: bool) -> Res<String> {
        let out = cmd("git")
            .current_dir(self.0)
            .args(["--no-pager", "-c", "core.quotePath=true"])
            .args(args)
            .output()
            .map_err(|e| error("slop_git", format!("git {}: {e}", args[0])))?;
        if allow_no_match && out.status.code() == Some(1) && out.stderr.is_empty() {
            return Ok(String::new());
        }
        if !out.status.success() {
            return Err(error(
                "slop_git",
                format!(
                    "git {}: {}",
                    args[0],
                    String::from_utf8_lossy(&out.stderr).trim()
                ),
            ));
        }
        String::from_utf8(out.stdout)
            .map_err(|e| error("slop_git", format!("git {} output: {e}", args[0])))
    }

    pub fn revision(&self, name: &str) -> Res<String> {
        self.resolve(name, "commit")
    }

    pub fn checked_out_tree(&self) -> Res<Option<String>> {
        // revs-only omits HEAD in an unborn repository.
        let output = self.text(&["rev-parse", "--revs-only", "--end-of-options", "HEAD^{tree}"])?;
        let tree = output.trim();
        if tree.is_empty() {
            return Ok(None);
        }
        if !object_id(tree) {
            return Err(error("slop_git", "git rev-parse returned an invalid HEAD tree"));
        }
        Ok(Some(tree.to_owned()))
    }

    pub fn trees(&self, base: &str, head: &str) -> Res<(String, String)> {
        if object_id(base) && object_id(head) {
            let result = self.text(&[
                "rev-parse",
                "--revs-only",
                "--end-of-options",
                &format!("{base}^{{tree}}"),
                &format!("{head}^{{tree}}"),
            ])?;
            let mut trees = result.lines();
            if let (Some(base), Some(head), None) = (trees.next(), trees.next(), trees.next()) {
                if object_id(base) && object_id(head) {
                    return Ok((base.to_owned(), head.to_owned()));
                }
            }
            return Err(error("slop_git", "git rev-parse did not resolve both trees"));
        }
        Ok((self.resolve(base, "tree")?, self.resolve(head, "tree")?))
    }

    fn resolve(&self, name: &str, kind: &str) -> Res<String> {
        let id = self.text(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{name}^{{{kind}}}"),
        ])?;
        let id = id.trim();
        if !object_id(id) {
            return Err(error(
                "slop_git",
                "git rev-parse returned an invalid object ID",
            ));
        }
        Ok(id.to_owned())
    }

    pub fn paths(&self, rev: &str, prefix: &str) -> Res<Vec<String>> {
        let mut args = vec!["ls-tree", "-rz", "--full-tree", "--name-only", rev];
        if !prefix.is_empty() {
            args.extend(["--", prefix]);
        }
        let out = self.text(&args)?;
        Ok(out.split_terminator('\0').map(str::to_owned).collect())
    }

    pub fn blob(&self, rev: &str, path: &str) -> Res<String> {
        self.text(&["cat-file", "blob", &format!("{rev}:{path}")])
    }

    pub fn files_with_macro_exports(&self, rev: &str) -> Res<Vec<String>> {
        self.files_mentioning(rev, "macro_export")
    }

    pub(super) fn files_mentioning(&self, rev: &str, text: &str) -> Res<Vec<String>> {
        let prefix = format!("{rev}:");
        let output = self.text_with_no_match(
            &["grep", "-l", "-z", "-F", "-e", text, rev, "--", "src"],
            true,
        )?;
        output.split_terminator('\0').map(|entry| {
            entry.strip_prefix(&prefix).map(str::to_owned)
                .ok_or_else(|| error("slop_git", "git grep returned a path outside the selected commit"))
        }).filter(|entry| entry.as_ref().map_or(true, |path| path.ends_with(".rs"))).collect()
    }

    pub fn optional_blob(&self, rev: &str, path: &str) -> Res<Option<String>> {
        match self.blob(rev, path) {
            Ok(source) => Ok(Some(source)),
            Err(err) if self.paths(rev, path)?.iter().any(|entry| entry == path) => Err(err),
            Err(_) => Ok(None),
        }
    }

    pub fn root(&self) -> Res<PathBuf> {
        let out = self.text(&["rev-parse", "--show-toplevel"])?;
        Ok(PathBuf::from(out.trim_end_matches(['\r', '\n'])))
    }

    pub fn changes(&self, base: &str, head: &str) -> Res<Vec<Change>> {
        let diff = self.text(&[
            "diff",
            "--patch",
            "--unified=0",
            "--inter-hunk-context=0",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--text",
            "--find-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            base,
            head,
            "--",
            "*.rs",
        ])?;
        let mut changes = Vec::new();
        let mut change = Change::default();
        let mut in_header = false;
        for line in diff.lines() {
            if line.starts_with("diff --git ") {
                if change.before.is_some() || change.after.is_some() {
                    changes.push(std::mem::take(&mut change));
                }
                in_header = true;
            } else if let Some(path) = line.strip_prefix("rename from ").filter(|_| in_header) {
                change.before = Some(unquote(path)?);
            } else if let Some(path) = line.strip_prefix("rename to ").filter(|_| in_header) {
                change.after = Some(unquote(path)?);
            } else if let Some(path) = line.strip_prefix("--- ").filter(|_| in_header) {
                change.before = patch_path(path, "a/")?;
            } else if let Some(path) = line.strip_prefix("+++ ").filter(|_| in_header) {
                change.after = patch_path(path, "b/")?;
                in_header = false;
            } else if let Some(hunk) = line.strip_prefix("@@ -") {
                if in_header || change.before.is_none() && change.after.is_none() {
                    return Err(bad_diff("hunk before a path"));
                }
                let (_, to) = hunk.split_once(" +").ok_or_else(|| bad_diff(hunk))?;
                let (to, _) = to.split_once(" @@").ok_or_else(|| bad_diff(hunk))?;
                let (start, count) = to.split_once(',').unwrap_or((to, "1"));
                let start = start.parse::<usize>().map_err(|_| bad_diff(hunk))?;
                let count = count.parse::<usize>().map_err(|_| bad_diff(hunk))?;
                if count > 0 {
                    let end = start
                        .checked_add(count)
                        .filter(|_| start > 0)
                        .ok_or_else(|| bad_diff(hunk))?;
                    change.added.push(start..end);
                }
            }
        }
        if change.before.is_some() || change.after.is_some() {
            changes.push(change);
        }
        Ok(changes)
    }
}

fn object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn bad_diff(detail: &str) -> Failure {
    error("slop_diff", format!("invalid Git patch: {detail}"))
}

fn patch_path(path: &str, prefix: &str) -> Res<Option<String>> {
    let path = unquote(path.trim_end_matches('\t'))?;
    if path == "/dev/null" {
        return Ok(None);
    }
    path.strip_prefix(prefix)
        .map(|path| Some(path.to_owned()))
        .ok_or_else(|| bad_diff("missing path prefix"))
}

fn unquote(path: &str) -> Res<String> {
    let Some(quoted) = path.strip_prefix('"') else {
        return Ok(path.to_owned());
    };
    let quoted = quoted.strip_suffix('"').ok_or_else(|| bad_diff(path))?;
    let mut input = quoted.bytes();
    let mut output = Vec::new();
    while let Some(byte) = input.next() {
        let decoded = match byte {
            b'\\' => match input.next().ok_or_else(|| bad_diff(path))? {
                byte @ (b'\\' | b'"') => byte,
                b'a' => 7,
                b'b' => 8,
                b't' => 9,
                b'n' => 10,
                b'v' => 11,
                b'f' => 12,
                b'r' => 13,
                first @ b'0'..=b'3' => {
                    let mut octet = first - b'0';
                    for _ in 0..2 {
                        let digit = input
                            .next()
                            .filter(|byte| matches!(byte, b'0'..=b'7'))
                            .ok_or_else(|| bad_diff(path))?;
                        octet = (octet << 3) | (digit - b'0');
                    }
                    octet
                }
                _ => return Err(bad_diff(path)),
            },
            byte => byte,
        };
        output.push(decoded);
    }
    String::from_utf8(output).map_err(|_| bad_diff(path))
}

#[derive(Default)]
pub(super) struct Change {
    pub before: Option<String>,
    pub after: Option<String>,
    pub added: Vec<Range<usize>>,
}

impl Change {
    pub fn includes(&self, line: usize) -> bool {
        self.added.iter().any(|range| range.contains(&line))
    }

    pub fn intersects(&self, first: usize, last: usize) -> bool {
        self.first_in(first, last).is_some()
    }

    pub fn first_in(&self, first: usize, last: usize) -> Option<usize> {
        self.added
            .iter()
            .find(|range| first < range.end && last >= range.start)
            .map(|range| first.max(range.start))
    }
}
