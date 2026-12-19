//! HS2-9953F3: the headless path for grouped and atomic writes on a machine-installed
//! ticket source. `provider-groups` and `provider-report-not-working --checkout` reach the
//! real probe plugin through its checkout link, keep its native ids qualified by the
//! connection, and refuse explicitly when the source does not advertise the feature.

use std::path::Path;
use std::process::Output;

use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::Value;

use super::{stage_bin, text, workspace_bin};

const GROUP_A: &str = "7K3M9P2QXA";
const GROUP_B: &str = "8R4N0S3TYB";

fn cli(home: &Path, store: &Path, args: &[&str]) -> Output {
    std::process::Command::new(workspace_bin::path("hotsheet-cli"))
        .arg("-C")
        .arg(store)
        .args(args)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_CACHE_DIR", home.join("cache"))
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID")
        .output()
        .expect("run isolated hotsheet-cli")
}

fn ok(output: Output) -> String {
    let (stdout, stderr) = text(&output);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    stdout
}

fn refused(output: Output, detail: &str) {
    let (stdout, stderr) = text(&output);
    assert!(!output.status.success(), "expected a refusal: {stdout}");
    assert!(stderr.contains(detail), "expected {detail:?} in {stderr:?}");
}

/// The diagnostics probe as an installed ticket-source package with no settings.
fn probe_package(root: &Path) -> std::path::PathBuf {
    let package = root.join("probe-package");
    std::fs::create_dir_all(package.join("bin")).expect("package directory");
    let exe = workspace_bin::path("hs-plugin-diagnostics");
    let name = exe
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    stage_bin::stage(&exe, &package.join("bin").join(&name)).expect("stage probe");
    std::fs::write(
        package.join("manifest.toml"),
        format!(
            "id = \"diag\"\ndisplay_name = \"Synthetic source\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"ticket_source\"]\n\n[executable]\nprogram = \"bin/{name}\"\nargs = [\"--ticket-source-probe\"]\n"
        ),
    )
    .expect("manifest");
    package
}

#[test]
fn hs2_9953f3_cli_groups_and_reports_through_an_installed_source() {
    let temp = tempfile::tempdir().expect("isolated home and store");
    let root = temp.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let store = store.root();
    let project = root.join("project");
    std::fs::create_dir_all(&project).expect("checkout directory");
    let run = |args: &[&str]| cli(&home, store, args);
    ok(run(&[
        "checkout",
        "register",
        project.to_str().unwrap(),
        "--alias",
        "probe",
    ]));
    let package = probe_package(root);
    ok(run(&[
        "plugin",
        "install",
        package.to_str().unwrap(),
        "--yes",
    ]));
    let attach = |locator: &str| -> String {
        let row: Value = serde_json::from_str(&ok(run(&[
            "provider-attach-plugin",
            "diag",
            locator,
            "--checkout",
            "probe",
            "--json",
        ])))
        .expect("attached connection JSON");
        let id = row["connection_id"]
            .as_str()
            .expect("connection id")
            .to_owned();
        ok(run(&["provider-enable", &id]));
        id
    };
    let grouped = attach("synthetic-grouped-project");
    let plain = attach("synthetic-plain-project");

    // A source that does not advertise the features is refused, never downgraded.
    refused(
        run(&["provider-groups", &plain, "--checkout", "probe"]),
        "groups",
    );
    refused(
        run(&[
            "provider-report-not-working",
            &plain,
            "42",
            "--note",
            "synthetic report",
            "--checkout",
            "probe",
        ]),
        "does not support an atomic Not Working report",
    );
    // An installed source needs its checkout to be authorized at all.
    refused(run(&["provider-groups", &grouped]), "require a checkout");

    let listed: Value = serde_json::from_str(&ok(run(&[
        "provider-groups",
        &grouped,
        "--checkout",
        "probe",
        "--json",
    ])))
    .expect("group listing JSON");
    assert_eq!(listed["registry"], false);
    let groups: Vec<(&str, u64)> = listed["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| {
            (
                group["id"].as_str().unwrap(),
                group["count"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(groups, vec![(GROUP_A, 2), (GROUP_B, 1)]);
    let text = ok(run(&[
        "provider-groups",
        &grouped,
        "list",
        "--checkout",
        "probe",
    ]));
    assert!(text.contains(GROUP_A) && text.contains(GROUP_B), "{text}");

    let merged: Value = serde_json::from_str(&ok(run(&[
        "provider-groups",
        &grouped,
        "merge",
        GROUP_A,
        GROUP_B,
        "--checkout",
        "probe",
        "--json",
    ])))
    .expect("merge JSON");
    assert_eq!(merged["id"], GROUP_B);
    assert_eq!(merged["updated"], 2);
    let qualified: Vec<&str> = merged["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ticket| ticket["qualified_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        qualified,
        vec![
            format!("{grouped}:42"),
            format!("{grouped}:43"),
            format!("{grouped}:PROJ-7"),
        ]
    );
    refused(
        run(&[
            "provider-groups",
            &grouped,
            "merge",
            GROUP_A,
            GROUP_A,
            "--checkout",
            "probe",
        ]),
        "cannot be merged into itself",
    );
    let ungrouped = ok(run(&[
        "provider-groups",
        &grouped,
        "ungroup",
        GROUP_B,
        "--checkout",
        "probe",
    ]));
    assert!(ungrouped.contains("Ungrouped 1 ticket(s)."), "{ungrouped}");

    let evidence = root.join("trace.txt");
    std::fs::write(&evidence, b"synthetic trace").expect("evidence file");
    let reported: Value = serde_json::from_str(&ok(run(&[
        "provider-report-not-working",
        &grouped,
        "PROJ-7",
        "--note",
        "Still fails on the synthetic path",
        "--evidence",
        evidence.to_str().unwrap(),
        "--checkout",
        "probe",
    ])))
    .expect("reported ticket JSON");
    assert_eq!(reported["qualified_id"], format!("{grouped}:PROJ-7"));
    assert_eq!(reported["status"], "not_started");
    assert_eq!(reported["notes"].as_array().unwrap().len(), 1);
    let attachments = reported["attachments"].as_array().unwrap();
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0]["filename"], "trace.txt");
    assert_eq!(attachments[0]["purpose"], "problem_evidence");
}
