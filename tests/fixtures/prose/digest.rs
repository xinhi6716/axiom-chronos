use super::{against_digest, clean, expect};

#[test]
fn text_digest_checks_every_waiting_item_and_the_lead() {
    let digest = concat!(
        "not verified:\n  U-012  blocked\n",
        "waiting_on_owner: [{\"kind\":\"approval\",\"id\":\"approval-12\"},\"request-15\"]\n",
    );
    expect(
        against_digest("Approval approval-12 waits on you.", digest),
        "digest-wait-item",
    );
    expect(
        against_digest(
            "U-012 is blocked. Approval approval-12 and request-15 wait on you.",
            digest,
        ),
        "digest-wait-lead",
    );
    clean(against_digest(
        "Approval approval-12 and request-15 wait on you. U-012 is blocked.",
        digest,
    ));
}

#[test]
fn explicit_empty_text_waiting_list_requires_a_negative_lead() {
    let digest = "waiting_on_owner: []\n";
    expect(against_digest("The run ended.", digest), "digest-wait-lead");
    clean(against_digest("Nothing waits on you.", digest));
}

#[test]
fn digest_without_waiting_field_reports_unknown() {
    for digest in [
        "not verified:\n  U-012  blocked\n",
        r#"{"waiting":[]}"#,
    ] {
        expect(
            against_digest("Nothing waits on you.", digest),
            "digest-wait-unknown",
        );
    }
}

#[test]
fn malformed_waiting_field_reports_unknown() {
    for digest in [
        r#"{"waiting_on_owner":[{"kind":"approval"}]}"#,
        r#"{"waiting_on_owner":null}"#,
        "waiting_on_owner: [\n",
    ] {
        expect(
            against_digest("Nothing waits on you.", digest),
            "digest-wait-unknown",
        );
    }
}

#[test]
fn digest_integral_floats_allow_integer_spelling() {
    let digest = r#"{"waiting_on_owner":[],"tests":19.0,"delta":-2.0,"median":2.5}"#;
    clean(against_digest(
        "Nothing waits on you. The suite ran 19 tests. The delta was -2.",
        digest,
    ));
    clean(against_digest(
        "Nothing waits on you. The suite ran 19.0 tests. The median was 2.5.",
        digest,
    ));
    expect(
        against_digest("Nothing waits on you. The median was 2.", digest),
        "digest-number",
    );
}
