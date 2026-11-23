/// A wish as the screens show it: the markup a prompt arrives wrapped in is taken off and the
/// words inside stay. The stored wish is never changed, only what is drawn.
///
/// Only the known wrapper tags come off (`<pasted_content id="a0d5">`, `</user-query>`). Any other
/// tag, snake_case or kebab-case included (`<my-widget>`, `<some_block>`), is the user's own text
/// and stays, as does everything inside code spans and fenced code.
pub fn clean_wish(wish: &str) -> String {
    const WRAPPERS: [&str; 8] = [
        "pasted_content",
        "pasted_text",
        "pasted_image",
        "attachment",
        "system-reminder",
        "system_reminder",
        "user_query",
        "user-query",
    ];
    let mut out = String::with_capacity(wish.len());
    let mut at = 0;
    while at < wish.len() {
        let rest = &wish[at..];
        let step = match rest.as_bytes()[0] {
            b'`' => code_len(wish, at).unwrap_or_else(|| rest.bytes().take_while(|b| *b == b'`').count()),
            b'<' => match wrapper_tag_len(rest, &WRAPPERS) {
                Some(len) => {
                    at += len;
                    continue;
                }
                None => 1,
            },
            _ => rest.find(['`', '<']).unwrap_or(rest.len()),
        };
        out.push_str(&wish[at..at + step]);
        at += step;
    }
    out.trim().to_owned()
}

/// The byte length of the code at `at` (a backtick): a fenced block when the backticks start a
/// line and number three or more and a line of at least as many closes it, else an inline span
/// closed by a run of the same length. `None` when it is never closed.
fn code_len(text: &str, at: usize) -> Option<usize> {
    let ticks = text[at..].bytes().take_while(|b| *b == b'`').count();
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    if ticks >= 3 && text[line_start..at].chars().all(|c| c == ' ') {
        let mut pos = text[at..].find('\n').map(|i| at + i + 1)?;
        while pos <= text.len() {
            let line_end = text[pos..].find('\n').map_or(text.len(), |i| pos + i);
            let line = text[pos..line_end].trim_start_matches(' ');
            let run = line.bytes().take_while(|b| *b == b'`').count();
            if run >= ticks && line[run..].trim().is_empty() {
                return Some(line_end - at);
            }
            if line_end >= text.len() {
                break;
            }
            pos = line_end + 1;
        }
        return None;
    }
    let mut from = at + ticks;
    while let Some(found) = text[from..].find('`') {
        let start = from + found;
        let run = text[start..].bytes().take_while(|b| *b == b'`').count();
        if run == ticks {
            return Some(start + run - at);
        }
        from = start + run;
    }
    None
}

/// The length of the wrapper tag at the start of `text`, if it begins with one.
fn wrapper_tag_len(text: &str, known: &[&str]) -> Option<usize> {
    let close = text.find('>')?;
    let inner = &text[1..close];
    if inner.contains('<') {
        return None;
    }
    let inner = inner.strip_prefix('/').unwrap_or(inner);
    let name_end = inner.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inner.len());
    known.contains(&&inner[..name_end]).then_some(close + 1)
}

/// A line of a markdown file as plain text for a list that draws no markdown: headings are
/// dropped, bullet and number markers come off, and so do real bold marks. Code spans, `a ** b`,
/// `**kwargs` and identifiers such as `__init__` are not bold and stay as written.
pub fn plain_line(line: &str) -> Option<String> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    let numbered = digits > 0 && line[digits..].starts_with(". ");
    let body = if numbered {
        &line[digits + 2..]
    } else {
        ["- ", "* ", "+ "].iter().find_map(|marker| line.strip_prefix(marker)).unwrap_or(line)
    };
    let body = strip_bold(body);
    let body = body.trim();
    (!body.is_empty()).then(|| body.to_owned())
}

/// `text` without its bold marks. A `**` pair is bold when the opener is followed and the closer
/// preceded by a non-space, and the opener does not sit inside a word (`2**3`). A `__` pair is
/// bold under the same rules when what it wraps is more than one plain identifier: it holds a
/// space or a non-ASCII character, so `__init__` stays. Code spans are never touched.
fn strip_bold(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut code = vec![false; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '`' {
            i += 1;
            continue;
        }
        let ticks = chars[i..].iter().take_while(|c| **c == '`').count();
        let mut j = i + ticks;
        let mut close = None;
        while j < chars.len() {
            if chars[j] == '`' {
                let run = chars[j..].iter().take_while(|c| **c == '`').count();
                if run == ticks {
                    close = Some(j + run);
                    break;
                }
                j += run;
            } else {
                j += 1;
            }
        }
        let end = close.unwrap_or(i + ticks);
        code[i..end].iter_mut().for_each(|c| *c = true);
        i = end;
    }
    let mut drop = vec![false; chars.len()];
    let mut open: Vec<(char, usize)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if code[i] || (c != '*' && c != '_') {
            i += 1;
            continue;
        }
        let run = chars[i..].iter().take_while(|x| **x == c).count();
        let at = i;
        i += run;
        if run != 2 {
            continue;
        }
        let before = at.checked_sub(1).map(|p| chars[p]);
        let after = chars.get(at + 2).copied();
        let can_close = before.is_some_and(|b| !b.is_whitespace());
        let can_open = after.is_some_and(|a| !a.is_whitespace())
            && !before.is_some_and(|b| b.is_ascii_alphanumeric() || b == '_');
        if can_close && !after.is_some_and(|a| c == '_' && a.is_ascii_alphanumeric()) {
            if let Some(slot) = open.iter().rposition(|(k, _)| *k == c) {
                let from = open[slot].1;
                let inner: String = chars[from + 2..at].iter().collect();
                let bold = c == '*' || inner.chars().any(|x| x.is_whitespace() || !x.is_ascii());
                if bold {
                    drop[from..from + 2].iter_mut().for_each(|d| *d = true);
                    drop[at..at + 2].iter_mut().for_each(|d| *d = true);
                    open.truncate(slot);
                    continue;
                }
            }
        }
        if can_open {
            open.push((c, at));
        }
    }
    chars.iter().zip(&drop).filter(|(_, d)| !**d).map(|(c, _)| *c).collect()
}
