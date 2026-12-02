use super::*;

#[test]
fn brief_settings_choose_model_and_effort() {
    let temp = common::temp();
    let home = temp.path();
    let (repo, store) = fixture(
        home,
        &[
            (
                "cheap",
                "GOAL build\nEFFORT low\nTIER luna\nSCOPE src/mod.py\nVERIFY echo ok\nCONTEXT\nEFFORT stays pasted\n",
            ),
            (
                "modest",
                "GOAL build\nSCOPE src/mod.py\nVERIFY echo ok\nTIER terra\nEFFORT medium\n",
            ),
        ],
    );
    let log = home.join("codex.log");
    let b = logged_bridge(home, &log);
    let cheap = invoke(
        &b,
        json!({"project":"demo","unit":"cheap","cwd":repo,"role":"terra"}),
    );
    assert_eq!(cheap["error"]["kind"], "model_floor", "{cheap}");
    assert!(orch::evidence(&store, "cheap").unwrap().is_empty());
    let modest = invoke(
        &b,
        json!({"project":"demo","unit":"modest","cwd":repo,"role":"terra"}),
    );
    assert_eq!(modest["state"], "built", "{modest}");
    assert_eq!(modest["model"], "gpt-6.10-terra", "{modest}");
    let threads = logged(&log, "thread/start");
    let turns = logged(&log, "turn/start");
    assert_eq!((threads.len(), turns.len()), (1, 1));
    assert_eq!(threads[0]["model"], "gpt-6.10-terra");
    assert_eq!(turns[0]["effort"], "medium");
    assert_eq!(turns[0]["input"][0]["text"], PLAIN);
}

#[test]
fn brief_risk_selects_model_and_effort() {
    let temp = common::temp();
    let home = temp.path();
    let (repo, _) = fixture(home, &[("plain", PLAIN)]);
    let log = home.join("codex.log");
    let b = logged_bridge(home, &log);
    let r = invoke(
        &b,
        json!({"project":"demo","unit":"plain","cwd":repo,"role":"terra"}),
    );
    assert_eq!(r["state"], "built", "{r}");
    assert_eq!(r["model"], "gpt-6.2-sol", "{r}");
    assert_eq!(logged(&log, "thread/start")[0]["model"], "gpt-6.2-sol");
    let turn = &logged(&log, "turn/start")[0];
    assert_eq!(turn["effort"], "high", "{turn}");
    assert_eq!(turn["input"][0]["text"], PLAIN);
}

#[test]
fn unit_mode_refuses_an_effort_argument() {
    let temp = common::temp();
    let home = temp.path();
    let (repo, _) = fixture(home, &[("plain", PLAIN)]);
    let log = home.join("codex.log");
    let b = logged_bridge(home, &log);
    let mut args = json!({"project":"demo","unit":"plain","cwd":repo,"role":"terra"});
    args["effort"] = json!("low");
    let refused = invoke(&b, args.clone());
    assert_eq!(refused["error"]["kind"], "invalid_argument", "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("EFFORT"),
        "{refused}"
    );
    assert!(logged(&log, "turn/start").is_empty());
    args.as_object_mut().unwrap().remove("effort");
    let accepted = invoke(&b, args);
    assert_eq!(accepted["state"], "built", "{accepted}");
}

#[test]
fn bad_brief_settings_are_refused_before_any_turn() {
    let temp = common::temp();
    let home = temp.path();
    let (repo, store) = fixture(
        home,
        &[
            (
                "badeffort",
                "GOAL build\nEFFORT ultra\nSCOPE src/mod.py\nVERIFY echo ok\n",
            ),
            (
                "badtier",
                "GOAL build\nTIER gpt-6-sol\nSCOPE src/mod.py\nVERIFY echo ok\n",
            ),
            (
                "xhigh",
                "GOAL build\nTIER terra\nEFFORT xhigh\nSCOPE src/mod.py\nVERIFY echo ok\n",
            ),
            (
                "max",
                "GOAL build\nTIER terra\nEFFORT max\nSCOPE src/mod.py\nVERIFY echo ok\n",
            ),
            (
                "sol",
                "GOAL build\nTIER sol\nEFFORT high\nSCOPE src/mod.py\nVERIFY echo ok\n",
            ),
            (
                "astra",
                "GOAL build\nTIER astra\nEFFORT xhigh\nSCOPE src/mod.py\nVERIFY echo ok\n",
            ),
        ],
    );
    let log = home.join("codex.log");
    let b = logged_bridge(home, &log);
    for (unit, field, value, allowed) in [
        ("badeffort", "EFFORT", "ultra", "low, medium, high, xhigh, max"),
        ("badtier", "TIER", "gpt-6-sol", "terra, sol, astra"),
    ] {
        let r = invoke(
            &b,
            json!({"project":"demo","unit":unit,"cwd":repo,"role":"terra"}),
        );
        assert_eq!(r["error"]["kind"], "invalid_argument", "{r}");
        let brief = store.join(format!("{unit}.brief"));
        assert_eq!(
            r["error"]["message"],
            format!(
                "brief {} has invalid {field} \"{value}\": give it once, as one of {allowed}",
                brief.display()
            ),
            "{r}"
        );
        assert!(orch::evidence(&store, unit).unwrap().is_empty(), "{r}");
    }
    assert!(logged(&log, "turn/start").is_empty());
    assert_eq!(claim_count(&store), 0);
    for (index, (unit, model, effort)) in [
        ("xhigh", "gpt-6.10-terra", Some("xhigh")),
        ("max", "gpt-6.10-terra", Some("max")),
        ("sol", "gpt-6.2-sol", Some("high")),
        ("astra", "gpt-6.2-astra", Some("xhigh")),
    ]
    .into_iter()
    .enumerate()
    {
        let r = invoke(
            &b,
            json!({"project":"demo","unit":unit,"cwd":repo,"role":"terra"}),
        );
        assert_eq!(r["state"], "built", "{r}");
        assert_eq!(r["model"], model, "{r}");
        let turns = logged(&log, "turn/start");
        assert_eq!(turns.len(), index + 1, "{r}");
        assert_eq!(turns[index]["effort"].as_str(), effort);
        assert_eq!(logged(&log, "thread/start")[index]["model"], model);
    }
}

#[test]
fn luna_tier_is_refused_for_each_role_and_model() {
    let temp = common::temp();
    let home = temp.path();
    let (repo, store) = fixture(
        home,
        &[(
            "cheap",
            "GOAL build\nTIER luna\nSCOPE src/mod.py\nVERIFY echo ok\n",
        )],
    );
    orch::record_full(&store, &repo, Some("exit 1")).unwrap();
    let log = home.join("codex.log");
    let b = logged_bridge(home, &log);
    let call_with = |choice: Value| {
        let mut args = json!({"project":"demo","unit":"cheap","cwd":repo});
        args.as_object_mut()
            .unwrap()
            .extend(choice.as_object().unwrap().clone());
        invoke(&b, args)
    };
    for choice in [
        json!({"role":"sol"}),
        json!({"role":"sol","model":"gpt-6-sol"}),
        json!({"role":"terra","model":"gpt-6-terra"}),
    ] {
        let r = call_with(choice);
        assert_eq!(r["error"]["kind"], "model_floor", "{r}");
        assert_eq!(claim_count(&store), 0, "{r}");
    }
    assert!(logged(&log, "turn/start").is_empty());
    let accepted = call_with(json!({"role":"terra"}));
    assert_eq!(accepted["error"]["kind"], "model_floor", "{accepted}");
}

#[test]
fn tier_the_account_does_not_list_fails_without_fallback() {
    let temp = common::temp();
    let (repo, store) = fixture(
        temp.path(),
        &[(
            "cheap",
            "GOAL build\nTIER sol\nEFFORT high\nSCOPE src/mod.py\nVERIFY echo ok\n",
        )],
    );
    let log = temp.path().join("codex.log");
    let wrapper = temp.path().join("no_sol.py");
    fs::write(&wrapper, "import os,runpy,sys\nos.environ['FAKE_CODEX_LOG']=sys.argv[1]\nos.environ['FAKE_CODEX_MODELS']='gpt-6.2-astra,gpt-6.10-terra'\nsys.argv=sys.argv[2:]\nrunpy.run_path(sys.argv[0],run_name='__main__')\n").unwrap();
    let b = Bridge::new(Config {
        data_home: Some(temp.path().into()),
        codex: Ok(vec![
            common::python(),
            wrapper.to_string_lossy().into_owned(),
            log.to_string_lossy().into_owned(),
            common::repo_root()
                .join("tests/fakes/fake_codex.py")
                .to_string_lossy()
                .into_owned(),
        ]),
        wsl: None,
        on_windows: false,
    });
    let r = invoke(
        &b,
        json!({"project":"demo","unit":"cheap","cwd":repo,"role":"terra"}),
    );
    assert_eq!(r["error"]["kind"], "model_not_found", "{r}");
    assert!(!logged(&log, "model/list").is_empty(), "{r}");
    assert!(logged(&log, "thread/start").is_empty(), "{r}");
    assert!(orch::evidence(&store, "cheap").unwrap().is_empty(), "{r}");
    assert_eq!(claim_count(&store), 0, "{r}");
}
