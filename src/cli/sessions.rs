use super::{base, io, research_budget, session, usage, value};

pub(super) fn session_command(skill: &str, args: &[String]) -> i32 {
    let mut project = match std::env::current_dir() {
        Ok(p) => p,
        Err(e) => return usage(e),
    };
    let mut turns = (skill == "research").then_some(40);
    let (mut no_architect, mut creative, mut resume, mut project_set) =
        (false, false, None, false);
    let mut launch = session::Launch::default();
    let mut caps = std::collections::BTreeMap::new();
    const RESUME_USAGE: &str = "--resume takes a session id and an optional message";
    if skill == "wish" && args.iter().any(|a| a == "--resume") {
        let mut j = 0;
        let mut seen = false;
        while j < args.len() {
            match args[j].as_str() {
                "--resume" if !seen && j + 1 < args.len() && !args[j + 1].starts_with('-') => {
                    seen = true;
                    j += 2;
                }
                "--max-turns" if j + 1 < args.len() => {
                    j += 2;
                }
                "--" if seen => break,
                s if seen && !s.starts_with('-') => break,
                _ => return usage(RESUME_USAGE),
            }
        }
        if !seen {
            return usage(RESUME_USAGE);
        }
    }
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--project" => match value(args, &mut i, "--project") {
                Ok(v) => {
                    project = v.into();
                    project_set = true;
                }
                Err(e) => return usage(e),
            },
            "--max-turns" => match value(args, &mut i, "--max-turns").and_then(|s| {
                s.parse::<std::num::NonZeroU32>()
                    .map(std::num::NonZeroU32::get)
                    .map_err(|_| "--max-turns requires an integer above 0".into())
            }) {
                Ok(v) => turns = Some(v),
                Err(e) => return usage(e),
            },
            "--resume" if skill == "wish" => match value(args, &mut i, "--resume") {
                Ok(v) if resume.is_none() => resume = Some(v),
                _ => return usage(RESUME_USAGE),
            },
            "--land" if skill == "wish" => match value(args, &mut i, "--land").and_then(|s| {
                s.parse::<bool>().map_err(|_| "--land requires true or false".into())
            }) {
                Ok(land) => launch.land = Some(land),
                Err(e) => return usage(e),
            },
            flag if skill == "wish" && flag.starts_with("--land=") => {
                match flag["--land=".len()..].parse::<bool>() {
                    Ok(land) => launch.land = Some(land),
                    Err(_) => return usage("--land requires true or false"),
                }
            }
            "--creative" if skill == "wish" => creative = true,
            "--no-architect" if skill == "wish" => no_architect = true,
            "--advanced-research" => launch.advanced_research = true,
            "--need-space" => match value(args, &mut i, "--need-space").and_then(|s| {
                crate::storage::preflight::parse_size(&s)
                    .ok_or_else(|| "--need-space requires a valid size".into())
            }) {
                Ok(bytes) => launch.need_bytes = Some(bytes),
                Err(e) => return usage(e),
            },
            flag @ "--council-rounds" => {
                match value(args, &mut i, flag) { Ok(v) => { caps.insert(crate::council::budgets::ROUNDS, v); }, Err(e) => return usage(e) }
            },
            "--" => {
                i += 1;
                break;
            }
            s if s.starts_with('-') => return usage(format!("unrecognized option: {s}")),
            _ => break,
        }
        i += 1;
    }
    if !caps.is_empty() && !launch.advanced_research { return usage("budget options require --advanced-research"); }
    if launch.advanced_research {
        launch.council_budgets = match crate::council::Budgets::parse(|k| caps.get(k).cloned().or_else(|| crate::council::budgets::env_value(k))) {
            Ok(b) => Some(b), Err(e) => return usage(e),
        };
    }
    // p5b-cli begin
    if launch.advanced_research {
        match base::data_home().and_then(|home| crate::research_program::history::estimate(&home, crate::research_program::PROGRAM_TYPE, &research_budget::default_models()?)) {
            Ok(estimate) => eprintln!("{}", estimate.line()),
            Err(e) => eprintln!("estimate unavailable: {}", e.message),
        }
    }
    // p5b-cli end
    if let Some(id) = resume {
        if project_set || no_architect || creative {
            return usage(RESUME_USAGE);
        }
        let message = (i < args.len()).then(|| args[i..].join(" "));
        return match session::Config::from_env().and_then(|config| session::resume(
            &config,
            &id,
            turns,
            message.as_deref(),
            Box::new(io::BufReader::new(io::stdin())),
            &mut io::stdout(),
        )) {
            Ok(code) => code,
            Err(e) if e.kind == "disk_space" => {
                println!("{}", e.message);
                75
            }
            Err(e) => usage(e.message),
        };
    }
    if i == args.len() && !creative {
        return usage(format!(
            "{skill}: say what you want, e.g. axiom {skill} {}",
            if skill == "wish" {
                "add a --stats flag to cli.py"
            } else {
                "how does oxide thickness affect RRAM endurance?"
            }
        ));
    }
    if !project.is_absolute() {
        project = match std::env::current_dir() {
            Ok(p) => p.join(project),
            Err(e) => return usage(e),
        };
    }
    if !project.is_dir() {
        return usage(format!(
            "--project is not a directory: {}",
            project.display()
        ));
    }
    // The session preflight currently applies to wish; apply the explicit
    // space requirement to research as well.
    if skill == "research" && launch.need_bytes.is_some() {
        let result = (|| -> crate::base::Res<Option<String>> {
            let home = base::axiom_home()?;
            let policy = crate::storage::Policy::load(&home)?;
            let probe = crate::storage::preflight::os_probe();
            let need = crate::storage::preflight::need(
                &policy,
                crate::storage::preflight::Kind::Wish,
                launch.need_bytes,
                Some(&project),
                None,
            )?;
            for path in [&project, &home] {
                let check = crate::storage::preflight::check(
                    &home,
                    &*probe,
                    &policy,
                    path,
                    crate::storage::preflight::Kind::Wish,
                    need,
                )?;
                if !check.ok {
                    return Ok(Some(check.line()));
                }
            }
            Ok(None)
        })();
        match result {
            Ok(Some(line)) => {
                println!("{line}");
                return 75;
            }
            Ok(None) => (),
            Err(e) => {
                eprintln!("axiom: {}", e.message);
                return 1;
            }
        }
    }
    let text = session::wish_text(&args[i..].join(" "), creative, no_architect);
    match session::Config::from_env().and_then(|config| session::run_with(
        &config,
        skill,
        &text,
        &project,
        turns,
        Box::new(io::BufReader::new(io::stdin())),
        &mut io::stdout(),
        &launch,
    )) {
        Ok(code) => code,
        Err(e) if e.kind == "disk_space" => {
            println!("{}", e.message);
            75
        }
        Err(e) => usage(e.message),
    }
}
pub(super) fn wait_command(args: &[String]) -> i32 {
    let [id] = args else {
        return usage("wait takes only a session id");
    };
    match session::Config::from_env().and_then(|config| session::wait_and_resume(
        &config,
        id,
        Box::new(io::BufReader::new(io::stdin())),
        &mut io::stdout(),
    )) {
        Ok(code) => code,
        Err(e) => usage(e.message),
    }
}
