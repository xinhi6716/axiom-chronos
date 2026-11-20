use super::*;

fn fake_review() -> Fake {
    let mut fake = Fake::new("revise", json!([]));
    fake.reply.output = Some(
        serde_json::from_str(include_str!("../fixtures/paper/review/iclr.json")).unwrap(),
    );
    fake
}

fn run(c: &Case, fake: &Fake, venue: &str) -> Res<review::ReviewRecord> {
    review::review_with_venue(&c.cfg, fake, &mut c.budget(), &c.stop, Some(venue))
}

#[test]
fn iclr_fixture_review_records_scores_and_findings() {
    let c = Case::new();
    let fake = fake_review();
    let result = run(&c, &fake, "iclr");
    assert!(result.is_ok(), "valid ICLR review was rejected: {result:?}");
    let path = paper_dir(c.store()).join("review/review.json");
    let persisted: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let expected = fake.reply.output.as_ref().unwrap();
    assert_eq!(persisted["venue"], "iclr");
    assert_eq!(persisted["verdict"], expected["verdict"]);
    assert_eq!(persisted["scores"], expected["scores"]);
    assert_eq!(persisted["findings"], expected["findings"]);
    let calls = fake.calls.lock().unwrap();
    assert!(calls[0].prompt.contains("ICLR 2025"));
    assert!(calls[0].prompt.contains("Time study"));
    assert!(calls[0].prompt.contains("marginally below the acceptance threshold"));
    axiom::base::schema::validate(&calls[0].schema, expected).unwrap();
    c.assert_charge();
}

#[test]
fn iclr_rejects_out_of_range_and_off_scale_scores() {
    for (key, invalid) in [("soundness", 5), ("rating", 7), ("confidence", 0)] {
        let c = Case::new();
        let mut fake = fake_review();
        fake.reply.output.as_mut().unwrap()["scores"][key]["value"] = json!(invalid);
        let result = run(&c, &fake, "iclr");
        assert!(
            matches!(&result, Err(e) if e.kind == "malformed" && e.message.contains(key)),
            "ICLR score outside the scale must be malformed for {key}: {result:?}"
        );
        c.no_review();
        c.assert_charge();
    }
}

#[test]
fn iclr_rejects_scores_without_a_cited_finding() {
    for links in [None, Some(json!([])), Some(json!([99]))] {
        let c = Case::new();
        let mut fake = fake_review();
        let score = &mut fake.reply.output.as_mut().unwrap()["scores"]["contribution"];
        if let Some(links) = links {
            score["findings"] = links;
        } else {
            score.as_object_mut().unwrap().remove("findings");
        }
        let result = run(&c, &fake, "iclr");
        assert!(
            matches!(&result, Err(e) if e.kind == "malformed" && e.message.contains("contribution")),
            "ICLR contribution without a cited finding must be malformed: {result:?}"
        );
        c.no_review();
        c.assert_charge();
    }
    for location in ["other.txt: intro", "manuscript.json:  "] {
        let c = Case::new();
        let mut fake = fake_review();
        fake.reply.output.as_mut().unwrap()["findings"][0]["location"] = json!(location);
        let result = run(&c, &fake, "iclr");
        assert!(
            matches!(&result, Err(e) if e.kind == "malformed" && e.message.contains("location")),
            "ICLR score citation must name an input file and location: {result:?}"
        );
        c.no_review();
    }
}

#[test]
fn iclr_allows_unscored_review_when_evidence_is_insufficient() {
    let c = Case::new();
    let mut fake = fake_review();
    fake.reply.output.as_mut().unwrap().as_object_mut().unwrap().remove("scores");
    let result = run(&c, &fake, "iclr");
    assert!(result.is_ok(), "ICLR review may omit the optional scores: {result:?}");
    let persisted = serde_json::to_value(result.unwrap()).unwrap();
    assert_eq!(persisted["venue"], "iclr");
    assert!(persisted.get("scores").is_none());
}

#[test]
fn none_uses_the_legacy_record_and_request() {
    let c = Case::new();
    let legacy = Fake::new("revise", json!([]));
    let legacy_result = c.run_review(&legacy).unwrap();
    let none = Fake::new("revise", json!([]));
    let result = run(&c, &none, "none");
    assert!(result.is_ok(), "explicit none must run the legacy review: {result:?}");
    let stable_record = |record| {
        let mut value = serde_json::to_value(record).unwrap();
        value.as_object_mut().unwrap().remove("at");
        value
    };
    let unscored = stable_record(result.unwrap());
    assert_eq!(unscored, stable_record(legacy_result));
    assert!(unscored.get("scores").is_none());
    assert!(unscored.get("venue").is_none());
    let calls = none.calls.lock().unwrap();
    let original = legacy.calls.lock().unwrap();
    assert_eq!(calls[0].schema, original[0].schema);
    assert_eq!(calls[0].prompt, original[0].prompt);
    assert!(calls[0].schema["properties"].get("scores").is_none());
    assert!(!calls[0].prompt.contains("ICLR") && !calls[0].prompt.contains("score"));
}

#[test]
fn unknown_venue_is_rejected_before_calling_the_reviewer() {
    let c = Case::new();
    let fake = fake_review();
    let result = run(&c, &fake, "unsupported");
    assert!(
        matches!(&result, Err(e) if e.kind == "invalid_venue"),
        "unknown venue must be reported before review: {result:?}"
    );
    assert!(fake.calls.lock().unwrap().is_empty());
}
