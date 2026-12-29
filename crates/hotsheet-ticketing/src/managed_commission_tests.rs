use super::*;

#[test]
fn hs2_k4nxf9_porcelain_reads_each_destination_status() {
    let stdout = "To ../r.git\n\
        !\tabc:refs/heads/main\t[remote rejected] (pre-receive hook declined)\n\
        *\tabc:refs/heads/main/hotsheet-commission-probe\t[new reference]\n\
        Done\n";
    let statuses = porcelain(stdout);
    assert_eq!(
        statuses.get("refs/heads/main").map(String::as_str),
        Some("![remote rejected] (pre-receive hook declined)")
    );
    assert_eq!(
        statuses
            .get("refs/heads/main/hotsheet-commission-probe")
            .map(String::as_str),
        Some("*[new reference]")
    );
    assert_eq!(statuses.len(), 2);
}

#[test]
fn hs2_k4nxf9_only_a_receiver_policy_refusal_verifies_protection() {
    for (status, verified) in [
        ("![remote rejected] (pre-receive hook declined)", true),
        (
            "![remote rejected] (push declined due to repository rule violations)",
            true,
        ),
        ("![remote rejected] (deny updating a hidden ref)", true),
        ("![remote rejected] (atomic transaction failed)", false),
        ("![remote rejected] (atomic push failure)", false),
        ("![remote rejected] (failed to update ref)", false),
        (
            "![remote rejected] (cannot lock ref 'refs/heads/main')",
            false,
        ),
        ("![remote rejected] (non-fast-forward)", false),
        ("![remote rejected] ()", false),
        ("![rejected] (stale info)", false),
        ("![remote failure] (remote failed to report status)", false),
        ("*[new reference]", false),
        (" [up to date]", false),
    ] {
        assert_eq!(policy_refusal(status).is_some(), verified, "{status}");
    }
}

#[test]
fn hs2_k4nxf9_next_steps_are_numbered_once_in_check_order() {
    let step = |id: &str, text: &str| failed(Side::Code, id, "detail", text.to_owned());
    let checks = [
        step("a", "First."),
        passed(Side::Code, "b", "fine"),
        step("c", "Second."),
        step("d", "First."),
    ];
    assert_eq!(next_steps(&checks), ["1. First.", "2. Second."]);
}

#[test]
fn hs2_k4nxf9_family_steps_name_the_whole_family() {
    let family = format!("refs/hotsheet/claims/{PROBE_CONFLICT}");
    assert!(protection_step(Side::Ticket, &family).contains("refs/hotsheet/claims/*"));
    assert!(protection_step(Side::Code, "refs/heads/main").contains("refs/heads/main;"));
}

#[test]
fn hs2_k4nxf9_an_accepted_probe_fails_with_its_exact_restore_step() {
    let conflict = format!("refs/heads/main/{PROBE_CONFLICT}");
    let accepted =
        format!("To r\n \tp:refs/heads/main\tabc..p\n*\tp:{conflict}\t[new reference]\nDone\n");
    let check = classify_probe(Side::Code, "refs/heads/main", Some("abc"), &accepted);
    assert_eq!(check.status, CheckStatus::Failed);
    assert_eq!(
        check.detail,
        format!("the receiver accepted an unmanaged probe of refs/heads/main and {conflict}")
    );
    let step = check.next_step.unwrap();
    assert!(
        step.contains("restore refs/heads/main to abc and delete"),
        "{step}"
    );

    let created = format!("*\tp:{TICKET_OWNER_REF}\t[new reference]\n");
    let check = classify_probe(Side::Ticket, TICKET_OWNER_REF, None, &created);
    assert!(
        check
            .next_step
            .unwrap()
            .contains(&format!("delete {TICKET_OWNER_REF} and delete"))
    );
}

#[test]
fn hs2_k4nxf9_a_missing_report_is_unverified_not_protected() {
    for stdout in ["", "fatal: could not read from remote repository\n"] {
        let check = classify_probe(Side::Code, "refs/heads/main", None, stdout);
        assert_eq!(check.status, CheckStatus::Unverified);
    }
    let refused = "!\tp:refs/heads/main\t[remote rejected] (protected branch hook declined)\n";
    let check = classify_probe(Side::Code, "refs/heads/main", None, refused);
    assert_eq!(check.status, CheckStatus::Passed);
    assert_eq!(
        check.detail,
        "the receiver refused an unmanaged update (protected branch hook declined)"
    );
}

#[cfg(unix)]
#[path = "managed_commission_receiver_tests.rs"]
mod receivers;
