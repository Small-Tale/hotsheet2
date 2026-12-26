use super::*;
use clap::Parser;
use hotsheet_ticketing::checkouts::TicketSource;

#[path = "managed_completion_fixture.rs"]
mod fixture;

const TICKET: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

#[test]
fn hs2_ydf0p6_managed_cli_selects_the_exact_ticket_without_an_ambient_store() {
    // The full debug clap tree exceeds the default test thread stack (HS2-H0MF53).
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(check_exact_command)
        .unwrap()
        .join()
        .unwrap();
}

fn check_exact_command() {
    let qualified = format!("@project/git:{TICKET}");
    let cli = crate::Cli::try_parse_from([
        "hotsheet-cli",
        "managed-complete",
        "--ticket",
        &qualified,
        "--ticket-branch",
        "refs/heads/main",
        "--operation",
        TICKET,
        "--owner",
        TICKET,
        "--repository-id",
        "25",
        "--code-marker",
        "0123456789012345678901234567890123456789",
        "--run-id",
        "42",
        "--run-attempt",
        "1",
        "--worker",
        "synthetic-worker",
        "--claim-attempt",
        TICKET,
    ])
    .expect("parse the actual compiled command with recovery-only credentials");
    assert!(!cli.command.resolves_store_path());
    assert!(!cli.command.refreshes_worklists());
    assert!(!crate::writes_tickets(&cli.command));
    let crate::Cmd::ManagedComplete(args) = cli.command else {
        panic!("managed completion must route to the native operator");
    };
    assert_eq!(args.ticket.qualified(), qualified);
    assert!(args.github_connection.is_none());
    assert!(parse_ticket("git:HS2-NATIVE").is_err());
    assert!(parse_ticket(&qualified.to_ascii_lowercase()).is_err());
    assert!(parse_ticket(&format!("{qualified}:extra")).is_err());

    let cli = crate::Cli::try_parse_from([
        "hotsheet-cli",
        "managed-handover",
        "--ticket",
        &qualified,
        "--ticket-branch",
        "refs/heads/main",
        "--operation",
        TICKET,
        "--repository-id",
        "25",
        "finish",
        "--pending",
        "0123456789012345678901234567890123456789",
    ])
    .expect("parse the exact supervised handover route");
    assert!(!cli.command.resolves_store_path());
    assert!(!cli.command.refreshes_worklists());
    assert!(!crate::writes_tickets(&cli.command));
    let crate::Cmd::ManagedHandover(args) = cli.command else {
        panic!("managed handover must route to the native operator");
    };
    assert_eq!(args.ticket.qualified(), qualified);
    assert!(matches!(args.action, HandoverAction::Finish { .. }));

    // HS2-H1CBM8: the admission operator selects the exact ticket like the others.
    let cli = crate::Cli::try_parse_from([
        "hotsheet-cli",
        "managed-admission",
        "--ticket",
        &qualified,
        "--ticket-branch",
        "refs/heads/main",
        "--operation",
        TICKET,
        "admit",
        "--worker",
        "synthetic-worker",
        "--claim-attempt",
        TICKET,
    ])
    .expect("parse the exact admission route");
    assert!(!cli.command.resolves_store_path());
    assert!(!cli.command.refreshes_worklists());
    assert!(!crate::writes_tickets(&cli.command));
    let crate::Cmd::ManagedAdmission(args) = cli.command else {
        panic!("managed admission must route to the native operator");
    };
    assert_eq!(args.ticket.qualified(), qualified);
    assert!(matches!(args.action, AdmissionAction::Admit { .. }));
    let cli = crate::Cli::try_parse_from([
        "hotsheet-cli",
        "managed-complete",
        "--ticket",
        &qualified,
        "--ticket-branch",
        "refs/heads/main",
        "--operation",
        TICKET,
        "--owner",
        TICKET,
        "--repository-id",
        "25",
        "--code-marker",
        "0123456789012345678901234567890123456789",
        "--run-id",
        "42",
        "--run-attempt",
        "1",
        "--worker",
        "synthetic-worker",
        "--claim-attempt",
        TICKET,
        "--admitted",
    ])
    .expect("parse the admitted finalization");
    let crate::Cmd::ManagedComplete(args) = cli.command else {
        panic!("managed completion must route to the native operator");
    };
    assert!(args.admitted);
}

#[test]
fn hs2_12befv_adopt_first_requires_the_reviewed_ticket_origin_and_github_source() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let qualified = format!("@project/git:{TICKET}");
            let digest = "f".repeat(64);
            let mut invocation = vec![
                "hotsheet-cli", "managed-handover",
                "--ticket", &qualified,
                "--ticket-branch", "refs/heads/main",
                "--operation", TICKET,
                "--repository-id", "25",
                "adopt-first", "--github-connection", "synthetic-github",
            ];
            assert!(crate::Cli::try_parse_from(&invocation).is_err());
            invocation.extend(["--ticket-origin-fingerprint", &digest]);
            let command = crate::Cli::try_parse_from(invocation).unwrap().command;
            assert!(!command.resolves_store_path());
            assert!(!command.refreshes_worklists());
            assert!(!crate::writes_tickets(&command));
            let crate::Cmd::ManagedHandover(args) = command else {
                panic!("first adoption must route to the native operator");
            };
            assert!(matches!(
                args.action,
                HandoverAction::AdoptFirst { github_connection, ticket_origin_fingerprint }
                    if github_connection == "synthetic-github" && ticket_origin_fingerprint == digest
            ));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn hs2_ydf0p6_credential_selection_requires_the_reviewed_public_source_and_exact_repository() {
    let mut checkout: Checkout = serde_json::from_value(json!({
        "id": "project",
        "root": "synthetic-project",
        "alias": "project",
        "sources": []
    }))
    .unwrap();
    let mut connection: ProviderConnection = serde_json::from_value(json!({
        "id": "github-review",
        "provider": "github",
        "locator": "Example/Fixture",
        "settings": { "api_base": "https://api.github.com/" }
    }))
    .unwrap();
    let select = |checkout: &Checkout, connection: &ProviderConnection| {
        reviewed_source(
            checkout,
            std::slice::from_ref(connection),
            "github-review",
            "example/fixture",
        )
        .is_ok()
    };
    assert!(!select(&checkout, &connection));
    checkout.sources.push(TicketSource {
        connection_id: "github-review".into(),
        provider: "github".into(),
        locator: "example/fixture".into(),
    });
    assert!(select(&checkout, &connection));
    for api in [
        json!("http://api.github.com"),
        json!("https://enterprise.example.test/api/v3"),
        json!("https://api.github.com.example.test"),
        json!(null),
    ] {
        connection.settings = json!({ "api_base": api });
        assert!(!select(&checkout, &connection));
    }
    connection.settings = json!({});
    assert!(select(&checkout, &connection));
    connection.disabled = true;
    assert!(!select(&checkout, &connection));
    connection.disabled = false;
    connection.locator = "example/other".into();
    assert!(!select(&checkout, &connection));
    checkout.sources[0].locator = "example/other".into();
    connection.locator = "example/fixture".into();
    assert!(!select(&checkout, &connection));
}
