pub mod app;
pub mod base;
pub mod board;
pub mod bridge;
pub mod cli;
pub mod codex;
pub mod compute;
pub mod council;
#[cfg(feature = "app")]
pub mod desktop;
pub mod engine;
pub mod evolve;
pub mod goal;
pub mod graph;
pub mod hook;
pub mod host;
pub mod laya;
pub mod linux;
pub mod memory;
pub mod modes; // 2c modes
pub mod orch;
pub mod paper; // p8
pub mod provenance;
pub mod research_program;
// --- research workspace (phase 9) ---
pub mod research_workspace;
// --- end research workspace (phase 9) ---
pub mod review;
pub mod routines;
pub mod seams;
pub mod service;
pub mod session;
pub(crate) mod setup;
pub mod storage;
pub mod usage;
pub mod workshop;
pub mod playbook;
pub mod prose;
pub mod verify_harness;
pub mod slop;
pub mod sandbox;

use base::{events, Failure, Res};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}};
use usage::review_stats::{self, FirstPassInput, FixInput, ReviewInput, StoreSource};

/// Installs the built-in graph transaction adapter, the memory correction and the store reads
/// the screens use, for direct library use. An explicitly installed graph adapter takes precedence.
pub fn compose_graph() {
    crate::seams::install_default_graph_tx(&crate::graph::store::GraphTxAdapter);
    crate::seams::install_memory_correction(|home, record| memory::Memory::open(home)?.record(record));
    crate::seams::install_store_reads(crate::seams::StoreReads {
        map: |text| {
            orch::parse_map(text).map(|map| {
                map.modules.into_iter().map(|m| crate::seams::MapModule { id: m.id, kind: m.kind, shared_owner: m.shared_owner }).collect()
            })
        },
        claims: |store| {
            orch::store::read_claims(store).map(|claims| {
                claims.into_iter().map(|c| crate::seams::ClaimHolder { pid: c.pid, attempt: c.attempt }).collect()
            })
        },
    });
}

const PAPER_PORTS: seams::paper::Ports = seams::paper::Ports {
    fable: council::paper_ports::fable,
    gemini: council::paper_ports::gemini,
    gemini_model: usage::pools::HYDROGEN_XHIGH,
    check_model: |store, home, member, model| {
        engine::budgets::check_model(store, home, paper_role(member), "paper", model)
    },
    charge: |store, home, member, model, total, usd, receipt| {
        engine::budgets::record_receipt(store, paper_role(member), receipt, "paper")?;
        usage::pools::charge(home, model, total, usd, "paper").map(|_| ())
    },
    providers: |setup, store| base::domain::PaperProviders {
        fable: Box::new(paper::paper_member::PaperFable::new(
            setup.fable.clone(),
            paper::paper_dir(store).join("fable-meter.json"),
            f64::INFINITY,
        )),
        gemini: Box::new(paper::paper_member::PaperGemini::new(setup.argon.clone())),
    },
};

fn paper_role(member: &str) -> engine::budgets::Role {
    if member == "reviewer" {
        engine::budgets::Role::Reviewer
    } else {
        engine::budgets::Role::CouncilMember
    }
}

const RESEARCH_PORTS: seams::research::Ports = seams::research::Ports {
    debate: |setup, astra, cwd, plan_path, schema_path, brief, stop| {
        council::run_with_events(
            setup,
            &council::Request {
                brief: brief.into(),
                cwd: cwd.into(),
                plan_path: plan_path.into(),
                schema_path: schema_path.into(),
            },
            astra,
            stop,
            &|_| {},
        )
    },
    max_digest_chars: council::DIGEST_MAX_CHARS,
    member_pack: |store, session, prompt, paths, vendored_root| {
        council::packet::build_member_pack(store, session, prompt, paths, vendored_root)
            .map(|pack| pack.prompt)
    },
    council_models,
    estimate: |home, models, budget| {
        let estimate = research_program::history::estimate(home, research_program::PROGRAM_TYPE, models)?;
        Ok(if budget { research_program::budget::estimate_line(&estimate, models) } else { estimate.line() })
    },
    raise: |store, cap, approval| {
        let run_id = store
            .file_name()
            .ok_or_else(|| base::Failure::new("invalid_argument", "store has no directory name"))?
            .to_string_lossy();
        let path = research_program::program_dir(store).join("budget.json");
        std::fs::metadata(&path).map_err(|e| base::Failure::new("io", format!("{}: {e}", path.display())))?;
        research_program::budget::Budget::open(&path, &run_id, 0.0)?.raise(cap, approval)
    },
    principle_ids: engine::pstack::principle_ids,
    skill: engine::pstack::skill,
    check_budget: |store| engine::budgets::check(store, engine::budgets::Role::CouncilMember, "program"),
    role: || engine::budgets::Role::CouncilMember.name(),
    spend_event: engine::kinds::ROLE_SPEND,
};

fn council_models(models: &mut Vec<String>, home: &Path) -> Res<()> {
    let setting = crate::council::settings::parse_argon_every_round(
        base::env_value(crate::council::settings::ARGON_EVERY_ROUND_ENV),
    )?.map_or_else(|| crate::council::settings::load(home).map(|s| s.argon_every_round), Ok)?;
    if setting {
        let rounds = crate::council::Budgets::from_env()?.rounds;
        for _ in 0..rounds {
            models.extend(["argon".to_owned(), "argon".to_owned(), "argon".to_owned()]);
        }
    }
    Ok(())
}

fn install_council_transport() {
    council::install_gemini_transport(paper::http::CurlTransport::gemini_json);
}

pub fn compose_routines() {
    routines::install_ports(routines::Ports {
        skill: |name| {
            let template = match name {
                "benny/triage-automation-prompt" => {
                    "pstack/automations/benny/templates/triage-automation-prompt.md"
                }
                "benny/reproduce-automation-prompt" => {
                    "pstack/automations/benny/templates/reproduce-automation-prompt.md"
                }
                _ => return engine::pstack::skill(name),
            };
            engine::pstack_files::FILES
                .iter()
                .find(|(path, _)| *path == template)
                .map(|(_, text)| (*text).to_owned())
                .ok_or_else(|| base::Failure::new("missing_template", format!("missing shipped {template}")))
        },
        classify: |wish| playbook::classify(wish, "routine").map(playbook::id),
        maintain_verify_enabled: |store, repo, enabled| {
            let policy = verify_harness::maintenance_policy(store, repo, enabled)?;
            policy["enabled"].as_bool().ok_or_else(|| {
                base::Failure::new("verify_maintenance", "maintenance policy did not resolve enablement")
            })
        },
    });
}

/// Assembles evidence providers at the crate boundary for the CLI composition root.
fn install_cli_evidence_gates() {
    prose::install_command_factory(|program| base::proc::cmd(program));
    crate::install_accept_gates!(
        crate::engine::policy,
        crate::engine::pstack,
        crate::playbook,
        crate::prose,
        crate::linux::run_validation
    )
    .expect("install the CLI evidence gates");
}

/// Installs the engine reader for arena records used by orchestration.
pub fn install_arena_records() -> base::Res<()> {
    for installed in [
        seams::arena_record::install_adapter(Box::new(engine::arena::Records)),
        playbook::install_arena_reader(seams::arena_record::active),
    ] {
        if let Err(error) = installed {
            if error.kind != "seam_already_installed" {
                return Err(error);
            }
        }
    }
    Ok(())
}

fn run_unit_journey(
    store: &std::path::Path, repo: &std::path::Path, unit: &str, brief: &orch::Brief,
    binding: &dyn Fn() -> base::Res<base::verify::ProofBinding>,
) -> base::Res<serde_json::Value> {
    let (home, owner) = orch::store::storage_context(store)?;
    let ledger = storage::Ledger::open(&home)?;
    let lease = |path: &std::path::Path| {
        storage::ensure_dir(&home, path, storage::Class::Evidence, &owner)?;
        ledger.lease(path)
    };
    let execution = verify_harness::Execution {
        lease: &lease,
        timeout: std::time::Duration::from_secs(setup::default_timeout()),
        clock: &std::time::Instant::now,
        control: &(),
    };
    verify_harness::run(store, repo,
        Some(verify_harness::UnitProof { unit, binding, surface: brief.surface }),
        brief.verify_feature.as_deref(), &execution)
}

fn install_cli_schedule_ports() {
    install_arena_records().expect("install the arena record reader");
    orch::parse::install_generation_offer(verify_harness::generation_module);
    orch::proof::install_journey(orch::proof::JourneyPorts {
        run: run_unit_journey,
        proof: verify_harness::unit_proof,
        smoke: verify_harness::smoke_ok_for,
    });
    orch::dag::install_ports(orch::dag::SchedulePorts {
        pause: engine::interjections::paused,
        checkpoint_required: |store, map| {
            playbook::checkpoint_state(store, "goal.json", (map, None))
                .map(|state| state == playbook::Checkpoint::Required)
        },
    });
}

fn install_cli_review_store() -> Res<()> {
    review_stats::install_store_source(Box::new(OrchReviewStoreSource))
}

fn cli_narrator_prose_passes(text: &str, digest: &str) -> bool {
    crate::prose::against_digest(text, digest).is_empty()
}

fn install_cli_candidate_lint() {
    orch::brief_gate::install_candidate_lint(|repo, base, head, layers, paths| {
        Ok(crate::slop::lint_candidate(repo, base, head, layers, paths)?
            .into_iter()
            .map(|v| {
                let worker_text = v.for_worker();
                let mut row = serde_json::json!({
                    "kind": "slop",
                    "path": v.file,
                    "line": v.line,
                    "rule": v.rule_id,
                    "rule_id": v.rule_id,
                    "location": format!("{}:{}", v.file, v.line),
                    "why": v.why,
                    "how": v.how,
                    "message": worker_text,
                    "for_worker": worker_text,
                });
                if v.kind == crate::slop::ViolationKind::Comment {
                    row["lane"] = serde_json::json!(crate::engine::lanes::Lane::CommentSicko.role());
                }
                row
            })
            .collect())
    });
}

fn install_cli_owner_lint() {
    crate::session::run::install_owner_lint(|text| {
        crate::prose::lint(text, crate::prose::Profile::Owner)
            .into_iter()
            .map(|hit| (hit.rule, hit.line, hit.excerpt))
            .collect()
    });
}

fn install_cli_laya_receipt_reader() {
    laya::install_receipt_reader(|path| storage::archive::read(path));
}

fn cli_setup_command(store: &Path, args: &[String]) -> Res<serde_json::Value> {
    let invalid = |message| Failure::new("invalid_argument", message);
    let ids = args.get(2..).unwrap_or_default();
    let statuses = match args.get(1).map(String::as_str) {
        Some("start" | "prove") => {
            let i = args
                .iter()
                .position(|arg| arg == "--repo")
                .ok_or_else(|| invalid("missing --repo"))?;
            let repo = args
                .get(i + 1)
                .filter(|arg| !arg.starts_with("--"))
                .ok_or_else(|| invalid("--repo requires a value"))?;
            return setup::start_or_prove(store, Path::new(repo), args[1] == "prove");
        }
        Some("status") => setup::status(store)?,
        Some("keep") if !ids.is_empty() => setup::keep(store, ids)?,
        Some("cancel") => {
            setup::cancel(store, (!ids.is_empty()).then_some(ids), "cancelled by core")?
        }
        _ => return Err(invalid("expected setup start, status, keep or cancel")),
    };
    Ok(serde_json::to_value(statuses).expect("setup statuses serialize"))
}

fn cli_lint(args: &[String]) -> Option<i32> {
    if args.iter().any(|arg| arg == "--prose") {
        Some(crate::prose::command(args))
    } else if args.iter().any(|arg| arg == "--code") {
        Some(crate::slop::command(args))
    } else {
        None
    }
}

struct OrchReviewStoreSource;

fn complete_records(read: std::io::Result<Vec<u8>>) -> Res<Vec<u8>> {
    let mut bytes = match read {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    let end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    bytes.truncate(end);
    Ok(bytes)
}

fn table_lines<'a>(
    bytes: &'a [u8],
    header: &str,
    header_error: &str,
) -> Res<impl Iterator<Item = &'a str>> {
    let mut lines = std::str::from_utf8(bytes)
        .map_err(|e| Failure::new("io", e.to_string()))?
        .lines();
    if lines.next().is_some_and(|line| line != header) {
        return Err(Failure::new("invalid_argument", header_error));
    }
    Ok(lines.filter(|line| !line.is_empty()))
}

fn review_units(store: &Path) -> Res<Vec<(String, String, PathBuf)>> {
    let mut bytes = complete_records(fs::read(store.join("units.tsv")))?;
    bytes.retain(|&b| b != b'\r');
    let lines = table_lines(
        &bytes,
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief",
        "units.tsv has an invalid header",
    )?;
    lines
        .map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            let [id, _, state, _, _, _, brief] = fields.as_slice() else {
                return Err(Failure::new("invalid_argument", "units.tsv has a malformed row"));
            };
            Ok(((*id).into(), (*state).into(), PathBuf::from(brief)))
        })
        .collect()
}

fn fix_timestamps(store: &Path, unit: &str) -> Res<Vec<i64>> {
    crate::base::require_slug("unit", unit)?;
    let path = store.join("reports").join(format!("{unit}.evidence.tsv"));
    let bytes = complete_records(crate::storage::archive::read(&path))?;
    let lines = table_lines(
        &bytes,
        "kind\tcommand\texit_code\tcommit\tts",
        "invalid evidence header",
    )?;
    let mut timestamps = Vec::new();
    for line in lines {
        let fields: Vec<_> = line.split('\t').collect();
        let [kind, _, exit, _, ts] = fields.as_slice() else {
            return Err(Failure::new("invalid_argument", "malformed evidence row"));
        };
        exit.parse::<i32>()
            .map_err(|_| Failure::new("invalid_argument", "invalid evidence exit code"))?;
        if *kind == crate::orch::FIXES_KIND {
            timestamps.extend(crate::orch::receipts::parse_timestamp(ts));
        }
    }
    Ok(timestamps)
}

impl StoreSource for OrchReviewStoreSource {
    fn wish_stores(&self, root: &Path) -> Vec<PathBuf> {
        crate::orch::wish_stores(root)
    }

    fn load_first_pass(&self, store: &Path) -> Res<FirstPassInput> {
        if !store.is_dir() {
            return Ok(FirstPassInput {
                events: vec![],
                units: vec![],
                routing: HashMap::new(),
                self_check_fixes: HashSet::new(),
            });
        }
        let units: Vec<_> = review_units(store)?
            .into_iter()
            .map(|(id, state, _)| (id, state))
            .collect();
        let events = events::read_events(store, 0)?;
        let bytes = complete_records(fs::read(store.join("receipts/routing.jsonl")))?;
        let mut routing = HashMap::new();
        for line in bytes.split(|&b| b == b'\n').filter(|line| !line.is_empty()) {
            let r: crate::orch::receipts::RoutingReceipt = serde_json::from_slice(line).map_err(|e| {
                Failure::new("invalid_argument", format!("invalid routing receipt: {e}"))
            })?;
            routing.insert(
                r.unit,
                (
                    r.model_used.unwrap_or(r.model_assigned),
                    r.effort.unwrap_or_default(),
                    r.risk.unwrap_or_default(),
                ),
            );
        }
        let self_check_fixes = review_stats::self_check_fixes(store, &units, &events);
        Ok(FirstPassInput {
            events,
            units,
            routing,
            self_check_fixes,
        })
    }

    fn load_reviews(&self, store: &Path) -> Res<ReviewInput> {
        if !store.is_dir() {
            return Ok(ReviewInput {
                events: vec![],
                fixes: vec![],
            });
        }
        let events = events::read_events(store, 0)?;
        let mut fixes = Vec::new();
        if events.iter().any(|event| event.kind == "review_recorded") {
            for (unit, _, brief) in review_units(store)? {
                let timestamps_ms = fix_timestamps(store, &unit)?;
                let Some(brief) = fs::read_to_string(brief)
                    .ok()
                    .and_then(|s| crate::orch::parse_brief(&s).ok())
                else {
                    continue;
                };
                fixes.push(FixInput {
                    unit,
                    scope: brief.scope,
                    timestamps_ms,
                });
            }
        }
        Ok(ReviewInput { events, fixes })
    }
}

fn install_cli_engine_commands() {
    seams::install_reframe(engine::pstack_reframe::command).expect("install the reframe command");
}
