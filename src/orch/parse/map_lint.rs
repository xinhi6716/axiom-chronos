use super::*;

pub(super) const REQUIRED_MAP_FIELDS: [(&str, &str); 5] = [
    ("PURPOSE", "State the module's single responsibility."),
    ("PATHS", "List owned paths. Include every NEW_PATHS entry here too."),
    ("DEPENDS", "List earlier module ids, or write none."),
    ("CONTRACT", "Give signatures, data shapes and invariants."),
    ("ACCEPT", "Give a test path inside PATHS and a backticked, portable command to run it."),
];

pub(crate) fn map_template() -> String {
    let required: String = REQUIRED_MAP_FIELDS
        .iter().map(|(name, guidance)| format!("- {name}. {guidance}\n")).collect();
    let plan = crate::orch::findings::plan_map_sections();
    let (tiers, efforts, risks) = (TIERS.join("|"), EFFORTS.join("|"), RISKS.join(", "));
    format!(
        "Use a plain Markdown module map. Reserve `## <id>` headings for modules, in dependency order. \
         Put bare uppercase field names at the start of their lines and indent continuation lines. \
         Use one owner per path. SHARED_OWNER permits overlap only between the named pair.\n\n\
         Required on every module:\n{required}\n\
         With saved plan items, cover every id with SERVES or a top-level OUT OF SCOPE <id> <reason> line. \
         Apply these additional section rules:\n{plan}\n\
         If marking SURFACE cli or desktop, give SURFACE_ACCEPT as one command executed by ACCEPT and \
         include the verification harness generation module when the repository needs it. \
         If using ROUTING, give every module an indented default tier/effort, a valid rubric risk and a reason. \
         Tiers are {tiers}, efforts are {efforts}, and rubric risks are {risks}. \
         End with FULL TEST and a portable whole-suite command. Use inherited environment for commands.\n\
         Replace the example ids, paths, contracts and commands with actual ones:\n\
         ```text\n\
         ALTERNATIVES A central timer would duplicate state, so the view consumes the state API.\n\n\
         ## state\n\
         PURPOSE Own label state.\n\
         PATHS src/state.rs\n\
         DEPENDS none\n\
         CONTRACT USAGE `let label = state::label(0);`\n  \
         pub fn label(count: u32) -> String. Render zero as an empty label.\n\
         DOC `assert_eq!(state::label(0), String::new());`\n\
         ACCEPT src/state.rs `cargo test --locked --lib state::tests`\n\
         ROUTING\n  default sol/high standard one state API\n\
         SERVES state\n\n\
         ## surface\n\
         PURPOSE Show the label in the desktop view.\n\
         PATHS src/desktop/view.rs\n\
         DEPENDS state\n\
         DEPENDS_REASON\n  state provides label(count)\n\
         CONTRACT USAGE `view.show(count);`\n  \
         The view renders only when the label changes.\n\
         YOU_SEE An empty view while the count is zero.\n\
         VERIFY_LIVE `cargo test --locked --lib live_label`\n\
         VERIFY_PERF `cargo test --locked --lib label_render_budget`\n\
         ACCEPT src/desktop/view.rs `cargo test --locked --lib desktop::view::tests`\n\
         ROUTING\n  default sol/high standard one shared API caller\n\
         SERVES surface\n\n\
         FULL TEST `cargo test --locked`\n\
         ```\n"
    )
}

type GenerationOffer = fn(&Path) -> crate::base::Res<Option<String>>;
static GENERATION_OFFER: std::sync::OnceLock<GenerationOffer> = std::sync::OnceLock::new();

pub(crate) fn install_generation_offer(offer: GenerationOffer) {
    let _ = GENERATION_OFFER.set(offer);
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct MapProblem {
    pub module: Option<String>,
    pub kind: String,
    pub message: String,
}

/// The first `NAME=value` that opens a command segment. sh runs it as an environment
/// prefix; Windows cmd, which runs ACCEPT and FULL TEST there, looks for a program named
/// after it, so the command fails there even though it passes by hand in a POSIX shell.
/// cmd takes separators inside double quotes literally, so quoted text opens no segment.
pub fn posix_env_prefix(command: &str) -> Option<String> {
    // Quoted bytes become `x`, keeping every offset, so a match maps back onto `command`.
    let mut quoted = false;
    let masked: String = command
        .chars()
        .flat_map(|c| {
            let keep = c == '"' || !quoted;
            if c == '"' {
                quoted = !quoted;
            }
            let n = if keep { 0 } else { c.len_utf8() };
            std::iter::repeat_n('x', n).chain(keep.then_some(c))
        })
        .collect();
    regex::Regex::new(r"(?:^|&&|\|\||[;|&(])\s*([A-Za-z_][A-Za-z0-9_]*=[^\s;&|()]*)")
        .unwrap()
        .captures(&masked)
        .and_then(|c| command.get(c.get(1)?.range()))
        .map(str::to_owned)
}

/// Collect independent map errors without letting one malformed module hide the others.
pub fn lint_map(text: &str, plan: Option<&str>, repo: Option<&Path>) -> Vec<MapProblem> {
    lint_map_for_os(text, plan, repo, cfg!(windows))
}

/// `lint_map` for a host whose ACCEPT and FULL TEST shell is Windows cmd when `windows`.
pub fn lint_map_for_os(
    text: &str,
    plan: Option<&str>,
    repo: Option<&Path>,
    windows: bool,
) -> Vec<MapProblem> {
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut outs: Vec<OutOfScope> = Vec::new();
    let mut global = Vec::new();
    let mut seen_out = Vec::new();
    let mut full_test = None;
    for line in text.lines() {
        if let Some(v) = line
            .strip_prefix("OUT OF SCOPE")
            .filter(|v| v.starts_with(char::is_whitespace))
        {
            let (id, reason) = v
                .trim()
                .split_once(char::is_whitespace)
                .unwrap_or((v.trim(), ""));
            let id = id.trim_end_matches(':');
            if !is_plan_id(id) || reason.trim().is_empty() {
                global.push(format!(
                    "OUT OF SCOPE needs a plan item id and a reason, got {:?}",
                    line.trim()
                ));
            } else if seen_out.contains(&id.to_string()) {
                global.push(format!("OUT OF SCOPE {id}: duplicate"));
            } else {
                seen_out.push(id.to_string());
                outs.push(OutOfScope {
                    id: id.into(),
                    reason: reason.trim().into(),
                });
            }
        } else if let Some(v) = line
            .strip_prefix("FULL TEST")
            .filter(|v| v.is_empty() || v.starts_with(char::is_whitespace))
        {
            full_test = Some(backtick(v).unwrap_or_else(|| v.trim().into()));
            break;
        } else if let Some(id) = line.strip_prefix("## ") {
            sections.push((id.trim().into(), String::new()));
        } else if let Some((_, body)) = sections.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    let names = [
        "DOC", "DEPENDS_REASON", "YOU_SEE", "VERIFY_LIVE", "VERIFY_PERF", "SURFACE", "SURFACE_ACCEPT", "KIND",
        "PURPOSE",
        "PATHS",
        "DEPENDS",
        "CONTRACT",
        "ACCEPT",
        "SERVES",
        "NEW_PATHS",
        "SHARED_OWNER",
        "ROUTING",
    ];
    let fs: Vec<_> = sections
        .iter()
        .map(|(_, body)| fields(body, &names))
        .collect();
    let ids: Vec<_> = sections.iter().map(|(id, _)| id.as_str()).collect();
    let paths: Vec<_> = fs
        .iter()
        .map(|f| words(f.get("PATHS").map_or("", String::as_str)))
        .collect();
    let deps: Vec<_> = fs
        .iter()
        .map(|f| {
            let d = f.get("DEPENDS").map_or("", String::as_str);
            if d.trim() == "none" {
                vec![]
            } else {
                words(d)
            }
        })
        .collect();
    let owners: Vec<_> = fs
        .iter()
        .map(|f| words(f.get("SHARED_OWNER").map_or("", String::as_str)))
        .collect();
    let mut cycles: Vec<Vec<String>> = vec![vec![]; ids.len()];
    fn walk(
        start: usize,
        at: usize,
        ids: &[&str],
        deps: &[Vec<String>],
        stack: &mut Vec<usize>,
        cycles: &mut [Vec<String>],
    ) {
        for dep in &deps[at] {
            let Some(next) = ids.iter().position(|id| *id == dep) else {
                continue;
            };
            if next == start {
                let mut c: Vec<_> = stack.iter().map(|i| ids[*i]).collect();
                c.push(ids[start]);
                let c = c.join(" -> ");
                if !cycles[start].contains(&c) {
                    cycles[start].push(c);
                }
            } else if next > start && !stack.contains(&next) {
                stack.push(next);
                walk(start, next, ids, deps, stack, cycles);
                stack.pop();
            }
        }
    }
    for i in 0..ids.len() {
        walk(i, i, &ids, &deps, &mut vec![i], &mut cycles);
    }
    let env = regex::Regex::new(
        r"(?i)(?:^|&&|\|\||[;|&(])\s*(?:export|set)(?:\s|$|[;|&(])|%[A-Za-z_][A-Za-z0-9_]*%",
    )
    .unwrap();
    let env_problems = |what: &str, command: &str| {
        let mut found = Vec::new();
        if env.is_match(command) {
            found.push(format!("{what} command contains environment setup: {command}"));
        }
        if let Some(assignment) = posix_env_prefix(command).filter(|_| windows) {
            found.push(format!(
                "{what} command starts with the POSIX environment assignment {assignment}, which Windows cmd cannot run; put the build env in the wish environment instead (ACCEPT and FULL TEST inherit it) and keep the command plain: {command}"
            ));
        }
        found
    };
    let mut problems = Vec::new();
    for (i, (id, _)) in sections.iter().enumerate() {
        let mut add = |kind: &str, message: String| {
            problems.push(MapProblem {
                module: Some(id.clone()),
                kind: kind.into(),
                message,
            })
        };
        let f = &fs[i];
        if fs.iter().any(|f| f.contains_key("ROUTING"))
            && fs.iter().any(|f| !f.contains_key("ROUTING"))
            && !f.contains_key("ROUTING")
        {
            add("routing_partial", "not every module has ROUTING".into());
        }
        if let Err((kind, message)) = routing_lines(f.get("ROUTING")) {
            add(kind, message);
        }
        if ids[..i].contains(&id.as_str()) {
            add("parse", format!("module {id}: duplicate id"));
        }
        for (n, _) in REQUIRED_MAP_FIELDS {
            if f.get(n).is_none_or(|s| s.trim().is_empty())
                || (n == "PATHS" && paths[i].is_empty())
                || (n == "DEPENDS"
                    && f.get(n)
                        .is_some_and(|s| s.trim() != "none" && deps[i].is_empty()))
            {
                add("parse", format!("module {id}: missing {n}"));
            }
        }
        if let Some(a) = f.get("ACCEPT") {
            let first = a
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches(',');
            let command = backtick(a).unwrap_or_else(|| {
                a.split_once(char::is_whitespace)
                    .map(|(_, r)| r.trim().to_string())
                    .unwrap_or_default()
            });
            if !a.trim().is_empty() && (first.is_empty() || command.is_empty()) {
                add("parse", format!("module {id}: missing ACCEPT"));
            }
            if let Err(message) = module_surface(f, &command) {
                add("surface_accept_required", message);
            }
            for message in env_problems("ACCEPT", &command) {
                add("accept_env", message);
            }
            if !command.is_empty() {
                if let Err(e) = crate::orch::brief_gate::portable_steps(&command) {
                    add("accept_shell", format!("ACCEPT: {}", e.message));
                }
            }
        }
        let serves = words(f.get("SERVES").map_or("", String::as_str));
        if f.contains_key("SERVES") && serves.is_empty() {
            add(
                "parse",
                format!("module {id}: empty SERVES; omit the field instead"),
            );
        }
        for s in &serves {
            if !is_plan_id(s) {
                add("parse", format!("module {id}: invalid SERVES item {s:?}"));
            }
            if outs.iter().any(|o| o.id == *s) {
                add(
                    "parse",
                    format!("module {id}: SERVES {s}, which is also OUT OF SCOPE"),
                );
            }
        }
        let new = words(f.get("NEW_PATHS").map_or("", String::as_str));
        for p in &paths[i] {
            if repo.is_some_and(|r| !repo_path_exists(r, p))
                && !new.iter().any(|n| covers(std::slice::from_ref(n), p))
            {
                add("paths_unmatched", format!("PATHS {p} does not exist"));
            }
        }
        for n in &new {
            if !covers(&paths[i], n) {
                add(
                    "new_paths",
                    format!("NEW_PATHS {n} is not covered by PATHS"),
                );
            }
        }
        for d in &deps[i] {
            match ids.iter().position(|x| *x == d) {
                None => add("depends_unknown", format!("unknown dependency {d}")),
                Some(j) if j >= i => add("depends_order", format!("later dependency {d}")),
                _ => (),
            }
        }
        for c in &cycles[i] {
            add("depends_cycle", c.clone());
        }
        for j in 0..i {
            if overlaps(&paths[i], &paths[j])
                && !owners[i]
                    .iter()
                    .chain(owners[j].iter())
                    .any(|o| o == id || o == ids[j])
            {
                add("paths_overlap", format!("PATHS overlap module {}", ids[j]));
            }
        }
        if f.contains_key("SHARED_OWNER") && owners[i].len() != 1 {
            add(
                "parse",
                format!("module {id}: SHARED_OWNER needs one module id"),
            );
        }
        for o in &owners[i] {
            if !ids.contains(&o.as_str()) {
                add("shared_owner", format!("SHARED_OWNER {o} names no module"));
            }
        }
    }
    for message in global {
        problems.push(MapProblem {
            module: None,
            kind: "parse".into(),
            message,
        });
    }
    for message in full_test.iter().flat_map(|command| env_problems("FULL TEST", command)) {
        problems.push(MapProblem {
            module: None,
            kind: "full_test_env".into(),
            message,
        });
    }
    if let Some(command) = &full_test {
        if let Err(e) = crate::orch::brief_gate::portable_steps(command) {
            problems.push(MapProblem {
                module: None,
                kind: "accept_shell".into(),
                message: format!("FULL TEST: {}", e.message),
            });
        }
    }
    if let Some(plan) = plan {
        let items = parse_plan(plan);
        problems.extend(crate::orch::findings::plan_lint(plan, text, &items, &ids, &fs, &paths, &deps));
        if !items.is_empty() {
            for (i, (id, _)) in sections.iter().enumerate() {
                for s in words(fs[i].get("SERVES").map_or("", String::as_str)) {
                    if !items.iter().any(|p| p.id == s) {
                        problems.push(MapProblem {
                            module: Some(id.clone()),
                            kind: "plan".into(),
                            message: format!("SERVES unknown plan item {s}"),
                        });
                    }
                }
            }
            for o in &outs {
                if !items.iter().any(|p| p.id == o.id) {
                    problems.push(MapProblem {
                        module: None,
                        kind: "plan".into(),
                        message: format!("OUT OF SCOPE names unknown plan item {}", o.id),
                    });
                }
            }
            for item in items {
                if !fs
                    .iter()
                    .any(|f| words(f.get("SERVES").map_or("", String::as_str)).contains(&item.id))
                    && !outs.iter().any(|o| o.id == item.id)
                {
                    problems.push(MapProblem { module: None, kind: "plan".into(), message: format!("plan item {} ({}) is not served by any module and not listed as OUT OF SCOPE", item.id, item.title) });
                }
            }
        }
    }
    if problems.is_empty() {
        match parse_map(text) {
            Err(message) => problems.push(MapProblem { module: None, kind: "parse".into(), message }),
            Ok(map) if map.modules.iter().any(|module| module.surface.is_some()
                && module.kind.as_deref() != Some("investigation"))
                && !map.modules.iter().any(|module| module.paths.iter()
                    .any(|path| normalized(path).trim_end_matches('/') == ".axiom/verify")) =>
            {
                let result = repo.ok_or_else(|| crate::base::Failure::new(
                    "verify_generation_module_missing", "surface maps require --repo to discover the verification harness",
                )).and_then(|repo| {
                    let offer = GENERATION_OFFER.get().ok_or_else(|| crate::base::Failure::new(
                        "seam_not_installed", "install verification generation during CLI composition",
                    ))?;
                    offer(repo)
                });
                match result {
                    Ok(Some(block)) => problems.push(MapProblem {
                        module: None,
                        kind: "verify_generation_module_missing".into(),
                        message: block,
                    }),
                    Err(error) => problems.push(MapProblem {
                        module: None, kind: error.kind, message: error.message,
                    }),
                    Ok(None) => (),
                }
            }
            Ok(_) => (),
        }
    }
    problems
}
