use super::*;
use std::collections::BTreeSet;

const HELP: &str = "\
Usage: axiom status watch-pr [options]

Watch one pull request, a connected stack, or an immutable queued stack.
JSON (NDJSON while polling) is the default; --pretty renders human text.

  --owner <owner> --repo <repo>   Select a GitHub repository
  --pr <number>                  Select the pull request
  --stack                        Watch the connected stack
  --queued-stack                 Follow the merge frontier
  --stack-prs <n,...>            Freeze the queued stack bottom-to-top
  --interval <seconds>           Poll interval (default 60)
  --sweep-interval <seconds>     Whole-stack sweep interval (default 300)
  --timeout <seconds>            Overall timeout (0 disables it)
  --max-query-errors <count>     Consecutive errors before a blocker (default 5)
  --allow-draft                  Include drafts in readiness decisions
  --status-only                  Report one snapshot
  --pretty                       Print human-readable verdicts
  --help, -h                     Show this help
";
fn parse_pr_num(s: &str) -> Result<u64, ()> {
    s.trim()
        .strip_prefix('#')
        .unwrap_or(s.trim())
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or(())
}
fn parse_pos(s: &str) -> Result<f64, ()> {
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.0)
        .ok_or(())
}
fn parse_non_neg(s: &str) -> Result<f64, ()> {
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or(())
}
fn parse_pos_int(s: &str) -> Result<usize, ()> {
    s.parse::<usize>().ok().filter(|v| *v > 0).ok_or(())
}
pub fn parse_args(argv: &[&str]) -> Result<CliOptions, (i32, String)> {
    if argv.iter().any(|a| *a == "--help" || *a == "-h") {
        return Err((0, HELP.into()));
    }
    let (mut owner, mut repo, mut pr, mut stack, mut queued) = (None, None, None, false, false);
    let (mut stack_prs, mut status_only, mut pretty) = (Vec::new(), false, false);
    let mut polling = PollingOptions {
        interval: 60.0,
        sweep_interval: 300.0,
        timeout: 0.0,
        max_query_errors: 5,
        allow_draft: false,
    };
    let (mut i, mut has_stack_prs) = (0, false);
    let usage = |msg: String| (64, format!("error: {msg}\n"));
    while i < argv.len() {
        let next = |i: &mut usize, opt: &str| -> Result<&str, (i32, String)> {
            *i += 1;
            argv.get(*i)
                .copied()
                .ok_or_else(|| usage(format!("option '{opt}' argument missing")))
        };
        match argv[i] {
            "--owner" => owner = Some(next(&mut i, "--owner <owner>")?.into()),
            "--repo" => repo = Some(next(&mut i, "--repo <repo>")?.into()),
            "--pr" => {
                let v = next(&mut i, "--pr <number>")?;
                pr = Some(parse_pr_num(v).map_err(|_| {
                    usage(format!("option '--pr <number>' argument '{v}' is invalid"))
                })?);
            }
            "--stack" => stack = true,
            "--queued-stack" => queued = true,
            "--stack-prs" => {
                let v = next(&mut i, "--stack-prs <n,...>")?;
                let mut seen = BTreeSet::new();
                let mut nums = Vec::new();
                for part in v.split(',') {
                    let n = parse_pr_num(part).map_err(|_| {
                        usage(format!(
                            "option '--stack-prs <n,...>' argument '{v}' is invalid"
                        ))
                    })?;
                    if !seen.insert(n) {
                        return Err(usage(format!("option '--stack-prs <n,...>' argument '{v}' is invalid. contains a duplicate PR")));
                    }
                    nums.push(n);
                }
                if nums.is_empty() {
                    return Err(usage("option '--stack-prs <n,...>' cannot be empty".into()));
                }
                stack_prs = nums;
                has_stack_prs = true;
            }
            "--interval" => {
                let v = next(&mut i, "--interval <seconds>")?;
                polling.interval = parse_pos(v).map_err(|_| {
                    usage(format!(
                        "option '--interval <seconds>' argument '{v}' is invalid"
                    ))
                })?;
            }
            "--sweep-interval" => {
                let v = next(&mut i, "--sweep-interval <seconds>")?;
                polling.sweep_interval = parse_pos(v).map_err(|_| {
                    usage(format!(
                        "option '--sweep-interval <seconds>' argument '{v}' is invalid"
                    ))
                })?;
            }
            "--timeout" => {
                let v = next(&mut i, "--timeout <seconds>")?;
                polling.timeout = parse_non_neg(v).map_err(|_| {
                    usage(format!(
                        "option '--timeout <seconds>' argument '{v}' is invalid"
                    ))
                })?;
            }
            "--max-query-errors" => {
                let v = next(&mut i, "--max-query-errors <count>")?;
                polling.max_query_errors = parse_pos_int(v).map_err(|_| {
                    usage(format!(
                        "option '--max-query-errors <count>' argument '{v}' is invalid"
                    ))
                })?;
            }
            "--status-only" => status_only = true,
            "--allow-draft" => polling.allow_draft = true,
            "--pretty" => pretty = true,
            other => return Err(usage(format!("unknown option '{other}'"))),
        }
        i += 1;
    }
    if stack && queued {
        return Err(usage(
            "option '--stack' cannot be used with option '--queued-stack'".into(),
        ));
    }
    if has_stack_prs && !queued {
        return Err(usage("--stack-prs requires --queued-stack".into()));
    }
    let mode = if queued {
        "queued-stack"
    } else if stack {
        "stack"
    } else {
        "single"
    }
    .into();
    Ok(CliOptions {
        owner,
        repo,
        pr,
        mode,
        stack_prs,
        status_only,
        pretty,
        polling,
    })
}
pub fn main_with(
    argv: &[&str],
    reader: &mut dyn GitHubReader,
    clock: &mut dyn WatchClock,
) -> (i32, Vec<String>, Vec<String>) {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let code = main_to(
        argv,
        reader,
        clock,
        &mut |s| stdout.push(s.to_owned()),
        &mut |s| stderr.push(s.to_owned()),
    );
    (code, stdout, stderr)
}

pub fn main_to(
    argv: &[&str],
    reader: &mut dyn GitHubReader,
    clock: &mut dyn WatchClock,
    out: &mut dyn FnMut(&str),
    err: &mut dyn FnMut(&str),
) -> i32 {
    let opts = match parse_args(argv) {
        Ok(o) => o,
        Err((code, message)) => {
            if code == 0 {
                out(&message);
            } else {
                err(&message);
            }
            return code;
        }
    };
    let render = if opts.pretty {
        render_pretty
    } else {
        render_json
    };
    let contexts = resolve_context(
        reader,
        opts.owner.as_deref(),
        opts.repo.as_deref(),
        opts.pr.or_else(|| opts.stack_prs.first().copied()),
    )
    .and_then(|seed| {
        if !opts.stack_prs.is_empty() {
            Ok(opts
                .stack_prs
                .iter()
                .map(|&number| PrContext {
                    number,
                    ..seed.clone()
                })
                .collect())
        } else if opts.mode == "single" {
            Ok(vec![seed])
        } else {
            discover_stack(reader, &seed)
        }
    });
    let contexts = match contexts {
        Ok(contexts) => contexts,
        Err(failure) => {
            let v = super::policy::status_query_verdict(clock, &mut 0, &opts.mode, 1, &failure);
            out(&render(&v));
            return 7;
        }
    };
    let mut emit = |verdict| out(&render(&verdict));
    let result = if opts.mode == "queued-stack" && !opts.status_only {
        run_queued(reader, clock, &mut emit, &contexts, &opts.polling)
    } else {
        run_simple(
            reader,
            clock,
            &mut emit,
            &contexts,
            &opts.mode,
            opts.status_only,
            &opts.polling,
        )
    };
    match result {
        Ok(v) => {
            out(&render(&v));
            v["exitCode"].as_i64().unwrap_or(1) as i32
        }
        Err(message) => {
            err(&format!("error: {message}\n"));
            1
        }
    }
}
struct RealClock(std::time::Instant);
impl WatchClock for RealClock {
    fn now(&self) -> f64 {
        self.0.elapsed().as_secs_f64()
    }
    fn observed_at(&self) -> String {
        crate::base::now_iso()
    }
    fn sleep(&mut self, seconds: f64) -> Result<(), String> {
        std::thread::sleep(std::time::Duration::from_secs_f64(seconds.max(0.0)));
        Ok(())
    }
}
pub fn run_cli(args: &[String]) -> i32 {
    let refs: Vec<_> = args.iter().map(String::as_str).collect();
    let mut reader = GhGitHubReader::new("gh");
    let mut clock = RealClock(std::time::Instant::now());
    use std::io::{self, Write};
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    main_to(
        &refs,
        &mut reader,
        &mut clock,
        &mut |line| {
            let _ = out.write_all(line.as_bytes()).and_then(|_| out.flush());
        },
        &mut |line| {
            let _ = err.write_all(line.as_bytes()).and_then(|_| err.flush());
        },
    )
}
