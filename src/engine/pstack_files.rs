pub const FILES: &[(&str, &str)] = &[
    (
        "pstack/automations/benny/FOR_AGENTS.md",
        include_str!("../../engine/pstack/automations/benny/FOR_AGENTS.md"),
    ),
    (
        "pstack/automations/benny/templates/reproduce-automation-prompt.md",
        include_str!("../../engine/pstack/automations/benny/templates/reproduce-automation-prompt.md"),
    ),
    (
        "pstack/automations/benny/templates/triage-automation-prompt.md",
        include_str!("../../engine/pstack/automations/benny/templates/triage-automation-prompt.md"),
    ),
    ("pstack/docs/guide/01-setup.md", include_str!("../../engine/pstack/docs/guide/01-setup.md")),
    (
        "pstack/docs/guide/02-poteto-mode.md",
        include_str!("../../engine/pstack/docs/guide/02-poteto-mode.md"),
    ),
    (
        "pstack/docs/guide/03-understand.md",
        include_str!("../../engine/pstack/docs/guide/03-understand.md"),
    ),
    ("pstack/docs/guide/04-design.md", include_str!("../../engine/pstack/docs/guide/04-design.md")),
    (
        "pstack/docs/guide/05-build-and-clean.md",
        include_str!("../../engine/pstack/docs/guide/05-build-and-clean.md"),
    ),
    (
        "pstack/docs/guide/06-verify-and-ship.md",
        include_str!("../../engine/pstack/docs/guide/06-verify-and-ship.md"),
    ),
    (
        "pstack/docs/guide/07-overnight.md",
        include_str!("../../engine/pstack/docs/guide/07-overnight.md"),
    ),
    (
        "pstack/docs/guide/08-principles.md",
        include_str!("../../engine/pstack/docs/guide/08-principles.md"),
    ),
    (
        "pstack/docs/guide/09-make-it-yours.md",
        include_str!("../../engine/pstack/docs/guide/09-make-it-yours.md"),
    ),
    (
        "pstack/docs/guide/10-recipes-and-pitfalls.md",
        include_str!("../../engine/pstack/docs/guide/10-recipes-and-pitfalls.md"),
    ),
    ("pstack/docs/guide/README.md", include_str!("../../engine/pstack/docs/guide/README.md")),
    (
        "pstack/docs/harness/claude-code.md",
        include_str!("../../engine/pstack/docs/harness/claude-code.md"),
    ),
    ("pstack/NOTICE", include_str!("../../engine/pstack/NOTICE")),
    (
        "pstack/playbooks/authoring-a-skill.md",
        include_str!("../../engine/pstack/playbooks/authoring-a-skill.md"),
    ),
    (
        "pstack/playbooks/autonomous-run.md",
        include_str!("../../engine/pstack/playbooks/autonomous-run.md"),
    ),
    (
        "pstack/playbooks/autopilot-full.md",
        include_str!("../../engine/pstack/playbooks/autopilot-full.md"),
    ),
    (
        "pstack/playbooks/autopilot-stack.md",
        include_str!("../../engine/pstack/playbooks/autopilot-stack.md"),
    ),
    ("pstack/playbooks/babysit.md", include_str!("../../engine/pstack/playbooks/babysit.md")),
    ("pstack/playbooks/bug-fix.md", include_str!("../../engine/pstack/playbooks/bug-fix.md")),
    ("pstack/playbooks/eval.md", include_str!("../../engine/pstack/playbooks/eval.md")),
    ("pstack/playbooks/feature.md", include_str!("../../engine/pstack/playbooks/feature.md")),
    ("pstack/playbooks/hillclimb.md", include_str!("../../engine/pstack/playbooks/hillclimb.md")),
    (
        "pstack/playbooks/investigation.md",
        include_str!("../../engine/pstack/playbooks/investigation.md"),
    ),
    (
        "pstack/playbooks/multi-phase-plan.md",
        include_str!("../../engine/pstack/playbooks/multi-phase-plan.md"),
    ),
    (
        "pstack/playbooks/opening-a-pr.md",
        include_str!("../../engine/pstack/playbooks/opening-a-pr.md"),
    ),
    (
        "pstack/playbooks/orchestrate.md",
        include_str!("../../engine/pstack/playbooks/orchestrate.md"),
    ),
    (
        "pstack/playbooks/pause-safely.md",
        include_str!("../../engine/pstack/playbooks/pause-safely.md"),
    ),
    ("pstack/playbooks/perf-issue.md", include_str!("../../engine/pstack/playbooks/perf-issue.md")),
    ("pstack/playbooks/prototype.md", include_str!("../../engine/pstack/playbooks/prototype.md")),
    (
        "pstack/playbooks/refactoring.md",
        include_str!("../../engine/pstack/playbooks/refactoring.md"),
    ),
    (
        "pstack/playbooks/runtime-forensics.md",
        include_str!("../../engine/pstack/playbooks/runtime-forensics.md"),
    ),
    (
        "pstack/playbooks/session-pickup.md",
        include_str!("../../engine/pstack/playbooks/session-pickup.md"),
    ),
    ("pstack/playbooks/shipping.md", include_str!("../../engine/pstack/playbooks/shipping.md")),
    (
        "pstack/playbooks/trace-forensics.md",
        include_str!("../../engine/pstack/playbooks/trace-forensics.md"),
    ),
    (
        "pstack/playbooks/visual-parity.md",
        include_str!("../../engine/pstack/playbooks/visual-parity.md"),
    ),
    (
        "pstack/playbooks/worktree-cleanup.md",
        include_str!("../../engine/pstack/playbooks/worktree-cleanup.md"),
    ),
    (
        "pstack/principles/attack-the-premise.md",
        include_str!("../../engine/pstack/principles/attack-the-premise.md"),
    ),
    (
        "pstack/principles/boundary-discipline.md",
        include_str!("../../engine/pstack/principles/boundary-discipline.md"),
    ),
    (
        "pstack/principles/build-the-lever.md",
        include_str!("../../engine/pstack/principles/build-the-lever.md"),
    ),
    (
        "pstack/principles/encode-lessons-in-structure.md",
        include_str!("../../engine/pstack/principles/encode-lessons-in-structure.md"),
    ),
    (
        "pstack/principles/exhaust-the-design-space.md",
        include_str!("../../engine/pstack/principles/exhaust-the-design-space.md"),
    ),
    (
        "pstack/principles/experience-first.md",
        include_str!("../../engine/pstack/principles/experience-first.md"),
    ),
    (
        "pstack/principles/explain-the-number.md",
        include_str!("../../engine/pstack/principles/explain-the-number.md"),
    ),
    (
        "pstack/principles/fix-root-causes.md",
        include_str!("../../engine/pstack/principles/fix-root-causes.md"),
    ),
    (
        "pstack/principles/foundational-thinking.md",
        include_str!("../../engine/pstack/principles/foundational-thinking.md"),
    ),
    (
        "pstack/principles/guard-the-context-window.md",
        include_str!("../../engine/pstack/principles/guard-the-context-window.md"),
    ),
    (
        "pstack/principles/laziness-protocol.md",
        include_str!("../../engine/pstack/principles/laziness-protocol.md"),
    ),
    (
        "pstack/principles/make-operations-idempotent.md",
        include_str!("../../engine/pstack/principles/make-operations-idempotent.md"),
    ),
    (
        "pstack/principles/migrate-callers-then-delete-legacy-apis.md",
        include_str!("../../engine/pstack/principles/migrate-callers-then-delete-legacy-apis.md"),
    ),
    (
        "pstack/principles/minimize-reader-load.md",
        include_str!("../../engine/pstack/principles/minimize-reader-load.md"),
    ),
    (
        "pstack/principles/model-the-domain.md",
        include_str!("../../engine/pstack/principles/model-the-domain.md"),
    ),
    (
        "pstack/principles/never-block-on-the-human.md",
        include_str!("../../engine/pstack/principles/never-block-on-the-human.md"),
    ),
    (
        "pstack/principles/outcome-oriented-execution.md",
        include_str!("../../engine/pstack/principles/outcome-oriented-execution.md"),
    ),
    (
        "pstack/principles/prove-it-works.md",
        include_str!("../../engine/pstack/principles/prove-it-works.md"),
    ),
    (
        "pstack/principles/redesign-from-first-principles.md",
        include_str!("../../engine/pstack/principles/redesign-from-first-principles.md"),
    ),
    (
        "pstack/principles/separate-before-serializing-shared-state.md",
        include_str!("../../engine/pstack/principles/separate-before-serializing-shared-state.md"),
    ),
    (
        "pstack/principles/sequence-verifiable-units.md",
        include_str!("../../engine/pstack/principles/sequence-verifiable-units.md"),
    ),
    (
        "pstack/principles/subtract-before-you-add.md",
        include_str!("../../engine/pstack/principles/subtract-before-you-add.md"),
    ),
    (
        "pstack/principles/test-behavior-not-implementation.md",
        include_str!("../../engine/pstack/principles/test-behavior-not-implementation.md"),
    ),
    (
        "pstack/principles/type-system-discipline.md",
        include_str!("../../engine/pstack/principles/type-system-discipline.md"),
    ),
    ("pstack/README.md", include_str!("../../engine/pstack/README.md")),
    ("pstack/roles/adversary.md", include_str!("../../engine/pstack/roles/adversary.md")),
    (
        "pstack/roles/architect-runner.md",
        include_str!("../../engine/pstack/roles/architect-runner.md"),
    ),
    ("pstack/roles/comment-sicko.md", include_str!("../../engine/pstack/roles/comment-sicko.md")),
    ("pstack/roles/coordinator.md", include_str!("../../engine/pstack/roles/coordinator.md")),
    ("pstack/roles/gardener.md", include_str!("../../engine/pstack/roles/gardener.md")),
    ("pstack/roles/judge.md", include_str!("../../engine/pstack/roles/judge.md")),
    ("pstack/roles/poteto-agent.md", include_str!("../../engine/pstack/roles/poteto-agent.md")),
    (
        "pstack/roles/reflect-divergent.md",
        include_str!("../../engine/pstack/roles/reflect-divergent.md"),
    ),
    (
        "pstack/roles/reflect-judgment.md",
        include_str!("../../engine/pstack/roles/reflect-judgment.md"),
    ),
    (
        "pstack/roles/reflect-synthesizer.md",
        include_str!("../../engine/pstack/roles/reflect-synthesizer.md"),
    ),
    (
        "pstack/roles/reflect-tooling.md",
        include_str!("../../engine/pstack/roles/reflect-tooling.md"),
    ),
    ("pstack/roles/verifier.md", include_str!("../../engine/pstack/roles/verifier.md")),
    (
        "pstack/skills/architect/references/design-red-flags.md",
        include_str!("../../engine/pstack/skills/architect/references/design-red-flags.md"),
    ),
    (
        "pstack/skills/architect/references/rationale-template.md",
        include_str!("../../engine/pstack/skills/architect/references/rationale-template.md"),
    ),
    (
        "pstack/skills/architect/references/runner-prompt.md",
        include_str!("../../engine/pstack/skills/architect/references/runner-prompt.md"),
    ),
    (
        "pstack/skills/architect/SKILL.md",
        include_str!("../../engine/pstack/skills/architect/SKILL.md"),
    ),
    ("pstack/skills/arena/SKILL.md", include_str!("../../engine/pstack/skills/arena/SKILL.md")),
    (
        "pstack/skills/automate-me/SKILL.md",
        include_str!("../../engine/pstack/skills/automate-me/SKILL.md"),
    ),
    (
        "pstack/skills/benchmark-checklist/SKILL.md",
        include_str!("../../engine/pstack/skills/benchmark-checklist/SKILL.md"),
    ),
    (
        "pstack/skills/blast-radius/SKILL.md",
        include_str!("../../engine/pstack/skills/blast-radius/SKILL.md"),
    ),
    ("pstack/skills/bro/SKILL.md", include_str!("../../engine/pstack/skills/bro/SKILL.md")),
    ("pstack/skills/correct/SKILL.md", include_str!("../../engine/pstack/skills/correct/SKILL.md")),
    (
        "pstack/skills/create-formal-verification-skill/SKILL.md",
        include_str!("../../engine/pstack/skills/create-formal-verification-skill/SKILL.md"),
    ),
    (
        "pstack/skills/create-verification-skill/references/feature-map-example/create-note.md",
        include_str!("../../engine/pstack/skills/create-verification-skill/references/feature-map-example/create-note.md"),
    ),
    (
        "pstack/skills/create-verification-skill/references/feature-map-example/README.md",
        include_str!("../../engine/pstack/skills/create-verification-skill/references/feature-map-example/README.md"),
    ),
    (
        "pstack/skills/create-verification-skill/references/feature-map-example/search.md",
        include_str!("../../engine/pstack/skills/create-verification-skill/references/feature-map-example/search.md"),
    ),
    (
        "pstack/skills/create-verification-skill/SKILL.md",
        include_str!("../../engine/pstack/skills/create-verification-skill/SKILL.md"),
    ),
    (
        "pstack/skills/figure-it-out/SKILL.md",
        include_str!("../../engine/pstack/skills/figure-it-out/SKILL.md"),
    ),
    ("pstack/skills/how/SKILL.md", include_str!("../../engine/pstack/skills/how/SKILL.md")),
    (
        "pstack/skills/in-your-own-words/SKILL.md",
        include_str!("../../engine/pstack/skills/in-your-own-words/SKILL.md"),
    ),
    (
        "pstack/skills/interrogate/SKILL.md",
        include_str!("../../engine/pstack/skills/interrogate/SKILL.md"),
    ),
    ("pstack/skills/ketchup/SKILL.md", include_str!("../../engine/pstack/skills/ketchup/SKILL.md")),
    (
        "pstack/skills/maintain-formal-verification-skill/SKILL.md",
        include_str!("../../engine/pstack/skills/maintain-formal-verification-skill/SKILL.md"),
    ),
    (
        "pstack/skills/maintain-verification-skill/SKILL.md",
        include_str!("../../engine/pstack/skills/maintain-verification-skill/SKILL.md"),
    ),
    (
        "pstack/skills/no-comments/SKILL.md",
        include_str!("../../engine/pstack/skills/no-comments/SKILL.md"),
    ),
    (
        "pstack/skills/poteto-help/references/prompting.md",
        include_str!("../../engine/pstack/skills/poteto-help/references/prompting.md"),
    ),
    (
        "pstack/skills/poteto-help/references/recipes.md",
        include_str!("../../engine/pstack/skills/poteto-help/references/recipes.md"),
    ),
    (
        "pstack/skills/poteto-help/references/routes.tsv",
        include_str!("../../engine/pstack/skills/poteto-help/references/routes.tsv"),
    ),
    (
        "pstack/skills/poteto-help/SKILL.md",
        include_str!("../../engine/pstack/skills/poteto-help/SKILL.md"),
    ),
    (
        "pstack/skills/poteto-mode/references/bugbot-triage.md",
        include_str!("../../engine/pstack/skills/poteto-mode/references/bugbot-triage.md"),
    ),
    (
        "pstack/skills/poteto-mode/SKILL.md",
        include_str!("../../engine/pstack/skills/poteto-mode/SKILL.md"),
    ),
    ("pstack/skills/recall/SKILL.md", include_str!("../../engine/pstack/skills/recall/SKILL.md")),
    (
        "pstack/skills/reflect/references/divergent-reviewer.md",
        include_str!("../../engine/pstack/skills/reflect/references/divergent-reviewer.md"),
    ),
    (
        "pstack/skills/reflect/references/judgment-reviewer.md",
        include_str!("../../engine/pstack/skills/reflect/references/judgment-reviewer.md"),
    ),
    (
        "pstack/skills/reflect/references/synthesizer.md",
        include_str!("../../engine/pstack/skills/reflect/references/synthesizer.md"),
    ),
    (
        "pstack/skills/reflect/references/tooling-reviewer.md",
        include_str!("../../engine/pstack/skills/reflect/references/tooling-reviewer.md"),
    ),
    ("pstack/skills/reflect/SKILL.md", include_str!("../../engine/pstack/skills/reflect/SKILL.md")),
    ("pstack/skills/sharpen/SKILL.md", include_str!("../../engine/pstack/skills/sharpen/SKILL.md")),
    (
        "pstack/skills/show-me-your-work/references/decision-log-template.tsv",
        include_str!("../../engine/pstack/skills/show-me-your-work/references/decision-log-template.tsv"),
    ),
    (
        "pstack/skills/show-me-your-work/SKILL.md",
        include_str!("../../engine/pstack/skills/show-me-your-work/SKILL.md"),
    ),
    (
        "pstack/skills/statechart/SKILL.md",
        include_str!("../../engine/pstack/skills/statechart/SKILL.md"),
    ),
    ("pstack/skills/swarm/SKILL.md", include_str!("../../engine/pstack/skills/swarm/SKILL.md")),
    ("pstack/skills/tdd/SKILL.md", include_str!("../../engine/pstack/skills/tdd/SKILL.md")),
    ("pstack/skills/teach/SKILL.md", include_str!("../../engine/pstack/skills/teach/SKILL.md")),
    (
        "pstack/skills/technical-writing/SKILL.md",
        include_str!("../../engine/pstack/skills/technical-writing/SKILL.md"),
    ),
    (
        "pstack/skills/typescript-best-practices/references/patterns.md",
        include_str!("../../engine/pstack/skills/typescript-best-practices/references/patterns.md"),
    ),
    (
        "pstack/skills/typescript-best-practices/SKILL.md",
        include_str!("../../engine/pstack/skills/typescript-best-practices/SKILL.md"),
    ),
    ("pstack/skills/unslop/SKILL.md", include_str!("../../engine/pstack/skills/unslop/SKILL.md")),
    ("pstack/skills/why/SKILL.md", include_str!("../../engine/pstack/skills/why/SKILL.md")),
    ("pstack/sources.toml", include_str!("../../engine/pstack/sources.toml")),
    ("pstack-triggers.toml", include_str!("../../engine/pstack-triggers.toml")),
    ("playbooks.toml", include_str!("../../engine/playbooks.toml")),
    (
        "pstack-map/playbook-router.toml",
        include_str!("../../engine/pstack-map/playbook-router.toml"),
    ),
    ("pstack-map/prose-lint.toml", include_str!("../../engine/pstack-map/prose-lint.toml")),
    ("pstack-map/pstack-skills.toml", include_str!("../../engine/pstack-map/pstack-skills.toml")),
    ("pstack-map/watch.toml", include_str!("../../engine/pstack-map/watch.toml")),
];
