use super::*;

const SCENE_STEP_MS: u64 = 1500;

impl Todo {
    pub(super) fn apply_scene(&mut self, cx: &mut Context<Self>) {
        let Some(scene) = self.state.read(cx).scene.clone() else { return };
        for part in scene.split('+') {
            match part {
                "todo-sim" => {
                    let state = self.state.clone();
                    cx.spawn(async move |_, cx| {
                        loop {
                            cx.background_executor().timer(std::time::Duration::from_millis(SCENE_STEP_MS)).await;
                            let _ = state.update(cx, |s, cx| {
                                edit_run(s, |run| {
                                    if let Some(i) = run.units.iter().position(|u| u.state == UnitState::Running) {
                                        run.units[i].state = UnitState::Verified;
                                        if let Some(j) = (i + 1..run.units.len()).find(|&j| run.units[j].state == UnitState::Pending) {
                                            run.units[j].state = UnitState::Running;
                                        }
                                    }
                                });
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                }
                "todo-narrow" => self.forced_width = Some(260.0),
                "todo-filter-active" => self.filter = Filter::Active,
                "todo-filter-review" => self.filter = Filter::Review,
                "todo-filter-failed" => self.filter = Filter::Failed,
                "todo-planning" => self.state.update(cx, |state, _| edit_run(state, plan_scene)),
                "todo-goals-only" => self.state.update(cx, |state, _| edit_run(state, goals_only_scene)),
                "todo-unlinked" => self.state.update(cx, |state, _| edit_run(state, unlinked_scene)),
                "todo-big" => self.state.update(cx, |state, _| edit_run(state, big_scene)),
                "todo-finished" => self.state.update(cx, |state, _| state.current = Some(3)),
                "todo-select-unit" => self.state.update(cx, |state, _| {
                    state.selection = Selection::Unit(2);
                }),
                _ => {}
            }
        }
    }
}

fn edit_run(state: &mut AppState, edit: impl FnOnce(&mut Run)) {
    if let Some(run) = state.current.and_then(|i| state.runs.get_mut(i)) {
        edit(run);
    }
}

fn plan_scene(run: &mut Run) {
    run.goals.clear();
    run.modules.clear();
    run.units.clear();
    for (i, stage) in run.stages.iter_mut().enumerate() {
        stage.phase = if i == 0 { Phase::Running } else { Phase::Waiting };
        stage.note = (i == 0).then(|| "14 min".into());
    }
}

fn goals_only_scene(run: &mut Run) {
    run.modules.clear();
    run.units.clear();
    for goal in &mut run.goals {
        goal.modules.clear();
    }
    for (i, stage) in run.stages.iter_mut().enumerate() {
        stage.phase = match i {
            0 | 1 => Phase::Done,
            2 => Phase::Running,
            _ => Phase::Waiting,
        };
    }
}

fn unlinked_scene(run: &mut Run) {
    run.goals[2].modules = vec![99];
    run.goals[1].modules.clear();
    run.goals.push(GoalItem {
        id: "G6".into(),
        title: "A goal whose modules were never named by the plan, with a long title that needs wrapping across lines to read".into(),
        modules: vec![],
    });
    run.goals[3].modules.retain(|&m| m != 11);
    run.units[1].title = "Retry every transient failure at the shared I/O layer with exponential backoff, keeping the attempt count visible to the caller and never retrying a change that already landed".into();
}

fn big_scene(run: &mut Run) {
    let states = [
        UnitState::Verified,
        UnitState::Verified,
        UnitState::Verified,
        UnitState::Built,
        UnitState::Pending,
        UnitState::Failed,
        UnitState::Pending,
        UnitState::Verified,
        UnitState::Running,
        UnitState::Pending,
    ];
    let template = run.units[0].clone();
    run.goals.clear();
    run.modules.clear();
    run.units.clear();
    for m in 0..64 {
        let mut units = vec![];
        for u in 0..10 {
            let state = if m < 40 { UnitState::Verified } else { states[(m + u) % states.len()] };
            units.push(run.units.len());
            let mut unit = template.clone();
            unit.id = format!("u{m}_{u}").into();
            unit.title = format!("Implement step {u} of module {m} with its tests").into();
            unit.module = m;
            unit.state = state;
            unit.attempts = (m + u) as u32 % 3;
            run.units.push(unit);
        }
        run.modules.push(Module {
            id: format!("m{m}").into(),
            purpose: format!("Module {m}: a part of the plan").into(),
            depends: vec![],
            units,
            contract: None,
        });
        if m % 8 == 0 {
            run.goals.push(GoalItem {
                id: format!("G{}", m / 8 + 1).into(),
                title: format!("Deliver the {}th slice of the plan", m / 8 + 1).into(),
                modules: vec![],
            });
        }
        let last = run.goals.len() - 1;
        run.goals[last].modules.push(m);
    }
}
