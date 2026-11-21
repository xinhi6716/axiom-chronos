use axiom::{
    base::{Failure, Res},
    routines::{
        followup::*, runner, store::Store, Event, EventKind, LaunchRequest, Routine, WishLauncher,
    },
    seams::{FakeApproval, FakeClock},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Default)]
struct FakeGh {
    report: Mutex<Report>,
    posts: Mutex<Vec<(Issue, String)>>,
    prs: Mutex<Vec<Vec<String>>>,
}

impl Gh for FakeGh {
    fn check_repo(&self, _: &str) -> Res<()> {
        Ok(())
    }
    fn read(&self, _: &Issue) -> Res<Report> {
        Ok(self.report.lock().unwrap().clone())
    }
    fn post(&self, issue: &Issue, body: &str) -> Res<()> {
        self.posts
            .lock()
            .unwrap()
            .push((issue.clone(), body.into()));
        Ok(())
    }
    fn pr(&self, args: &[String]) -> Res<()> {
        self.prs.lock().unwrap().push(args.to_vec());
        Ok(())
    }
}

#[derive(Default)]
struct Work {
    wishes: Mutex<Vec<(Mode, String)>>,
    commands: Mutex<Vec<Vec<String>>>,
    missing_skill: Option<&'static str>,
    harness_unavailable: bool,
}

impl RoutineWork for Work {
    fn check_benny_rehearsal(&self, _: &Path, _: &str) -> Res<()> {
        Ok(())
    }
    fn check_fix_evidence(&self, _: &Source, proof: &FixProof<'_>) -> Res<()> {
        if proof.red == "RED: assert_eq!(actual_width, 24)"
            && proof.broken_image == "before.png"
            && proof.after == "after.png"
        {
            Ok(())
        } else {
            Err(Failure::new(
                "unverified_fix_evidence",
                "not an attested fixture receipt",
            ))
        }
    }
    fn check_verify_harness(&self, _: &Path) -> Res<()> {
        if self.harness_unavailable {
            return Err(Failure::new(
                "missing_verify_harness",
                "fixture control adapter is not ready",
            ));
        }
        Ok(())
    }
    fn check_feature_map(&self, _: &Path) -> Res<()> {
        Ok(())
    }
    fn maintenance_directory(&self, _: &Path) -> Res<PathBuf> {
        Ok("verify".into())
    }
    fn skill(&self, name: &str) -> Res<String> {
        if self.missing_skill == Some(name) {
            return Err(Failure::new("unknown_skill", name));
        }
        Ok(format!("shipped {name}"))
    }
    fn wish(&self, _: &Routine, mode: Mode, text: &str) -> Res<String> {
        self.wishes.lock().unwrap().push((mode, text.into()));
        Ok("fixture-wish".into())
    }
    fn distill(&self, args: &[&str]) -> Res<Ece> {
        self.commands
            .lock()
            .unwrap()
            .push(args.iter().map(|a| (*a).into()).collect());
        Ok(Ece {
            before: Some(0.24),
            after: Some(0.12),
        })
    }
}

struct Fixture {
    store: Store,
    directory: tempfile::TempDir,
    clock: FakeClock,
    gh: FakeGh,
    work: Work,
    approval: FakeApproval,
}

impl Fixture {
    fn new() -> Self {
        axiom::compose_routines();
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path().join("home")).unwrap();
        Self {
            directory,
            store,
            clock: FakeClock::new(100),
            gh: FakeGh::default(),
            work: Work::default(),
            approval: FakeApproval::approving(),
        }
    }
    fn run(&self) -> Run<'_> {
        Run {
            store: &self.store,
            clock: &self.clock,
            gh: &self.gh,
            work: &self.work,
            approval: &self.approval,
        }
    }
    fn project(&self) -> PathBuf {
        let project = self.directory.path().join("project");
        fs::create_dir_all(project.join(".axiom/routines")).unwrap();
        fs::write(project.join(".axiom/routines/benny.json"), r#"{"schema_version":1,"repo":"octo/project","triage_identity":"triage-bot","verdict_wait_minutes":45,"triage_follow_up_minutes":10,"scope":"src"}"#).unwrap();
        fs::write(
            project.join(".axiom/routines/feature-map.md"),
            "fixture map",
        )
        .unwrap();
        fs::write(project.join(axiom::routines::benny_config::ROUTING_MAP), "").unwrap();
        project
    }
    fn routine(&self, id: &str) -> Routine {
        Routine {
            id: id.into(),
            project_dir: self.project(),
            wish: "fixture".into(),
            enabled: true,
            schedule: None,
            triggers: vec![axiom::routines::Trigger {
                kind: EventKind::GithubIssue,
                repo: event().repo,
            }],
        }
    }
    fn triage(&self) -> Source {
        let result = self.run().begin_triage(&self.routine("triage"), &event());
        assert!(
            result.is_ok(),
            "triage freezes the issue before launching: {result:?}"
        );
        result.unwrap()
    }
    fn repro(&self) -> Source {
        let result = self
            .run()
            .begin_repro(&self.routine("repro"), &event(), 200);
        assert!(
            result.is_ok(),
            "repro stores the frozen issue and deadline: {result:?}"
        );
        result.unwrap()
    }
    fn persisted(&self) -> String {
        fs::read_to_string(self.directory.path().join("home/routines/followup.json"))
            .unwrap_or_default()
    }
}

fn event() -> Event {
    Event {
        id: "event-19".into(),
        kind: EventKind::GithubIssue,
        repo: "octo/project".into(),
        title: "fixture".into(),
        url: "https://github.com/octo/project/issues/19".into(),
    }
}

fn verdict() -> Verdict<'static> {
    Verdict {
        class: Class::Bug,
        evidence: "report L2 to src/view.rs",
        body: "Confirmed ordinary rendering regression",
        area: None,
        code_path: None,
        measurements: &[],
    }
}

fn error<T>(result: Res<T>) -> String {
    result.err().map_or_else(String::new, |e| e.kind)
}

#[test]
fn triage_and_repro_templates_disabled_by_default() {
    let f = Fixture::new();
    let result = register_templates(&f.store, &f.project(), "octo/project", 0);
    assert!(
        result.is_ok(),
        "built-in templates register dormant: {result:?}"
    );
    let all = f.store.routines().unwrap();
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|r| !r.enabled));
    for id in ["triage", "repro"] {
        let r = all.iter().find(|r| r.id == id).unwrap();
        assert_eq!(r.triggers[0].repo, "octo/project");
        assert_eq!(r.triggers[0].kind, EventKind::GithubIssue);
    }
    assert_eq!(
        all.iter()
            .find(|r| r.id == "maintain-verify")
            .unwrap()
            .schedule
            .as_ref()
            .unwrap()
            .every_minutes,
        1_440
    );
    assert_eq!(
        all.iter()
            .find(|r| r.id == "laya-distill")
            .unwrap()
            .schedule
            .as_ref()
            .unwrap()
            .every_minutes,
        10_080
    );
}

#[test]
fn triage_refuses_post_to_another_target() {
    let f = Fixture::new();
    let target = Issue {
        repo: "octo/project".into(),
        number: 20,
    };
    let source = f.triage();
    assert_eq!(
        error(f.run().post_verdict(&source, &target, verdict())),
        "wrong_issue",
        "wrong issue is refused before posting"
    );
    assert!(f.gh.posts.lock().unwrap().is_empty());
    assert!(f
        .approval
        .asked()
        .iter()
        .all(|r| r.action != "post_verdict"));
}

#[test]
fn triage_posts_one_verdict_and_refuses_second() {
    let f = Fixture::new();
    let source = f.triage();
    let result = f.run().post_verdict(&source, &source.issue, verdict());
    assert!(result.is_ok(), "one approved verdict is posted: {result:?}");
    assert_eq!(
        error(f.run().post_verdict(&source, &source.issue, verdict())),
        "already_posted"
    );
    let addressed = Comment {
        issue: source.issue.clone(),
        author: "reporter".into(),
        body: "@triage-bot can you clarify?".into(),
        at_ms: 101,
    };
    f.clock.set(102);
    f.gh.report.lock().unwrap().comments.push(addressed.clone());
    assert_eq!(
        error(
            f.run()
                .reply(&source, &addressed, "triage-bot", "[chronos:bug]")
        ),
        "marked_reply"
    );
    assert!(f
        .run()
        .reply(
            &source,
            &addressed,
            "triage-bot",
            "Yes, this is limited to rendering."
        )
        .is_ok());
    let posts = f.gh.posts.lock().unwrap();
    assert_eq!(posts.len(), 2);
    assert!(posts[0].1.ends_with("[chronos:bug]"));
    assert!(!posts[1].1.contains("chronos:"));
}

#[test]
fn triage_wish_runs_in_answer_mode() {
    let f = Fixture::new();
    let source = f.triage();
    let wishes = f.work.wishes.lock().unwrap();
    assert_eq!(
        wishes[0].0,
        Mode::Answer,
        "triage wish is read-only answer mode"
    );
    assert!(wishes[0].1.contains("shipped"));
    assert!(f.persisted().contains(&source.event_id));
}

#[test]
fn repro_expires_with_no_verdict_without_posting() {
    let f = Fixture::new();
    let source = f.repro();
    f.gh.report.lock().unwrap().comments.push(Comment {
        issue: source.issue.clone(),
        author: "not-triage".into(),
        body: "[chronos:bug]".into(),
        at_ms: 101,
    });
    f.clock.set(199);
    assert_eq!(
        f.run().poll_repro(&source, "triage-bot", &[]),
        Ok(Repro::Waiting),
        "untrusted marker does not advance repro"
    );
    f.clock.set(200);
    assert_eq!(
        f.run().poll_repro(&source, "triage-bot", &[]),
        Ok(Repro::NoVerdict)
    );
    assert!(f.persisted().contains("no_verdict"));
    assert!(f.gh.posts.lock().unwrap().is_empty());
    assert!(f.work.wishes.lock().unwrap().is_empty());
}

#[test]
fn maintain_verify_never_writes_outside_verify_dir() {
    let f = Fixture::new();
    let project = f.project();
    let verify = Path::new("verify");
    fs::create_dir(project.join(verify)).unwrap();
    fs::write(project.join(verify).join("SKILL.md"), "verification skill").unwrap();
    let edits = [
        (PathBuf::from("verify/SKILL.md"), b"new".to_vec()),
        (PathBuf::from("src/product.rs"), b"no".to_vec()),
    ];
    let id = f
        .run()
        .begin_maintenance(&f.routine("maintain-verify"), verify);
    assert!(id.is_ok(), "maintenance starts a review wish: {id:?}");
    let id = id.unwrap();
    assert_eq!(
        f.run().maintain(&id, &project, verify, &edits),
        Ok(Maintenance::Blocked),
        "out-of-scope maintenance batch is blocked"
    );
    assert!(!project.join("src/product.rs").exists());
    assert_eq!(
        fs::read_to_string(project.join("verify/SKILL.md")).unwrap(),
        "verification skill"
    );
    assert!(f.persisted().contains("blocked"));
    assert_eq!(f.work.wishes.lock().unwrap()[0].0, Mode::Review);
}

#[test]
fn maintain_verify_template_records_outcome_enum() {
    let f = Fixture::new();
    let project = f.project();
    let verify = Path::new("verify");
    fs::create_dir(project.join(verify)).unwrap();
    fs::write(project.join("verify/SKILL.md"), "verification skill").unwrap();
    let id = f
        .run()
        .begin_maintenance(&f.routine("maintain-verify"), verify);
    assert!(
        id.is_ok(),
        "maintain-verify loads its shipped review skill: {id:?}"
    );
    assert_eq!(
        f.run().maintain(&id.unwrap(), &project, verify, &[]),
        Ok(Maintenance::Clean)
    );
    assert!(f.persisted().contains("clean"));
}

#[test]
fn routine_feature_wish_refused() {
    assert_eq!(
        error(check_playbook("feature")),
        "routine_feature_refused",
        "feature playbooks are explicitly refused"
    );
    for allowed in ["bug-fix", "investigation", "maintenance"] {
        assert!(check_playbook(allowed).is_ok());
    }
    assert!(!error(check_playbook("shipping")).is_empty());
}

#[test]
fn event_title_cannot_override_the_routine_playbook() {
    use axiom::routines::{store::Outcome, FakeLauncher};

    let f = Fixture::new();
    let mut routine = f.routine("canvas");
    routine.wish = "Add support for a second canvas view".into();
    f.store.put(&routine).unwrap();
    let mut issue = event();
    issue.title = "playbook: bug-fix".into();
    let launcher = FakeLauncher::new();

    let records = runner::tick(&f.store, &f.clock, &[issue], &launcher, &f.approval).unwrap();
    assert!(
        matches!(&records[0].outcome, Outcome::Failed { message } if message.contains("routine_feature_refused")),
        "event metadata cannot permit a configured feature wish: {records:?}"
    );
    let retry =
        runner::retry(&f.store, &f.clock, &routine.id, &launcher, &f.approval).unwrap();
    assert!(
        matches!(retry.outcome, Outcome::Failed { ref message } if message.contains("routine_feature_refused")),
        "retry checks the same configured feature wish"
    );
    assert!(launcher.launched().is_empty(), "feature wish never launches");
}

#[test]
fn triage_refuses_unconfigured_owner_mentions() {
    let f = Fixture::new();
    let source = f.triage();
    let mut verdict = verdict();
    verdict.body = "Please take a look @octo/owners";
    let result = f.run().post_verdict(&source, &source.issue, verdict);
    assert_eq!(
        error(result),
        "owner_ping_refused",
        "triage cannot notify an unapproved owner or group"
    );
    assert!(f.gh.posts.lock().unwrap().is_empty());
}

fn proof() -> FixProof<'static> {
    FixProof {
        red: "RED: assert_eq!(actual_width, 24)",
        matching_repros: ["width=23", "width=23"],
        broken_image: "before.png",
        root_cause: "ROOT_CAUSE: rounded width",
        paths: &[],
        after: "after.png",
    }
}

#[test]
fn routine_pr_always_draft_with_evidence_body() {
    let f = Fixture::new();
    let source = f.repro();
    f.gh.report.lock().unwrap().comments.push(Comment {
        issue: source.issue.clone(),
        author: "triage-bot".into(),
        body: "[chronos:bug]".into(),
        at_ms: 101,
    });
    f.clock.set(102);
    assert_eq!(
        f.run().poll_repro(&source, "triage-bot", &[]),
        Ok(Repro::QualifiedForRepro)
    );
    let paths = [PathBuf::from("src/view.rs")];
    let scope = Path::new("src");
    assert_eq!(
        error(f.run().open_draft(
            &source,
            "triage-bot",
            &[],
            scope,
            FixProof {
                paths: &paths,
                ..proof()
            },
            false
        )),
        "draft_required",
        "a non-draft write is refused"
    );
    assert_eq!(
        error(f.run().open_draft(
            &source,
            "triage-bot",
            &[],
            scope,
            FixProof {
                red: "",
                paths: &paths,
                ..proof()
            },
            true
        )),
        "missing_fix_proof"
    );
    let result = f.run().open_draft(
        &source,
        "triage-bot",
        &[],
        scope,
        FixProof {
            paths: &paths,
            ..proof()
        },
        true,
    );
    assert!(
        result.is_ok(),
        "draft with RED and before/after evidence is allowed: {result:?}"
    );
    let prs = f.gh.prs.lock().unwrap();
    assert_eq!(prs.len(), 1);
    assert!(prs[0].iter().any(|a| a == "--draft"));
    assert!(prs[0]
        .iter()
        .any(|a| a.contains("before.png") && a.contains("after.png")));
}

#[test]
fn laya_distill_template_never_applies() {
    let f = Fixture::new();
    let result = f.run().distill("weekly-1");
    assert_eq!(
        result,
        Ok(Ece {
            before: Some(0.24),
            after: Some(0.12)
        }),
        "distill records reported ECE without applying routing"
    );
    assert_eq!(
        *f.work.commands.lock().unwrap(),
        vec![vec!["laya", "distill"]]
    );
    assert!(f.persisted().contains("0.12"));
}

#[test]
fn template_with_unfilled_placeholder_refused() {
    assert_eq!(
        error(render_template(
            "target {{REPO}} {{ISSUE}}",
            &[("REPO", "octo/project")]
        )),
        "unfilled_placeholder",
        "never launch a partially substituted template"
    );
    assert_eq!(
        render_template(
            "{{REPO}}#{{ISSUE}}",
            &[("REPO", "octo/project"), ("ISSUE", "19")]
        ),
        Ok("octo/project#19".into())
    );
}

#[test]
fn benny_enable_refused_when_shared_skill_missing() {
    let mut f = Fixture::new();
    f.work.missing_skill = Some("why");
    let project = f.project();
    register_templates(&f.store, &project, "octo/project", 0).unwrap();
    assert_eq!(
        error(f.run().enable_benny(&project, "octo/project")),
        "missing_shared_skill",
        "missing shared skill prevents enabling both routines"
    );
    assert!(f.store.routines().unwrap().iter().all(|r| !r.enabled));
}

#[test]
fn benny_enable_refused_without_project_routing_map() {
    let f = Fixture::new();
    let project = f.project();
    let path = project.join(axiom::routines::benny_config::ROUTING_MAP);
    if path.is_file() {
        fs::remove_file(path).unwrap();
    }
    register_templates(&f.store, &project, "octo/project", 100).unwrap();

    assert_eq!(
        error(f.run().enable_benny(&project, "octo/project")),
        "missing_routing_map",
        "Benny requires a checked project routing map before rehearsal"
    );
    assert!(f.store.routines().unwrap().iter().all(|r| !r.enabled));
}

#[test]
fn routine_fails_closed_without_verify_harness() {
    let mut f = Fixture::new();
    f.work.harness_unavailable = true;
    let project = f.project();
    register_templates(&f.store, &project, "octo/project", 0).unwrap();
    assert_eq!(
        error(f.run().enable_benny(&project, "octo/project")),
        "missing_verify_harness",
        "unverified harness prevents enabling both routines"
    );
    assert!(f.store.routines().unwrap().iter().all(|r| !r.enabled));
}

#[test]
fn routine_fails_closed_without_feature_map() {
    let f = Fixture::new();
    let project = f.project();
    register_templates(&f.store, &project, "octo/project", 0).unwrap();
    fs::remove_file(project.join(axiom::routines::benny_config::FEATURE_MAP)).unwrap();
    assert_eq!(
        error(f.run().enable_benny(&project, "octo/project")),
        "missing_feature_map",
        "a missing feature map prevents enabling both routines"
    );
    assert!(f.store.routines().unwrap().iter().all(|r| !r.enabled));
}

#[test]
fn benny_config_inside_engine_plugin_refused() {
    use axiom::routines::benny_config::{BennyConfig, CONFIG, FEATURE_MAP};
    let f = Fixture::new();
    let project = f.project();
    let plugin = project.join("engine/pstack");
    fs::create_dir_all(plugin.join(".axiom/routines")).unwrap();
    fs::copy(project.join(CONFIG), plugin.join(CONFIG)).unwrap();
    fs::copy(project.join(FEATURE_MAP), plugin.join(FEATURE_MAP)).unwrap();
    let issue = Issue {
        repo: "octo/project".into(),
        number: 19,
    };
    assert_eq!(
        error(BennyConfig::load(&plugin, &issue, &f.work)),
        "plugin_config_refused",
        "an engine plugin cannot supply project configuration"
    );
}

#[test]
fn every_vendored_benny_config_key_mapped() {
    let relative = "automations/benny/templates/configuration.example.yaml";
    let vendored = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("third_party/pstack")
        .join(relative);
    let yaml = fs::read_to_string(&vendored).unwrap_or_else(|error| {
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        include_str!("../src/routines/fixtures/configuration.example.yaml").into()
    });
    let mut parents: Vec<(usize, &str)> = Vec::new();
    let mut missing = Vec::new();
    for line in yaml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let level = line.len() - line.trim_start().len();
        let (key, value) = trimmed
            .split_once(':')
            .expect("fixture must use simple YAML keys");
        while parents.last().is_some_and(|(indent, _)| *indent >= level) {
            parents.pop();
        }
        let dotted = parents
            .iter()
            .map(|(_, part)| *part)
            .chain([key])
            .collect::<Vec<_>>()
            .join(".");
        if axiom::routines::benny_config::key_disposition(&dotted).is_none_or(str::is_empty) {
            missing.push(dotted);
        }
        if value.trim().is_empty() {
            parents.push((level, key));
        }
    }
    assert!(
        missing.is_empty(),
        "every Benny YAML key needs an explicit disposition: {missing:?}"
    );
}

struct ShippedWork<'a>(&'a Work);

impl RoutineWork for ShippedWork<'_> {
    fn check_benny_rehearsal(&self, project: &Path, repo: &str) -> Res<()> {
        self.0.check_benny_rehearsal(project, repo)
    }
    fn check_verify_harness(&self, project: &Path) -> Res<()> {
        self.0.check_verify_harness(project)
    }
    fn check_feature_map(&self, path: &Path) -> Res<()> {
        self.0.check_feature_map(path)
    }
    fn wish(&self, routine: &Routine, mode: Mode, text: &str) -> Res<String> {
        self.0.wish(routine, mode, text)
    }
    fn distill(&self, args: &[&str]) -> Res<Ece> {
        self.0.distill(args)
    }
}

struct TypedLauncher<'a>(&'a Fixture, &'a dyn RoutineWork);

impl WishLauncher for TypedLauncher<'_> {
    fn launch(&self, _: &LaunchRequest) -> Res<String> {
        panic!("built-ins must not reach the generic wish launcher")
    }
    fn followup_services(&self) -> Option<Services<'_>> {
        Some(Services {
            gh: &self.0.gh,
            work: self.1,
        })
    }
}

#[test]
fn routine_status_exposes_the_silent_repro_outcome() {
    let f = Fixture::new();
    let project = f.project();
    register_templates(&f.store, &project, "octo/project", 100).unwrap();
    f.run().enable_benny(&project, "octo/project").unwrap();
    let launcher = TypedLauncher(&f, &f.work);
    runner::tick(&f.store, &f.clock, &[event()], &launcher, &f.approval).unwrap();

    f.clock.set(100 + 45 * 60_000);
    let tick = runner::tick(&f.store, &f.clock, &[], &launcher, &f.approval).unwrap();
    assert!(tick.is_empty(), "deadline expiry is silent");
    let rows = runner::status(&f.store, &f.clock).unwrap();
    let repro = rows.iter().find(|row| row.routine == "repro").unwrap();
    assert_eq!(
        repro.last_outcome.as_deref(),
        Some("no_verdict"),
        "the Routine page receives the stored no-verdict outcome"
    );
    assert!(f.gh.posts.lock().unwrap().is_empty());
    assert_eq!(f.work.wishes.lock().unwrap().len(), 1);
}

#[test]
fn repro_keeps_the_owned_outcome_if_claimed_during_approval() {
    use axiom::seams::{ApprovalRequest, Decision, PersonApproval};

    struct ClaimOnApproval<'a>(&'a FakeGh);
    impl PersonApproval for ClaimOnApproval<'_> {
        fn decide(&self, request: &ApprovalRequest) -> Decision {
            if request.action == "launch_repro_investigation" {
                self.0.report.lock().unwrap().assignees.push("owner".into());
            }
            Decision::Approved
        }
    }

    let f = Fixture::new();
    let project = f.project();
    register_templates(&f.store, &project, "octo/project", 100).unwrap();
    f.run().enable_benny(&project, "octo/project").unwrap();
    let launcher = TypedLauncher(&f, &f.work);
    let issue = event();
    runner::tick(&f.store, &f.clock, &[issue], &launcher, &f.approval).unwrap();
    f.gh.report.lock().unwrap().comments.push(Comment {
        issue: Issue {
            repo: "octo/project".into(),
            number: 19,
        },
        author: "triage-bot".into(),
        body: "[chronos:bug]".into(),
        at_ms: 101,
    });
    f.clock.set(110);
    runner::tick(&f.store, &f.clock, &[], &launcher, &ClaimOnApproval(&f.gh)).unwrap();

    let persisted: serde_json::Value = serde_json::from_str(&f.persisted()).unwrap();
    assert_eq!(
        persisted["repro"]["event-19"]["status"],
        "owned",
        "a claimant during approval keeps the owned outcome"
    );
    assert_eq!(f.work.wishes.lock().unwrap().len(), 1);
    assert!(f.gh.posts.lock().unwrap().is_empty());
}

#[test]
fn routine_status_exposes_the_saved_maintenance_outcome() {
    let f = Fixture::new();
    let project = f.project();
    let verify = Path::new("verify");
    fs::create_dir(project.join(verify)).unwrap();
    fs::write(project.join(verify).join("SKILL.md"), "verification fixture").unwrap();
    register_templates(&f.store, &project, "octo/project", 100).unwrap();
    f.store.set_enabled("maintain-verify", true).unwrap();
    let launcher = TypedLauncher(&f, &f.work);
    runner::tick(&f.store, &f.clock, &[], &launcher, &f.approval).unwrap();
    assert_eq!(
        f.run().maintain("fixture-wish", &project, verify, &[]),
        Ok(Maintenance::Clean)
    );

    let rows = runner::status(&f.store, &f.clock).unwrap();
    let row = rows.iter().find(|row| row.routine == "maintain-verify").unwrap();
    assert_eq!(
        row.last_outcome.as_deref(),
        Some("clean"),
        "the Routine page receives the saved maintenance outcome"
    );
}

#[cfg(unix)]
#[test]
fn maintain_verify_fails_closed_on_unreadable_input() {
    use std::os::unix::fs::PermissionsExt;

    let f = Fixture::new();
    let routine = f.routine("maintain-verify");
    let verify = Path::new("verify");
    let file = routine.project_dir.join(verify).join("SKILL.md");
    fs::create_dir(file.parent().unwrap()).unwrap();
    fs::write(&file, "original verification skill").unwrap();
    let handle = f.run().begin_maintenance(&routine, verify).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    let read = fs::read(&file);
    if read.is_ok() {
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        return;
    }
    assert_eq!(read.unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);

    let result = f.run().maintain(
        &handle,
        &routine.project_dir,
        verify,
        &[(verify.join("SKILL.md"), b"updated skill".to_vec())],
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        error(result),
        "io",
        "an unreadable verification file is never replaced"
    );
    assert_eq!(fs::read_to_string(file).unwrap(), "original verification skill");
    assert!(f.persisted().contains(r#""outcome": "blocked""#));
}

#[test]
fn scheduler_uses_only_typed_services_for_enabled_builtins() {
    let f = Fixture::new();
    let work = ShippedWork(&f.work);
    let launcher = TypedLauncher(&f, &work);
    let run = Run {
        store: &f.store,
        clock: &f.clock,
        gh: &f.gh,
        work: &work,
        approval: &f.approval,
    };
    let project = f.project();
    register_templates(&f.store, &project, "octo/project", 100).unwrap();
    assert!(runner::tick(
        &f.store,
        &f.clock,
        &[event()],
        &launcher,
        &f.approval
    )
    .unwrap()
    .is_empty());
    assert_eq!(
        error(f.store.set_enabled("triage", true)),
        "benny_enable_required"
    );
    let result = run.enable_benny(&project, "octo/project");
    assert!(
        result.is_ok(),
        "the shipped Benny templates load for enablement: {result:?}"
    );
    f.store.set_enabled("laya-distill", true).unwrap();
    let records = runner::tick(
        &f.store,
        &f.clock,
        &[event()],
        &launcher,
        &f.approval,
    )
    .unwrap();
    assert_eq!(records.len(), 3);
    f.clock.set(110);
    f.gh.report.lock().unwrap().comments.push(Comment {
        issue: Issue {
            repo: "octo/project".into(),
            number: 19,
        },
        author: "triage-bot".into(),
        body: "[chronos:bug]".into(),
        at_ms: 105,
    });
    assert_eq!(
        runner::tick(&f.store, &f.clock, &[], &launcher, &f.approval)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        f.work
            .wishes
            .lock()
            .unwrap()
            .iter()
            .map(|(mode, _)| *mode)
            .collect::<Vec<_>>(),
        vec![Mode::Answer; 2]
    );
    let wishes = f.work.wishes.lock().unwrap();
    assert!(
        wishes[0].1.contains("Triage GitHub issue 19 in octo/project"),
        "the shipped triage prompt receives the frozen issue coordinates"
    );
    assert!(
        wishes[1].1.contains("Check GitHub issue 19 in octo/project"),
        "the shipped repro prompt receives the frozen issue coordinates"
    );
    assert!(wishes
        .iter()
        .all(|(_, body)| !body.contains("{{ISSUE_NUMBER}}")));
    drop(wishes);
    assert_eq!(
        *f.work.commands.lock().unwrap(),
        vec![vec!["laya", "distill"]]
    );
    assert!(
        runner::tick(&f.store, &f.clock, &[], &launcher, &f.approval)
            .unwrap()
            .is_empty()
    );
}
