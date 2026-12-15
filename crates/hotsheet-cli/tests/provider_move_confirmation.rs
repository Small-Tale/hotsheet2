//! Exercise the real CLI confirmation boundary without contacting any provider.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::Path;
use std::process::{Command, Output, Stdio};

use hotsheet_model::{CloseReason, Ticket};
use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::provider::{TicketRef, git_connection_id};

fn isolated(mut command: Command, home: &Path) -> Command {
    command
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", home.join("gitconfig"))
        .env("GIT_ALLOW_PROTOCOL", "file")
        .env("GIT_AUTHOR_NAME", "Synthetic fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Synthetic fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .current_dir(home)
        .stdin(Stdio::null());
    for name in ["PATH", "SystemRoot", "WINDIR"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
}

fn cli(home: &Path, store: &Path) -> Command {
    let mut command = isolated(Command::new(workspace_bin::path("hotsheet-cli")), home);
    command.arg("-C").arg(store).env(
        coverage_profile::ENV,
        coverage_profile::child_path(home.join("provider-move-%p-%m.profraw")),
    );
    command
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git(home: &Path, store: &Path, args: &[&str]) -> Vec<u8> {
    let output = isolated(hotsheet_ticketing::git::command(), home)
        .arg("-C")
        .arg(store)
        .args(args)
        .output()
        .unwrap();
    assert_success(&output);
    output.stdout
}

fn qualified(store: &FsStore, ticket: &Ticket) -> String {
    TicketRef {
        connection_id: git_connection_id(store),
        native_id: ticket.id.to_string(),
    }
    .qualified()
}

#[test]
fn hs2_z11kg5_provider_move_requires_confirmation_before_either_store_changes() {
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let source = fixture.path().join("source");
    let destination = fixture.path().join("destination");
    for path in [&home, &source, &destination] {
        std::fs::create_dir(path).unwrap();
    }
    for (store, prefix) in [(&source, "SRC"), (&destination, "DST")] {
        assert_success(
            &cli(&home, store)
                .args(["init", "--prefix", prefix])
                .output()
                .unwrap(),
        );
        assert!(git(&home, store, &["remote"]).is_empty());
        git(
            &home,
            store,
            &[
                "commit",
                "--allow-empty",
                "-m",
                "Seed private transfer fixture",
            ],
        );
    }
    assert_success(
        &cli(&home, &source)
            .args(["new", "--title", "Synthetic transfer"])
            .output()
            .unwrap(),
    );

    let source_store = FsStore::open_without_maintenance(&source).unwrap();
    let destination_store = FsStore::open_without_maintenance(&destination).unwrap();
    let source_tickets = source_store.list_tickets().unwrap();
    let [original] = source_tickets.as_slice() else {
        panic!("source fixture should contain exactly one ticket");
    };
    assert!(original.close_reason.is_none());
    assert!(destination_store.list_tickets().unwrap().is_empty());
    let source_path = source_store.ticket_path(&original.id);
    let original_bytes = std::fs::read(&source_path).unwrap();
    let source_head = git(&home, &source, &["rev-parse", "HEAD"]);
    let destination_head = git(&home, &destination, &["rev-parse", "HEAD"]);
    let operation = "synthetic-explicit-move";
    let move_command = || {
        let mut command = cli(&home, &source);
        command
            .args(["provider-move", &original.slug, "--to"])
            .arg(&destination)
            .args(["--operation-id", operation]);
        command
    };

    let refusal = move_command().output().unwrap();
    assert_eq!(refusal.status.code(), Some(1));
    assert!(refusal.stdout.is_empty());
    let stderr = String::from_utf8(refusal.stderr).unwrap();
    assert!(stderr.contains("provider-move requires --yes"), "{stderr}");
    assert_eq!(std::fs::read(&source_path).unwrap(), original_bytes);
    assert_eq!(git(&home, &source, &["rev-parse", "HEAD"]), source_head);
    assert_eq!(
        git(&home, &destination, &["rev-parse", "HEAD"]),
        destination_head
    );
    assert!(destination_store.list_tickets().unwrap().is_empty());

    let confirmed = move_command().arg("--yes").output().unwrap();
    assert_success(&confirmed);
    let retired_source = source_store.read_ticket(&original.id).unwrap();
    assert_eq!(retired_source.close_reason, Some(CloseReason::Obsolete));
    let moved_tickets = destination_store.list_tickets().unwrap();
    let [moved] = moved_tickets.as_slice() else {
        panic!("confirmation should create exactly one destination ticket");
    };
    assert_eq!(moved.title, original.title);
    assert_eq!(moved.status, original.status);
    let source_ref = qualified(&source_store, original);
    let destination_ref = qualified(&destination_store, moved);
    assert_eq!(moved.transferred_from.as_deref(), Some(source_ref.as_str()));
    assert_eq!(moved.transfer_operation_id.as_deref(), Some(operation));
    assert_eq!(
        String::from_utf8(confirmed.stdout).unwrap().trim(),
        format!("Moved {source_ref} -> {destination_ref} (operation {operation})")
    );
    assert_ne!(git(&home, &source, &["rev-parse", "HEAD"]), source_head);
    assert_ne!(
        git(&home, &destination, &["rev-parse", "HEAD"]),
        destination_head
    );
}
