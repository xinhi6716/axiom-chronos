use axiom::{
    base::Res,
    routines::{followup::*, store::Store, Event, EventKind, Routine},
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
}

impl RoutineWork for Work {
    fn check_verify_harness(&self, _: &Path) -> Res<()> {
        Ok(())
    }
    fn check_feature_map(&self, _: &Path) -> Res<()> {
        Ok(())
    }
    fn skill(&self, name: &str) -> Res<String> {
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
