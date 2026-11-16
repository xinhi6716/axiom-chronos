use super::*;
pub(super) type Stamp = (u64, Option<SystemTime>);

#[derive(Clone, Debug)]
pub(super) struct FileText {
    pub(super) text: SharedString,
    /// The file's full size, when only its beginning is shown.
    pub(super) cut_from: Option<u64>,
    pub(super) stamp: Stamp,
}

#[derive(Clone, Debug, Default)]
pub(super) enum Load {
    #[default]
    Reading,
    Text(FileText),
    Missing,
    Unreadable(SharedString),
}

#[derive(Default)]
pub(super) struct Doc {
    pub(super) load: Load,
    pub(super) reading: Option<Task<()>>,
}

#[derive(Debug)]
pub(super) enum Read {
    Unchanged,
    Text(FileText),
    Missing,
    Unreadable(String),
}

/// Reads the beginning of a file, unless it is unchanged since `known`.
pub(super) fn read_capped(path: &Path, limit: usize, known: Option<Stamp>) -> Read {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Read::Missing,
        Err(e) => return Read::Unreadable(e.to_string()),
    };
    let metadata = match file.metadata() {
        Ok(metadata) => metadata,
        Err(e) => return Read::Unreadable(e.to_string()),
    };
    let stamp = (metadata.len(), metadata.modified().ok());
    if known == Some(stamp) {
        return Read::Unchanged;
    }
    let mut bytes = Vec::new();
    if let Err(e) = (&mut file).take(limit as u64 + 1).read_to_end(&mut bytes) {
        return Read::Unreadable(e.to_string());
    }
    let cut = bytes.len() > limit;
    bytes.truncate(limit);
    let text = decode(&bytes, cut);
    Read::Text(FileText {
        text: text.into(),
        cut_from: cut.then_some(metadata.len().max(limit as u64 + 1)),
        stamp,
    })
}

/// The longest prefix that does not end inside a UTF-8 sequence.
pub(super) fn char_boundary(bytes: &[u8]) -> usize {
    let len = bytes.len();
    for back in 1..=len.min(4) {
        let byte = bytes[len - back];
        if byte & 0b1100_0000 != 0b1000_0000 {
            let needed = match byte {
                0xF0..=0xF7 => 4,
                0xE0..=0xEF => 3,
                0xC0..=0xDF => 2,
                _ => 1,
            };
            return if needed > back { len - back } else { len };
        }
    }
    len
}

/// Text for display. A cut lands on a line end when one is near, and never inside a character.
pub(super) fn decode(bytes: &[u8], cut: bool) -> String {
    let mut end = bytes.len();
    if cut {
        end = char_boundary(bytes);
        if let Some(newline) = bytes[..end].iter().rposition(|b| *b == b'\n') {
            if end - newline <= 1024 {
                end = newline + 1;
            }
        }
    }
    let lossy = String::from_utf8_lossy(&bytes[..end]);
    let text = lossy.strip_prefix('\u{feff}').unwrap_or(&lossy);
    clean(text).into_owned()
}

/// Removes what a terminal would interpret but a text view would draw as noise.
pub(super) fn clean(text: &str) -> Cow<'_, str> {
    if !text.contains(|c: char| c.is_control() && c != '\n') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' => out.push('\n'),
            '\t' => out.push_str("    "),
            '\u{1b}' if chars.peek() == Some(&'[') => {
                chars.next();
                for code in chars.by_ref() {
                    if ('@'..='~').contains(&code) {
                        break;
                    }
                }
            }
            c if c.is_control() && c != '\n' => {}
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

pub(super) fn human_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let n = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if n < KB * KB {
        format!("{:.0} KB", n / KB)
    } else if n < KB * KB * KB {
        format!("{:.1} MB", n / KB / KB)
    } else {
        format!("{:.1} GB", n / KB / KB / KB)
    }
}

pub(super) fn is_web_link(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// A file named in a document: `src/a.rs`, `src/a.rs:12`, `src/a.rs:12:5`, `src/a.rs#L12`, a
/// pytest id `tests/t.py::test_x`, or a Python traceback's `File "a.py", line 12`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cite {
    /// Where the reference is written, in bytes of the text it was found in.
    pub(super) range: std::ops::Range<usize>,
    pub(super) path: String,
    pub(super) line: Option<u32>,
    pub(super) column: Option<u32>,
}

/// Characters a path reference is made of. Letters outside ASCII are left out on purpose:
/// Chinese prose runs straight into a path without a space.
pub(super) fn path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '/' | '\\' | '.' | '_' | '-' | ':' | '#' | '+' | '@' | '~')
}

/// The first number of `12`, `12-20` or `12-L20`.
pub(super) fn line_number(text: &str) -> Option<u32> {
    let digits: &str = &text[..text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len())];
    let rest = &text[digits.len()..];
    let tail_ok = rest.is_empty()
        || rest.strip_prefix('-').is_some_and(|r| {
            let r = r.strip_prefix('L').unwrap_or(r);
            !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())
        });
    if digits.is_empty() || !tail_ok {
        return None;
    }
    digits.parse().ok().filter(|n| *n > 0)
}

pub(super) fn whole_number(text: &str) -> Option<u32> {
    (!text.is_empty() && text.chars().all(|c| c.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

pub(super) fn drive_prefixed(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || matches!(b[2], b'/' | b'\\'))
}

/// Whether `path` looks like a file: its last part has a short extension with a letter in it.
/// Unless `lenient`, it must also name a folder or a line, so `e.g.`, `v1.2` or a bare `README.md`
/// in a sentence are not taken for references.
pub(super) fn plausible_path(path: &str, has_line: bool, lenient: bool) -> bool {
    if path.is_empty() || path.contains("://") || path.starts_with(['~', '-', '+']) || path.contains('#') {
        return false;
    }
    let colons = path.matches(':').count();
    if colons > usize::from(drive_prefixed(path)) {
        return false;
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let ext_ok = (1..=10).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && ext.chars().any(|c| c.is_ascii_alphabetic());
    if stem.is_empty() || stem.ends_with('.') || !ext_ok {
        return false;
    }
    lenient || has_line || path.contains(['/', '\\'])
}

/// Reads one run of path characters as a reference, with its range inside `raw`.
pub(super) fn parse_cite(raw: &str, lenient: bool) -> Option<Cite> {
    let lead = raw.len() - raw.trim_start_matches([':', '#', '-', '+', '@']).len();
    let body = raw[lead..].trim_end_matches(['.', ':', ',', '#', '-', '+', '@']);
    let mut rest = body;
    if let Some(at) = rest.find("::") {
        rest = &rest[..at];
    }
    let (mut line, mut column) = (None, None);
    if let Some((path, tail)) = rest.rsplit_once("#L") {
        line = Some(line_number(tail)?);
        rest = path;
    } else if let Some((path, tail)) = rest.rsplit_once(':') {
        if let Some(n) = line_number(tail) {
            rest = path;
            line = Some(n);
            if let (Some(col), Some((path, prev))) = (whole_number(tail), rest.rsplit_once(':')) {
                if let Some(n) = whole_number(prev) {
                    rest = path;
                    line = Some(n);
                    column = Some(col);
                }
            }
        }
    }
    plausible_path(rest, line.is_some(), lenient).then(|| Cite {
        range: lead..lead + body.len(),
        path: rest.to_owned(),
        line,
        column,
    })
}

/// `", line 12` right after a quoted path in a Python traceback.
pub(super) fn traceback_line(after: &str) -> Option<u32> {
    let rest = after.strip_prefix("\", line ")?;
    whole_number(&rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())])
}

/// Every file reference in plain text, in order.
pub(super) fn find_cites(text: &str) -> Vec<Cite> {
    let mut cites = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if !path_char(c) {
            continue;
        }
        let mut end = start + c.len_utf8();
        while let Some(&(i, c)) = chars.peek() {
            if !path_char(c) {
                break;
            }
            end = i + c.len_utf8();
            chars.next();
        }
        let raw = &text[start..end];
        let traced = traceback_line(&text[end..]);
        let found = parse_cite(raw, false).or_else(|| traced.and_then(|_| parse_cite(raw, true)));
        if let Some(mut cite) = found {
            let whole = cite.range.end == raw.len();
            cite.range = start + cite.range.start..start + cite.range.end;
            if cite.line.is_none() && whole {
                cite.line = traced;
            }
            cites.push(cite);
        }
    }
    cites
}

/// Why a reference was not opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// It points outside the run's project folder.
    Outside,
    /// The file is not there.
    Missing,
    /// No editor is installed, and the file's type is not safe to hand to the system.
    NoEditor,
}

/// `path` with `.` and `..` worked out, without touching the disk.
pub(super) fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Whether `path` is `root` or lies inside it. Windows paths compare without regard to case.
pub(super) fn within(root: &Path, path: &Path) -> bool {
    let key = |part: std::path::Component| {
        let text = part.as_os_str().to_string_lossy().into_owned();
        if cfg!(windows) {
            text.to_lowercase()
        } else {
            text
        }
    };
    let mut parts = path.components().map(key);
    root.components().map(key).all(|want| parts.next().is_some_and(|have| have == want))
}

/// The file a reference names, if it lies inside `project`. Relative references are read from
/// the project folder. This only looks at the text; `checked_target` also asks the disk.
pub(super) fn resolve_cite(path: &str, project: &Path) -> Result<PathBuf, Refusal> {
    if !project.is_absolute() || path.starts_with('~') || (!cfg!(windows) && drive_prefixed(path)) {
        return Err(Refusal::Outside);
    }
    let written = if cfg!(windows) { path.to_owned() } else { path.replace('\\', "/") };
    let target = lexical(&project.join(written));
    let root = lexical(project);
    if within(&root, &target) && target != root {
        Ok(target)
    } else {
        Err(Refusal::Outside)
    }
}

/// The reference's file, checked against the disk at the moment it is opened: it must exist,
/// and its real location must still be inside the project, so a link cannot lead out through a
/// symbolic link or junction.
pub(super) fn checked_target(path: &str, project: &Path) -> Result<PathBuf, Refusal> {
    let target = resolve_cite(path, project)?;
    let real = std::fs::canonicalize(&target).map_err(|_| Refusal::Missing)?;
    let root = std::fs::canonicalize(project).map_err(|_| Refusal::Missing)?;
    if !within(&root, &real) {
        return Err(Refusal::Outside);
    }
    if !real.is_file() {
        return Err(Refusal::Missing);
    }
    Ok(target)
}

pub(super) const CITE_SCHEME: &str = "chronos-cite:";

/// A link target that carries the reference itself, so a click needs nothing else to open it.
pub(super) fn cite_url(cite: &Cite) -> String {
    let mut url = CITE_SCHEME.to_owned();
    for b in cite.path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-') {
            url.push(b as char);
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    if let Some(line) = cite.line {
        url.push_str(&format!("#{line}"));
        if let Some(column) = cite.column {
            url.push_str(&format!(":{column}"));
        }
    }
    url
}

/// The path, line and column a `cite_url` carries.
pub(super) fn parse_cite_url(url: &str) -> Option<(String, Option<u32>, Option<u32>)> {
    let rest = url.strip_prefix(CITE_SCHEME)?;
    let (encoded, place) = rest.split_once('#').map_or((rest, None), |(p, l)| (p, Some(l)));
    let mut bytes = Vec::with_capacity(encoded.len());
    let raw = encoded.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hex = std::str::from_utf8(raw.get(i + 1..i + 3)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(bytes).ok().filter(|p| !p.is_empty())?;
    let (line, column) = match place {
        None => (None, None),
        Some(place) => match place.split_once(':') {
            Some((l, c)) => (Some(whole_number(l)?), Some(whole_number(c)?)),
            None => (Some(whole_number(place)?), None),
        },
    };
    Some((path, line, column))
}

/// The arguments that open `target` at its line in VS Code.
pub(super) fn editor_args(target: &Path, line: Option<u32>, column: Option<u32>) -> Vec<String> {
    let mut place = target.display().to_string();
    if let Some(line) = line {
        place.push_str(&format!(":{line}"));
        if let Some(column) = column {
            place.push_str(&format!(":{column}"));
        }
    }
    vec!["-g".into(), place]
}

pub(super) fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Plain text with each reference inside the project turned into a link. `escape` makes the
/// rest literal for Markdown.
pub(super) fn link_text(text: &str, project: &Path, escape: bool, out: &mut String) {
    let plain = |s: &str, out: &mut String| {
        if escape {
            out.push_str(&escape_markdown(s));
        } else {
            out.push_str(s);
        }
    };
    let mut at = 0;
    for cite in find_cites(text) {
        if resolve_cite(&cite.path, project).is_err() {
            continue;
        }
        plain(&text[at..cite.range.start], out);
        out.push_str(&format!("[{}]({})", escape_markdown(&text[cite.range.clone()]), cite_url(&cite)));
        at = cite.range.end;
    }
    plain(&text[at..], out);
}

/// The link for a code span that holds one reference and nothing else, if it lies inside the project.
pub(super) fn code_span_link(code: &str, project: &Path, lenient: bool) -> Option<String> {
    let trimmed = code.trim();
    let cite = parse_cite(trimmed, lenient).filter(|c| c.range == (0..trimmed.len()))?;
    resolve_cite(&cite.path, project).ok()?;
    Some(cite_url(&cite))
}

/// Markdown with file references inside the project made into links. Fenced code, existing
/// links and HTML are left as written; a code span that is exactly one reference becomes a link.
pub(super) fn link_markdown(markdown: &str, project: &Path) -> String {
    let mut out = String::with_capacity(markdown.len() + markdown.len() / 8);
    let mut fence: Option<&str> = None;
    for line in markdown.split_inclusive('\n') {
        let opener = line.trim_start();
        let marker = ["```", "~~~"].into_iter().find(|m| opener.starts_with(m));
        match (fence, marker) {
            (None, Some(m)) => {
                fence = Some(m);
                out.push_str(line);
                continue;
            }
            (Some(open), Some(m)) if open == m => {
                fence = None;
                out.push_str(line);
                continue;
            }
            (Some(_), _) => {
                out.push_str(line);
                continue;
            }
            (None, None) => {}
        }
        link_markdown_line(line, project, &mut out);
    }
    out
}

pub(super) fn link_markdown_line(line: &str, project: &Path, out: &mut String) {
    let bytes = line.as_bytes();
    let mut plain_from = 0;
    let mut i = 0;
    let flush = |from: usize, to: usize, out: &mut String| link_text(&line[from..to], project, false, out);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => {
                let ticks = bytes[i..].iter().take_while(|b| **b == b'`').count();
                let fence = &line[i..i + ticks];
                let close = line[i + ticks..].find(fence).map(|at| i + ticks + at);
                match close.filter(|&at| bytes.get(at + ticks) != Some(&b'`')) {
                    Some(close) => {
                        flush(plain_from, i, out);
                        let span = &line[i..close + ticks];
                        match code_span_link(&line[i + ticks..close], project, false) {
                            Some(url) => out.push_str(&format!("[{span}]({url})")),
                            None => out.push_str(span),
                        }
                        i = close + ticks;
                        plain_from = i;
                    }
                    None => i += ticks,
                }
            }
            b'[' => {
                let start = if i > 0 && bytes[i - 1] == b'!' { i - 1 } else { i };
                let end = line[i..].find("](").and_then(|mid| line[i + mid..].find(')').map(|close| i + mid + close + 1));
                match end {
                    Some(end) => {
                        flush(plain_from, start, out);
                        out.push_str(&line[start..end]);
                        i = end;
                        plain_from = i;
                    }
                    None => i += 1,
                }
            }
            b'<' => match line[i..].find('>') {
                Some(close) if !line[i..i + close].contains(char::is_whitespace) => {
                    flush(plain_from, i, out);
                    out.push_str(&line[i..i + close + 1]);
                    i += close + 1;
                    plain_from = i;
                }
                _ => i += 1,
            },
            _ => i += 1,
        }
    }
    flush(plain_from, line.len().min(bytes.len()), out);
}

/// Output text such as a test log, as Markdown that reads exactly as written, line for line,
/// with references inside the project as links.
pub(super) fn link_plain(text: &str, project: &Path) -> String {
    let mut out = String::with_capacity(text.len() * 5 / 4);
    let lines: Vec<&str> = text.split('\n').collect();
    for (n, line) in lines.iter().enumerate() {
        let body = line.trim_start_matches(' ');
        let indent = line.len() - body.len();
        if body.is_empty() {
            out.push('\u{a0}');
        } else {
            out.extend(std::iter::repeat('\u{a0}').take(indent));
            link_text(body, project, true, &mut out);
        }
        if n + 1 < lines.len() {
            out.push_str("\\\n");
        }
    }
    out
}

/// Whether the system's default app may be asked to open `target` when no editor is available.
/// Only plain text and source types qualify: anything else could be a program or a script that
/// the default handler would run.
pub(super) fn system_open_allowed(target: &Path) -> bool {
    const TEXT: &[&str] = &[
        "md", "markdown", "txt", "log", "rs", "toml", "lock", "json", "yaml", "yml", "csv", "tsv", "ini", "cfg", "conf",
        "diff", "patch", "css", "c", "h", "cpp", "hpp", "go", "java", "kt", "swift", "tex", "rst",
    ];
    target
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| TEXT.iter().any(|known| ext.eq_ignore_ascii_case(known)))
}

/// Opens a followed reference in the editor at its line: VS Code when `code` is on PATH,
/// otherwise the system's default app, for plain text and source files only: a program or script
/// is never handed to the system, which could run it. Anything outside the project, or gone, is
/// not opened and the person is told why.
pub(super) fn open_cite(url: &str, project: Option<&Path>, window: &mut Window, cx: &mut App) {
    let Some((path, line, column)) = parse_cite_url(url) else {
        return;
    };
    let project = project.map(Path::to_path_buf);
    let outside = tr(cx, TABLE, "That file is outside this project, so it was not opened.");
    let missing = tr(cx, TABLE, "This file is no longer there.");
    let no_editor = tr(cx, TABLE, "VS Code was not found, so this file was not opened.");
    window
        .spawn(cx, async move |cx| {
            let opened = cx
                .background_spawn(async move {
                    let target = checked_target(&path, project.as_deref().ok_or(Refusal::Outside)?)?;
                    let launched = crate::desktop::model::facade::settings::on_path("code")
                        .is_some_and(|code| plain_text::spawn_editor(&code, &editor_args(&target, line, column)));
                    if !launched && !system_open_allowed(&target) {
                        return Err(Refusal::NoEditor);
                    }
                    Ok::<_, Refusal>((target, launched))
                })
                .await;
            let _ = cx.update(|window, cx| match opened {
                Ok((_, true)) => {}
                Ok((target, false)) => cx.open_with_system(&target),
                Err(refusal) => {
                    let message = match refusal {
                        Refusal::Outside => outside,
                        Refusal::Missing => missing,
                        Refusal::NoEditor => no_editor,
                    };
                    notify(window, cx, Notification::new("detail-cite-warning", message, NotificationKind::Warning, &cx.tokens()));
                }
            });
        })
        .detach();
}

pub(super) fn brief_field(line: &str) -> Option<(&'static str, &str)> {
    BRIEF_FIELDS.iter().find_map(|name| {
        let rest = line.strip_prefix(name)?;
        (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some((*name, rest.trim()))
    })
}

/// `text` as a code span, with enough backticks that any inside it stay text.
pub(super) fn fenced_inline(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    format!("{ticks}{pad}{text}{pad}{ticks}")
}

pub(super) fn fenced(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}\n{text}\n{fence}")
}

/// A brief as Markdown with its fields as headings, or `None` when it has no fields.
pub(super) fn brief_markdown(text: &str) -> Option<String> {
    let mut preamble: Vec<&str> = Vec::new();
    let mut sections: Vec<(&str, bool, Vec<&str>)> = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        match (!in_fence).then(|| brief_field(line)).flatten() {
            Some((name, rest)) => {
                let lines = if rest.is_empty() { Vec::new() } else { vec![rest] };
                sections.push((name, !rest.is_empty(), lines));
            }
            None => match sections.last_mut() {
                Some((_, _, lines)) => lines.push(line),
                None => preamble.push(line),
            },
        }
    }
    if sections.is_empty() {
        return None;
    }
    let mut out = preamble.join("\n");
    for (name, inline, lines) in sections {
        let filled: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
        out.push_str(&format!("\n\n#### {name}\n\n"));
        match name {
            "SCOPE" => {
                let items: Vec<String> = filled.iter().map(|l| format!("- {l}")).collect();
                out.push_str(&items.join("\n"));
            }
            "VERIFY" => out.push_str(&fenced(&filled.join("\n"))),
            _ if inline => out.push_str(&filled.join("\n")),
            _ => out.push_str(lines.join("\n").trim_matches('\n')),
        }
    }
    Some(out.trim_start().to_owned())
}

/// A review stored as JSON, written out for reading. `None` when it is not one. Each finding's
/// location is a link when it names a file inside `project`.
pub(super) fn review_markdown(text: &str, verdict_label: &str, no_findings: &str, project: Option<&Path>, lookup: &dyn Fn(&str) -> String) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let verdict = value.get("verdict")?.as_str()?;
    let word = |finding: &serde_json::Value, keys: &[&str]| {
        keys.iter().find_map(|key| finding.get(*key)?.as_str().map(str::to_owned))
    };
    let mut out = format!("**{verdict_label}: {verdict}**\n");
    let findings = value.get("findings").and_then(|f| f.as_array());
    let count = findings.map_or(0, |f| f.len());
    for finding in findings.into_iter().flatten() {
        let severity = word(finding, &["severity"]).unwrap_or_else(|| "note".into());
        out.push_str(&format!("\n- **{severity}**"));
        if let Some(place) = word(finding, &["location", "file"]) {
            let span = fenced_inline(&place);
            match project.and_then(|project| code_span_link(&place, project, true)) {
                Some(url) => out.push_str(&format!(" [{span}]({url})")),
                None => out.push_str(&format!(" {span}")),
            }
        }
        if let Some(body) = word(finding, &["evidence", "text", "check"]) {
            out.push_str(&format!(" {}", lookup(&body)));
        }
        if let Some(fix) = word(finding, &["fix"]) {
            out.push_str(&format!(" → {fix}"));
        }
    }
    if count == 0 {
        out.push_str(&format!("\n{no_findings}\n"));
    }
    Some(out)
}

pub(super) fn mend_bold(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut fence: Option<(char, usize)> = None;
    for line in text.split_inclusive('\n') {
        let marker = fence_marker(line);
        match (fence, marker) {
            (Some((ch, len)), Some((c, n, rest))) if c == ch && n >= len && rest.trim().is_empty() => {
                fence = None;
                out.push_str(line);
                continue;
            }
            (Some(_), _) => {
                out.push_str(line);
                continue;
            }
            (None, Some((c, n, rest))) if c != '`' || !rest.contains('`') => {
                fence = Some((c, n));
                out.push_str(line);
                continue;
            }
            _ => {}
        }
        if !line.contains("**") {
            out.push_str(line);
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let (mut open, mut i) = (false, 0);
        while i < chars.len() {
            if chars[i] == '`' {
                let ticks = chars[i..].iter().take_while(|c| **c == '`').count();
                let close = (i + ticks..chars.len()).find(|&j| {
                    chars[j] == '`'
                        && (j == 0 || chars[j - 1] != '`')
                        && chars[j..].iter().take_while(|c| **c == '`').count() == ticks
                });
                let end = close.map_or(i + ticks, |j| j + ticks);
                out.extend(&chars[i..end]);
                i = end;
                continue;
            }
            if chars[i] == '*' && chars.get(i + 1) == Some(&'*') {
                out.push_str("**");
                if open {
                    let punctuated = i > 0 && !chars[i - 1].is_alphanumeric() && !chars[i - 1].is_whitespace() && chars[i - 1] != '*';
                    if punctuated && chars.get(i + 2).is_some_and(|c| c.is_alphanumeric()) {
                        out.push(' ');
                    }
                }
                open = !open;
                i += 2;
                continue;
            }
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// A fence line: its character, how many of them, and the rest of the line. Up to three spaces
/// of indentation are allowed.
pub(super) fn fence_marker(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let body = &line[indent..];
    let c = body.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = body.chars().take_while(|x| *x == c).count();
    (n >= 3).then(|| (c, n, &body[n..]))
}

/// Markdown, with web links opened in the browser and file references in the editor.
pub(super) fn markdown_view(id: impl Into<ElementId>, text: SharedString, project: Option<PathBuf>, cx: &App) -> TextView {
    TextView::markdown(id, mend_bold(&text), &cx.tokens())
        .on_link_click(move |url, _, window, cx| {
            if url.starts_with(CITE_SCHEME) {
                open_cite(url, project.as_deref(), window, cx);
            } else if is_web_link(url) {
                cx.open_url(url);
            }
        })
}

/// The last tab text drawn with its references made into links.
pub(super) struct Linked {
    pub(super) key: usize,
    pub(super) tab: DocTab,
    pub(super) source: SharedString,
    pub(super) project: Option<PathBuf>,
    /// Review text carries translated words, so the language is part of what the cache answers.
    pub(super) lang: i18n::Lang,
    pub(super) text: SharedString,
}

impl Linked {
    /// Whether this is still the text for the same file, tab, project and interface language.
    pub(super) fn serves(&self, key: usize, tab: DocTab, source: &SharedString, project: Option<&Path>, lang: i18n::Lang) -> bool {
        self.key == key && self.tab == tab && self.source == *source && self.project.as_deref() == project && self.lang == lang
    }
}
