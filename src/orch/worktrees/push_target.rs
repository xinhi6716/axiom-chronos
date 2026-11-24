use super::*;

const INTEGRATION_PREFIX: &str = "refs/heads/integration/";
const FLAGS: [&str; 22] = [
    "--verbose", "--quiet", "--dry-run", "--force", "--force-if-includes", "--no-force-if-includes",
    "--no-force-with-lease", "--set-upstream", "--porcelain", "--progress", "--no-progress", "--atomic",
    "--no-atomic", "--verify", "--no-verify", "--thin", "--no-thin", "--no-signed", "--ipv4", "--ipv6",
    "--no-follow-tags", "--no-recurse-submodules",
];
const MULTI_REF: [&str; 7] = ["all", "branches", "mirror", "tags", "follow-tags", "delete", "prune"];
const PINS: [&str; 3] = ["push.followTags=false", "push.default=simple", "push.recurseSubmodules=no"];

fn refuse<T>(message: impl Into<String>) -> Res<T> {
    Err(Failure::new("push_target", message))
}

fn is_git(command: &str) -> bool {
    Path::new(command)
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|stem| stem.eq_ignore_ascii_case("git"))
}

struct Invocation<'a> {
    prefix: &'a [String],
    config: Vec<&'a str>,
    push: &'a [String],
}

fn push_args(args: &[String]) -> Res<Option<Invocation<'_>>> {
    let mut config = Vec::new();
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg == "-c" {
            config.extend(args.get(index + 1).map(String::as_str));
            index += 2;
        } else if arg.starts_with('-') {
            return match args[index..].iter().any(|a| a == "push") {
                true => refuse(format!("git option {arg} before push can change the pushed repository")),
                false => Ok(None),
            };
        } else {
            return Ok((arg == "push").then(|| Invocation { prefix: &args[..index], config, push: &args[index + 1..] }));
        }
    }
    Ok(None)
}

#[derive(Default)]
struct Push<'a> {
    repo: Option<&'a str>,
    repo_option: Option<&'a str>,
    verify: Vec<usize>,
    refspecs: Vec<(usize, &'a str)>,
    multi: Vec<&'static str>,
}

impl Push<'_> {
    fn has(&self, option: &str) -> bool {
        self.multi.contains(&option)
    }
}

fn next_value<'a>(iter: &mut impl Iterator<Item = (usize, &'a String)>, option: &str) -> Res<&'a str> {
    iter.next().map(|(_, value)| value.as_str()).ok_or_else(|| Failure::new("push_target", format!("git push {option} needs a value")))
}

fn parse(args: &[String]) -> Res<Push<'_>> {
    let mut push = Push::default();
    let mut positional = Vec::new();
    let mut options_done = false;
    let mut iter = args.iter().enumerate();
    while let Some((index, arg)) = iter.next() {
        let arg = arg.as_str();
        if options_done || !arg.starts_with('-') || arg == "-" {
            positional.push((index, arg));
        } else if arg == "--" {
            options_done = true;
        } else if let Some(long) = arg.strip_prefix("--") {
            let (name, value) = long.split_once('=').map_or((long, None), |(n, v)| (n, Some(v)));
            match name {
                "verify" if value.is_none() => push.verify.push(index),
                _ if value.is_none() && FLAGS.contains(&arg) => {}
                "force-with-lease" | "signed" => {}
                "repo" => {
                    push.repo_option = Some(match value {
                        Some(repo) => repo,
                        None => next_value(&mut iter, arg)?,
                    });
                }
                "push-option" => {
                    if value.is_none() {
                        next_value(&mut iter, arg)?;
                    }
                }
                "recurse-submodules" => {
                    let mode = match value {
                        Some(mode) => mode,
                        None => next_value(&mut iter, arg)?,
                    };
                    if !matches!(mode, "check" | "no") {
                        return refuse(format!("git push --recurse-submodules={mode} pushes other repositories"));
                    }
                }
                _ if value.is_none() && MULTI_REF.contains(&name) => {
                    push.multi.extend(MULTI_REF.iter().find(|o| **o == name));
                }
                _ => return refuse(format!("git push option {arg} is not one the push check can resolve")),
            }
        } else {
            let mut flags = arg[1..].chars();
            while let Some(flag) = flags.next() {
                match flag {
                    'v' | 'q' | 'n' | 'f' | 'u' | '4' | '6' => {}
                    'd' => push.multi.push("delete"),
                    'o' => {
                        if flags.as_str().is_empty() {
                            next_value(&mut iter, "-o")?;
                        }
                        break;
                    }
                    _ => return refuse(format!("git push option {arg} is not one the push check can resolve")),
                }
            }
        }
    }
    let mut positional = positional.into_iter();
    push.repo = positional.next().map(|(_, repo)| repo);
    push.refspecs = positional.collect();
    Ok(push)
}

enum Dst {
    Full(String),
    Short(String),
}

struct Target {
    delete: bool,
    dst: Dst,
    pinned: Option<(usize, String)>,
}

fn git_with(cwd: &Path, config: &[&str], args: &[&str]) -> Res<std::process::Output> {
    let mut full = Vec::with_capacity(config.len() * 2 + args.len());
    for pair in config {
        full.extend(["-c", pair]);
    }
    full.extend(args);
    run_git(cwd, full, None)
}

fn config_values(cwd: &Path, config: &[&str], key: &str) -> Res<Vec<String>> {
    let out = git_with(cwd, config, &["config", "--get-all", key])?;
    match out.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect()),
        Some(1) => Ok(Vec::new()),
        _ => refuse(format!("git config {key} could not be read: {}", String::from_utf8_lossy(&out.stderr).trim())),
    }
}

fn mapped_source(cwd: &Path, config: &[&str], repo: &str, source: &str) -> Res<String> {
    let named = format!("name {source}:refs/heads/<branch> instead");
    if !config_values(cwd, config, &format!("remote.{repo}.push"))?.is_empty() {
        return refuse(format!("remote.{repo}.push rewrites the destination of {source}; {named}"));
    }
    let out = git_with(cwd, config, &["rev-parse", "--verify", "--quiet", "--symbolic-full-name", "--end-of-options", source])?;
    let full = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if !out.status.success() || !full.starts_with("refs/") || full.contains('\n') {
        return refuse(format!("{source} does not name one local ref, so its destination is unknown; {named}"));
    }
    if full.starts_with("refs/heads/") {
        if let Some(mode) = config_values(cwd, config, "push.default")?.last() {
            if matches!(mode.to_ascii_lowercase().as_str(), "upstream" | "tracking") {
                return refuse(format!("push.default={mode} sends {source} to its upstream branch; {named}"));
            }
        }
    }
    Ok(full)
}

fn destination(text: &str) -> Res<Dst> {
    match text {
        "" => refuse("a refspec has no destination"),
        "HEAD" | "@" => refuse("the destination HEAD is resolved by the remote; name refs/heads/<branch>"),
        full if full.starts_with("refs/") => Ok(Dst::Full(full.to_owned())),
        short => Ok(Dst::Short(short.to_owned())),
    }
}

fn last_value(cwd: &Path, config: &[&str], key: &str) -> Res<Option<String>> {
    Ok(config_values(cwd, config, key)?.pop().filter(|value| !value.is_empty()))
}

fn remote(cwd: &Path, config: &[&str], push: &Push) -> Res<String> {
    let repo = match push.repo.or(push.repo_option) {
        Some(repo) => repo.to_owned(),
        None => {
            let out = git_with(cwd, config, &["symbolic-ref", "--quiet", "HEAD"])?;
            let branch = match out.status.code() {
                Some(0) => String::from_utf8_lossy(&out.stdout).trim().strip_prefix("refs/heads/").map(str::to_owned),
                Some(1) => None,
                _ => return refuse(format!("the current branch could not be read, so the push remote is unknown: {}", String::from_utf8_lossy(&out.stderr).trim())),
            };
            let mut keys = Vec::new();
            if let Some(branch) = &branch {
                keys.push(format!("branch.{branch}.pushRemote"));
            }
            keys.push("remote.pushDefault".to_owned());
            if let Some(branch) = &branch {
                keys.push(format!("branch.{branch}.remote"));
            }
            let mut chosen = None;
            for key in keys {
                if let Some(value) = last_value(cwd, config, &key)? {
                    chosen = Some(value);
                    break;
                }
            }
            match chosen {
                Some(remote) => remote,
                None => {
                    let out = git_with(cwd, config, &["remote"])?;
                    if !out.status.success() {
                        return refuse(format!("git remote failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
                    }
                    let listed = String::from_utf8(out.stdout)
                        .map_err(|_| Failure::new("push_target", "git remote listed a name that is not UTF-8"))?;
                    let mut remotes = listed.lines();
                    match (remotes.next(), remotes.next()) {
                        (Some(only), None) => only.to_owned(),
                        _ => "origin".to_owned(),
                    }
                }
            }
        }
    };
    if repo.is_empty() || repo.starts_with('-') || repo.contains(['=', '\n', '\r']) {
        return refuse(format!("the push remote {repo:?} cannot be pinned with git -c"));
    }
    Ok(repo)
}

fn targets(cwd: &Path, config: &[&str], push: &Push, repo: &str) -> Res<Vec<Target>> {
    if push.refspecs.is_empty() {
        if push.has("tags") && !["all", "branches", "mirror", "delete"].iter().any(|o| push.has(o)) {
            return Ok(Vec::new());
        }
        return refuse("git push without a refspec updates whatever push.default, branch.*.merge and remote.*.push choose; name <src>:refs/heads/<branch>");
    }
    push.refspecs
        .iter()
        .map(|&(index, refspec)| {
            let spec = refspec.strip_prefix('+').unwrap_or(refspec);
            if spec.starts_with('^') || spec.contains('*') {
                return refuse(format!("refspec {refspec} uses a pattern; name one destination ref"));
            }
            if spec == "tag" {
                return refuse("git push <remote> tag <name> is not resolved; name <src>:refs/tags/<name>");
            }
            if push.has("delete") {
                return Ok(Target { delete: true, dst: destination(spec)?, pinned: None });
            }
            match spec.split_once(':') {
                Some((_, dst)) if dst.contains(':') => refuse(format!("refspec {refspec} is malformed")),
                Some((src, dst)) => Ok(Target { delete: src.is_empty(), dst: destination(dst)?, pinned: None }),
                None => {
                    let full = mapped_source(cwd, config, repo, spec)?;
                    let force = if spec.len() < refspec.len() { "+" } else { "" };
                    let pinned = Some((index, format!("{force}{full}:{full}")));
                    Ok(Target { delete: false, dst: Dst::Full(full), pinned })
                }
            }
        })
        .collect()
}

fn integration(dst: &Dst) -> bool {
    let candidates = match dst {
        Dst::Full(full) => vec![full.clone()],
        Dst::Short(short) => ["refs/", "refs/tags/", "refs/heads/", "refs/remotes/"]
            .iter()
            .map(|prefix| format!("{prefix}{short}"))
            .collect(),
    };
    candidates.iter().any(|name| name.to_ascii_lowercase().starts_with(INTEGRATION_PREFIX))
}

fn writer_unit(store: &Path, cwd: &Path) -> Option<String> {
    let root = ledger::normalize(&store.join("writer-worktrees"));
    let path = ledger::normalize(cwd);
    let unit = path.strip_prefix(root).ok()?.components().next()?;
    unit.as_os_str().to_str().map(str::to_owned)
}

fn session_writer(session: &Path) -> Option<(PathBuf, String)> {
    let path = ledger::normalize(session);
    path.ancestors().find_map(|dir| {
        let store = dir.parent()?;
        let named = dir.file_name()?.to_str()?.eq_ignore_ascii_case("writer-worktrees");
        if !named || !store.join("units.tsv").is_file() {
            return None;
        }
        let unit = path.strip_prefix(dir).ok()?.components().next()?.as_os_str().to_str()?.to_owned();
        Some((store.to_path_buf(), unit))
    })
}

fn pinned_args(invocation: &Invocation, push: &Push, repo: &str, targets: &[Target], dry_run: bool) -> Vec<String> {
    let mut args = invocation.prefix.to_vec();
    for pin in [format!("remote.{repo}.mirror=false")].into_iter().chain(PINS.map(str::to_owned)) {
        args.extend(["-c".to_owned(), pin]);
    }
    args.push("push".to_owned());
    if dry_run {
        args.extend(["--dry-run".to_owned(), "--porcelain".to_owned(), "--no-verify".to_owned()]);
    }
    let mut rest = invocation.push.to_vec();
    for (index, refspec) in targets.iter().filter_map(|t| t.pinned.as_ref()) {
        rest[*index] = refspec.clone();
    }
    args.extend(rest.into_iter().enumerate().filter(|(index, _)| !dry_run || !push.verify.contains(index)).map(|(_, arg)| arg));
    if push.repo.is_none() {
        args.push(repo.to_owned());
    }
    args
}

fn update_set(command: &str, args: &[String], cwd: &Path) -> Res<Vec<(char, String)>> {
    let out = crate::base::proc::cmd(command)
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| Failure::new("push_target", format!("git push --dry-run could not run: {e}")))?;
    if !out.status.success() {
        return refuse(format!("git push --dry-run failed, so the refs it would update are unknown: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let mut refs = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines().map(|line| line.trim_end_matches('\r')) {
        if line.is_empty() || line == "Done" || line.starts_with("To ") {
            continue;
        }
        let mut fields = line.split('\t');
        let entry = match (fields.next(), fields.next().and_then(|pair| pair.split_once(':'))) {
            (Some(flag), Some((_, dst))) if flag.len() == 1 && " +-*!=".contains(flag) && dst.starts_with("refs/") => {
                flag.chars().next().map(|flag| (flag, dst.to_owned()))
            }
            _ => None,
        };
        refs.push(entry.ok_or_else(|| Failure::new("push_target", format!("git push --dry-run printed a line the push check cannot read: {line}")))?);
    }
    Ok(refs)
}

fn check(writer: Option<(&Path, String)>, command: &str, invocation: &Invocation, cwd: &Path) -> Res<Vec<String>> {
    let push = parse(invocation.push)?;
    let Some((store, unit)) = writer else {
        if let Some(option) = push.multi.iter().find(|o| matches!(**o, "all" | "branches" | "mirror")) {
            return refuse(format!("git push --{option} can move integration refs; only the merge queue advances integration"));
        }
        let repo = remote(cwd, &invocation.config, &push)?;
        let targets = targets(cwd, &invocation.config, &push, &repo)?;
        if targets.iter().any(|target| integration(&target.dst)) {
            return refuse("only the merge queue advances integration refs");
        }
        let updates = update_set(command, &pinned_args(invocation, &push, &repo, &targets, true), cwd)?;
        if let Some((_, dst)) = updates.iter().find(|(_, dst)| integration(&Dst::Full(dst.clone()))) {
            return refuse(format!("git push would update {dst}; only the merge queue advances integration refs"));
        }
        return Ok(pinned_args(invocation, &push, &repo, &targets, false));
    };
    base::require_slug("unit", &unit).map_err(|_| Failure::new("push_target", "the writer path does not name a unit"))?;
    let root = writer_path(store, &unit);
    let ctx = Context::new(store, &root)?;
    let storage = Ledger::open(&ctx.home)?;
    if !owned(&ctx, &storage, &root, &unit)? {
        return refuse(format!("{} is not the engine writer for unit {unit}", root.display()));
    }
    let assigned = format!("refs/heads/{}", ctx.branch(&unit));
    if let Some(option) = push.multi.first() {
        return refuse(format!("a managed writer may push only {assigned}, not git push --{option}"));
    }
    let repo = remote(cwd, &invocation.config, &push)?;
    let targets = targets(cwd, &invocation.config, &push, &repo)?;
    for target in &targets {
        let own = matches!(&target.dst, Dst::Full(full) if full.eq_ignore_ascii_case(&assigned));
        if target.delete || !own {
            return refuse(format!("a managed writer may push only {assigned}; integration advances through the merge queue"));
        }
    }
    let updates = update_set(command, &pinned_args(invocation, &push, &repo, &targets, true), cwd)?;
    if updates.is_empty() {
        return refuse(format!("git push --dry-run names no ref, so it cannot show that only {assigned} moves"));
    }
    if let Some((flag, dst)) = updates.iter().find(|(flag, dst)| *flag == '-' || !dst.eq_ignore_ascii_case(&assigned)) {
        return refuse(format!("git push would {} {dst}; a managed writer may update only {assigned}", if *flag == '-' { "delete" } else { "update" }));
    }
    Ok(pinned_args(invocation, &push, &repo, &targets, false))
}

pub fn check_git_write(store: &Path, command: &str, args: &[String], cwd: &Path) -> Res<Vec<String>> {
    if !is_git(command) {
        return Ok(args.to_vec());
    }
    let Some(invocation) = push_args(args)? else {
        return Ok(args.to_vec());
    };
    let writer = writer_unit(store, cwd).map(|unit| (store.to_path_buf(), unit)).or_else(|| session_writer(cwd));
    check(writer.as_ref().map(|(store, unit)| (store.as_path(), unit.clone())), command, &invocation, cwd)
}
pub fn check_session_git_write(session: Option<&Path>, command: &str, args: &[String], cwd: &Path) -> Res<()> {
    if !is_git(command) {
        return Ok(());
    }
    let Some(invocation) = push_args(args)? else {
        return Ok(());
    };
    let session = session.ok_or_else(|| Failure::new("push_target", "the session directory is unknown, so the writer identity cannot be checked"))?;
    let Some((store, unit)) = session_writer(session) else {
        return Ok(());
    };
    let root = writer_path(&store, &unit);
    if !cwd.is_absolute() || !ledger::normalize(cwd).starts_with(&root) {
        return refuse(format!("a managed writer pushes only from its own writer worktree {}", root.display()));
    }
    check(Some((&store, unit)), command, &invocation, cwd).map(drop)
}
