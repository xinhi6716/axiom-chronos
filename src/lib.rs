pub mod app;
pub mod base;
pub mod board;
pub mod bridge;
pub mod cli;
pub mod codegraph;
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
pub mod setup;
pub mod storage;
pub mod usage;
pub mod workshop;
pub mod playbook;
pub mod prose;
pub mod verify_harness;
pub mod slop;
pub mod sandbox;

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

fn install_cli_engine_commands() {
    seams::install_reframe(engine::pstack_reframe::command).expect("install the reframe command");
}
