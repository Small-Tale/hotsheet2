//! HS2-0YMSNB: the Started and Analyzing activity a `claim` or `claim-next` writes names the
//! acting role and id, from `--actor-role` / `--actor-id` or `HOTSHEET_ACTOR_ROLE` /
//! `HOTSHEET_ACTOR_ID`, like every other AI write. Synthetic tickets only.

#[path = "../../test-support/process_home.rs"]
mod process_home;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use assert_cmd::Command;
use hotsheet_model::{AttachmentActorRole, NoteActor};
use hotsheet_ticketing::FsStore;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn cli(store: &Path) -> Command {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    // HS2-RMHAJR: removed when the test process exits.
    let home = HOME.get_or_init(|| process_home::process_home("hotsheet-cli-claim-actor-"));
    let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
    cmd.arg("--test-fixture-credentials")
        .current_dir(store)
        .env("HOTSHEET_HOME", home)
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID")
        .env_remove("HOTSHEET_WORKER_ID")
        .env_remove("HOTSHEET_STORE")
        .arg("-C")
        .arg(store);
    cmd
}

fn new_ticket(store: &Path, title: &str) -> String {
    let out = cli(store)
        .args(["new", "--title", title])
        .assert()
        .success();
    String::from_utf8(out.get_output().stdout.clone())
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_string()
}

/// The text and actor of each durable note on `slug`.
fn activity(store: &Path, slug: &str) -> Vec<(String, Option<NoteActor>)> {
    FsStore::open(store)
        .unwrap()
        .list_tickets()
        .unwrap()
        .into_iter()
        .find(|ticket| ticket.slug == slug)
        .unwrap()
        .notes
        .into_iter()
        .map(|note| (note.text, note.actor))
        .collect()
}

fn start_activity(actor: Option<NoteActor>) -> Vec<(String, Option<NoteActor>)> {
    vec![
        (
            "Status changed from Not Started to Started".to_owned(),
            actor.clone(),
        ),
        (
            "Started phase changed from Unspecified to Analyzing".to_owned(),
            actor,
        ),
    ]
}

fn ai(id: &str) -> Option<NoteActor> {
    Some(NoteActor {
        role: AttachmentActorRole::Ai,
        id: Some(id.to_owned()),
        on_behalf_of: None,
    })
}

#[test]
fn hs2_0ymsnb_claim_and_claim_next_attribute_their_start_activity() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    cli(store)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let by_env = new_ticket(store, "Synthetic claimed under the actor environment");
    let by_flags = new_ticket(store, "Synthetic claimed next with actor flags");
    let anonymous = new_ticket(store, "Synthetic claimed without an actor");

    // Exact claim: the actor comes from the environment.
    cli(store)
        .env("HOTSHEET_ACTOR_ROLE", "ai")
        .env("HOTSHEET_ACTOR_ID", "env-worker")
        .args(["claim", &by_env, "--worker", "env-worker"])
        .assert()
        .success();
    assert_eq!(activity(store, &by_env), start_activity(ai("env-worker")));

    // claim-next: the flags name the actor; the oldest unclaimed ticket is next.
    cli(store)
        .args([
            "--actor-role",
            "ai",
            "--actor-id",
            "flag-worker",
            "claim-next",
            "--worker",
            "flag-worker",
        ])
        .assert()
        .success();
    assert_eq!(
        activity(store, &by_flags),
        start_activity(ai("flag-worker"))
    );

    // No actor: unattributed, as before.
    cli(store)
        .args(["claim", &anonymous, "--worker", "w"])
        .assert()
        .success();
    assert_eq!(activity(store, &anonymous), start_activity(None));
}
