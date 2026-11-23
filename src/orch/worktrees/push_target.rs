use super::*;

const INTEGRATION_PREFIX: &str = "refs/heads/integration/";
const MULTI_REF: [&str; 7] = ["--all", "--mirror", "--tags", "--follow-tags", "--delete", "-d", "--prune"];
const VALUED: [&str; 5] = ["--repo", "-o", "--push-option", "--receive-pack", "--exec"];

fn refuse<T>(message: impl Into<String>) -> Res<T> {
    Err(Failure::new("push_target", message))
}

fn is_git(command: &str) -> bool {
    Path::new(command)
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|stem| stem.eq_ignore_ascii_case("git"))
}

fn push_args(args: &[String]) -> Res<Option<&[String]>> {
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg == "-c" {
            index += 2;
        } else if arg.starts_with('-') {
            return match args[index..].iter().any(|a| a == "push") {
                true => refuse(format!("git option {arg} before push can change the pushed repository")),
                false => Ok(None),
            };
        } else {
            return Ok((arg == "push").then(|| &args[index + 1..]));
        }
    }
    Ok(None)
}

struct Push<'a> {
    multi_ref: Option<&'a str>,
    refspecs: Vec<&'a str>,
}

fn parse(args: &[String]) -> Push<'_> {
    let mut push = Push { multi_ref: None, refspecs: Vec::new() };
    let mut positional = 0;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if MULTI_REF.contains(&arg.as_str()) {
            push.multi_ref.get_or_insert(arg);
        } else if VALUED.contains(&arg.as_str()) {
            iter.next();
        } else if arg.starts_with('-') {
            continue;
        } else if positional == 0 {
            positional = 1;
        } else {
            push.refspecs.push(arg);
        }
    }
    push
}

fn destination(cwd: &Path, refspec: &str) -> Res<(bool, String)> {
    let spec = refspec.strip_prefix('+').unwrap_or(refspec);
    let (source, target) = spec.split_once(':').unwrap_or((spec, spec));
    if target.contains('*') {
        return refuse(format!("refspec {refspec} uses a pattern; name one destination ref"));
    }
    let target = match target {
        "" => return refuse(format!("refspec {refspec} has no destination")),
        "HEAD" | "@" => current_branch(cwd)?,
        full if full.starts_with("refs/") => full.to_owned(),
        short => format!("refs/heads/{short}"),
    };
    Ok((source.is_empty(), target))
}

fn current_branch(cwd: &Path) -> Res<String> {
    git(cwd, &["symbolic-ref", "-q", "HEAD"])
        .map_err(|_| Failure::new("push_target", "the push target cannot be resolved from a detached HEAD"))
}

fn writer_unit(store: &Path, cwd: &Path) -> Option<String> {
    let root = ledger::normalize(&store.join("writer-worktrees"));
    let path = ledger::normalize(cwd);
    let unit = path.strip_prefix(root).ok()?.components().next()?;
    unit.as_os_str().to_str().map(str::to_owned)
}

pub fn check_git_write(store: &Path, command: &str, args: &[String], cwd: &Path) -> Res<()> {
    if !is_git(command) {
        return Ok(());
    }
    let Some(args) = push_args(args)? else {
        return Ok(());
    };
    let push = parse(args);
    let refspecs = if push.refspecs.is_empty() { vec!["HEAD"] } else { push.refspecs.clone() };
    let Some(unit) = writer_unit(store, cwd) else {
        if let Some(option) = push.multi_ref.filter(|o| matches!(*o, "--all" | "--mirror")) {
            return refuse(format!("git push {option} can move integration refs; only the merge queue advances integration"));
        }
        for refspec in refspecs {
            if destination(cwd, refspec)?.1.to_ascii_lowercase().starts_with(INTEGRATION_PREFIX) {
                return refuse(format!("{refspec}: only the merge queue advances integration refs"));
            }
        }
        return Ok(());
    };
    base::require_slug("unit", &unit).map_err(|_| Failure::new("push_target", "the writer path does not name a unit"))?;
    let root = writer_path(store, &unit);
    let ctx = Context::new(store, &root)?;
    let storage = Ledger::open(&ctx.home)?;
    if !owned(&ctx, &storage, &root, &unit)? {
        return refuse(format!("{} is not the engine writer for unit {unit}", root.display()));
    }
    let assigned = format!("refs/heads/{}", ctx.branch(&unit));
    if let Some(option) = push.multi_ref {
        return refuse(format!("a managed writer may push only {assigned}, not git push {option}"));
    }
    if push.refspecs.is_empty() {
        return refuse(format!("a managed writer must name its destination {assigned}"));
    }
    for refspec in push.refspecs {
        let (delete, target) = destination(&root, refspec)?;
        if delete || !target.eq_ignore_ascii_case(&assigned) {
            return refuse(format!("{refspec}: a managed writer may push only {assigned}; integration advances through the merge queue"));
        }
    }
    Ok(())
}
