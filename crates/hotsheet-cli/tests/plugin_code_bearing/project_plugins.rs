//! HS2-4V38T2: the headless path for a project's `.hotsheet2/plugins/` packages
//! (docs/38 §38.7.1). `plugin list|info|trust|verify|untrust --project` label them
//! project-provided, refuse one that shadows a built-in or machine-installed id, never
//! start one that this machine has not approved for this checkout at its current digest,
//! and run the capability conformance over both transports once it is trusted.

use std::path::{Path, PathBuf};

use super::{cli, stage_bin, text, workspace_bin};

const ID: &str = "team-tool";

fn package(project: &Path, id: &str) -> PathBuf {
    let dir = project.join(".hotsheet2/plugins").join(id);
    std::fs::create_dir_all(dir.join("bin")).expect("package dir");
    let exe = workspace_bin::path("hs-plugin-diagnostics");
    let name = exe
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    stage_bin::stage(&exe, &dir.join("bin").join(&name)).expect("stage binary");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            "id = \"{id}\"\ndisplay_name = \"Team tool\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"diagnostics\"]\n\n[executable]\nprogram = \"bin/{name}\"\n"
        ),
    )
    .expect("manifest");
    dir
}

fn row<'a>(stdout: &'a str, id: &str) -> &'a str {
    stdout
        .lines()
        .find(|l| l.starts_with(&format!("{id} ")))
        .unwrap_or_else(|| panic!("no {id} row:\n{stdout}"))
}

#[test]
fn hs2_4v38t2_project_plugins_need_per_checkout_consent_bound_to_their_digest() {
    let temp = tempfile::tempdir().expect("temp");
    let root = hotsheet_sync::paths::canonicalize(temp.path()).expect("canonical");
    let home = root.join("home");
    let project = root.join("repo");
    let dir = package(&project, ID);
    package(&project, "github");
    let p = project.to_str().expect("utf8");

    // Listed as project-provided and untrusted; the shadowing package is named on stderr.
    let (stdout, stderr) = text(&cli(&home, &["plugin", "list", "--project", p]));
    let line = row(&stdout, ID);
    assert!(
        line.contains("untrusted") && line.contains("project"),
        "{line}"
    );
    assert!(!stdout.contains("github "), "{stdout}");
    assert!(
        stderr.contains("skipped project plugin") && stderr.contains("shadows"),
        "{stderr}"
    );
    // The machine listing never shows a project's package.
    let (stdout, _) = text(&cli(&home, &["plugin", "list"]));
    assert!(!stdout.contains(ID), "{stdout}");

    // Verify refuses before starting anything and names the project trust command.
    let out = cli(&home, &["plugin", "verify", ID, "--project", p]);
    let (_, stderr) = text(&out);
    assert!(!out.status.success());
    assert!(
        stderr.contains("not trusted") && stderr.contains("plugin trust team-tool --project"),
        "{stderr}"
    );

    // Consent without a yes (stdin is not a terminal) trusts nothing.
    let (stdout, _) = text(&cli(&home, &["plugin", "trust", ID, "--project", p]));
    for disclosed in [
        "project-provided",
        "a collaborator's code",
        "capabilities: diagnostics",
        "digest:",
        "trust:        not trusted",
        "not sandboxed",
        "Aborted.",
    ] {
        assert!(stdout.contains(disclosed), "lacks {disclosed:?}:\n{stdout}");
    }
    assert!(!home.join("plugins/project-approvals.json").exists());

    // A shadowing package cannot be trusted at all.
    let out = cli(
        &home,
        &["plugin", "trust", "github", "--project", p, "--yes"],
    );
    let (_, stderr) = text(&out);
    assert!(
        !out.status.success() && stderr.contains("shadows"),
        "{stderr}"
    );

    // Trusted for this checkout, it lists as trusted and passes conformance.
    let out = cli(&home, &["plugin", "trust", ID, "--project", p, "--yes"]);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stdout.contains("Trusted project plugin 'team-tool'"),
        "{stdout}"
    );
    assert!(
        !home.join("plugins/approvals.json").exists(),
        "a project approval is never a machine approval"
    );
    let (stdout, _) = text(&cli(&home, &["plugin", "list", "--project", p]));
    assert!(row(&stdout, ID).contains("trusted"), "{stdout}");
    let (stdout, _) = text(&cli(&home, &["plugin", "info", ID, "--project", p]));
    assert!(stdout.contains("trust:        trusted"), "{stdout}");
    let out = cli(&home, &["plugin", "verify", ID, "--project", p]);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stdout.contains("speaks json") && stdout.contains("speaks protobuf"),
        "{stdout}"
    );

    // The same bytes in another checkout are not trusted.
    let other = root.join("fork");
    package(&other, ID);
    let (stdout, _) = text(&cli(
        &home,
        &["plugin", "list", "--project", other.to_str().expect("utf8")],
    ));
    assert!(row(&stdout, ID).contains("untrusted"), "{stdout}");

    // A collaborator's change re-prompts: listed as changed, and verify refuses.
    std::fs::write(dir.join("extra.sh"), "echo changed\n").expect("edit");
    let (stdout, _) = text(&cli(&home, &["plugin", "list", "--project", p]));
    assert!(row(&stdout, ID).contains("changed"), "{stdout}");
    let out = cli(&home, &["plugin", "verify", ID, "--project", p]);
    let (_, stderr) = text(&out);
    assert!(
        !out.status.success() && stderr.contains("changed since it was trusted"),
        "{stderr}"
    );

    // Untrust removes this checkout's approval.
    let out = cli(&home, &["plugin", "untrust", ID, "--project", p]);
    let (stdout, _) = text(&out);
    assert!(
        out.status.success() && stdout.contains("Removed the approval"),
        "{stdout}"
    );
    let (stdout, _) = text(&cli(&home, &["plugin", "list", "--project", p]));
    assert!(row(&stdout, ID).contains("untrusted"), "{stdout}");
}
