//! HS2-XY0VTN: the headless lifecycle of a code-bearing plugin (docs/38 §38.3, §38.7):
//! `plugin install` discloses and trusts, `list`/`info` show trust, `verify` starts the
//! plugin over both transports, a changed file needs `plugin trust` again, and `remove`
//! drops the approval. The AI-tool loader leaves code-bearing directories alone.

#[path = "plugin_code_bearing/grouped_ticket_source.rs"]
mod grouped_ticket_source;
#[path = "plugin_code_bearing/installed_claim_backends.rs"]
mod installed_claim_backends;
#[path = "plugin_code_bearing/installed_notifiers.rs"]
mod installed_notifiers;
#[path = "plugin_code_bearing/packaged_ai_drive.rs"]
mod packaged_ai_drive;
#[path = "plugin_code_bearing/packaged_claim_backends.rs"]
mod packaged_claim_backends;
#[path = "plugin_code_bearing/packaged_notifiers.rs"]
mod packaged_notifiers;
#[path = "plugin_code_bearing/packaged_ticket_source.rs"]
mod packaged_ticket_source;
#[path = "plugin_code_bearing/project_plugins.rs"]
mod project_plugins;
#[path = "plugin_code_bearing/signing.rs"]
mod signing;
#[path = "../../test-support/stage_bin.rs"]
mod stage_bin;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn cli(home: &Path, args: &[&str]) -> Output {
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID")
        .args(args)
        .output()
        .expect("run hotsheet-cli")
}

fn text(out: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A source plugin directory named unlike its id, holding a real copy of the
/// diagnostics plugin binary.
fn source_plugin(root: &Path, capability: &str) -> PathBuf {
    let src = root.join("build-output");
    std::fs::create_dir_all(src.join("bin")).expect("dir");
    let exe = workspace_bin::path("hs-plugin-diagnostics");
    let name = exe
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    stage_bin::stage(&exe, &src.join("bin").join(&name)).expect("copy binary");
    std::fs::write(
        src.join("manifest.toml"),
        format!(
            "id = \"diag\"\ndisplay_name = \"Diagnostics\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"{capability}\"]\n\n[executable]\nprogram = \"bin/{name}\"\n\n[[settings]]\nkey = \"token\"\nlabel = \"Token\"\ntype = \"secret\"\nrequired = true\n"
        ),
    )
    .expect("manifest");
    std::fs::write(src.join("README.md"), "docs travel with the plugin\n").expect("readme");
    src
}

#[test]
fn hs2_xy0vtn_install_list_verify_retrust_and_remove_a_code_bearing_plugin() {
    let root = tempfile::tempdir().expect("temp");
    let home = root.path().join("home");
    let src = source_plugin(root.path(), "diagnostics");

    let out = cli(
        &home,
        &["plugin", "install", src.to_str().expect("utf8"), "--yes"],
    );
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    for disclosed in [
        "code-bearing plugin",
        "capabilities: diagnostics",
        "token (secret, required)",
        "digest:",
        "not sandboxed",
    ] {
        assert!(
            stdout.contains(disclosed),
            "install disclosure lacks {disclosed:?}:\n{stdout}"
        );
    }
    assert!(
        stdout.contains("Installed and trusted plugin 'diag'"),
        "{stdout}"
    );
    let installed = home.join("plugins/diag");
    assert!(
        installed.join("README.md").is_file(),
        "subdirectories and files are copied"
    );
    assert!(home.join("plugins/approvals.json").is_file());

    // `list` shows it with its trust state; the AI-tool loader does not call it broken.
    let (stdout, stderr) = text(&cli(&home, &["plugin", "list"]));
    let row = stdout
        .lines()
        .find(|l| l.starts_with("diag "))
        .unwrap_or_else(|| panic!("no row:\n{stdout}"));
    assert!(row.contains("trusted"), "{row}");
    assert!(
        !stderr.contains("diag"),
        "no skipped-plugin warning: {stderr}"
    );

    let out = cli(&home, &["plugin", "verify", "diag"]);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stdout.contains("speaks json") && stdout.contains("speaks protobuf"),
        "{stdout}"
    );

    // A changed file revokes trust until the user trusts it again.
    std::fs::write(installed.join("README.md"), "edited after install\n").expect("edit");
    let (stdout, _) = text(&cli(&home, &["plugin", "list"]));
    assert!(
        stdout
            .lines()
            .any(|l| l.starts_with("diag ") && l.contains("changed")),
        "{stdout}"
    );
    let out = cli(&home, &["plugin", "verify", "diag"]);
    assert!(!out.status.success());
    assert!(
        text(&out).1.contains("changed since it was trusted"),
        "{}",
        text(&out).1
    );
    let (stdout, _) = text(&cli(&home, &["plugin", "info", "diag"]));
    assert!(
        stdout.contains("trust:        changed since trusted"),
        "{stdout}"
    );
    let out = cli(&home, &["plugin", "trust", "diag", "--yes"]);
    assert!(out.status.success(), "{:?}", text(&out));
    assert!(text(&out).0.contains("Trusted plugin 'diag' at"));
    assert!(cli(&home, &["plugin", "verify", "diag"]).status.success());

    // Remove deletes the files and the approval, so a reinstall is consent again.
    let out = cli(&home, &["plugin", "remove", "diag"]);
    assert!(out.status.success());
    assert!(!installed.exists());
    let approvals =
        std::fs::read_to_string(home.join("plugins/approvals.json")).expect("approvals");
    assert!(!approvals.contains("\"diag\""), "{approvals}");
}

#[test]
fn hs2_xy0vtn_verify_reports_a_plugin_that_cannot_answer() {
    // The binary answers the handshake with `diagnostics` while the manifest claims
    // `notifier`, so every start fails the capability check.
    let root = tempfile::tempdir().expect("temp");
    let home = root.path().join("home");
    let src = source_plugin(root.path(), "notifier");
    assert!(
        cli(
            &home,
            &["plugin", "install", src.to_str().expect("utf8"), "--yes"]
        )
        .status
        .success()
    );
    let out = cli(&home, &["plugin", "verify", "diag"]);
    let (_, stderr) = text(&out);
    assert!(!out.status.success());
    assert!(
        stderr.contains("over json (required)") && stderr.contains("capabilities"),
        "{stderr}"
    );
}

#[test]
fn hs2_0m14ys_installed_ticket_source_passes_read_only_conformance() {
    let root = tempfile::tempdir().expect("isolated home");
    let home = root.path().join("home");
    let package = root.path().join("sample");
    std::fs::create_dir(&package).expect("package directory");
    let binary = workspace_bin::path("hs-example-ticket-source");
    stage_bin::stage(
        &binary,
        &package.join(binary.file_name().expect("binary name")),
    )
    .expect("copy binary");
    std::fs::write(
        package.join("manifest.toml"),
        include_str!("../../hotsheet-ticket-source-sdk/example/manifest.toml"),
    )
    .expect("sample manifest");
    let install = cli(
        &home,
        &[
            "plugin",
            "install",
            package.to_str().expect("path"),
            "--yes",
        ],
    );
    assert!(install.status.success(), "{:?}", text(&install));
    let check = cli(&home, &["plugin", "verify", "example-ticket-source"]);
    let (stdout, stderr) = text(&check);
    assert!(check.status.success(), "{stdout}\n{stderr}");
    assert!(
        stdout.contains("speaks json and passed ticket-source conformance"),
        "{stdout}"
    );
    assert!(
        stdout.contains("speaks protobuf and passed ticket-source conformance"),
        "{stdout}"
    );
    let removed = cli(&home, &["plugin", "remove", "example-ticket-source"]);
    assert!(removed.status.success(), "{:?}", text(&removed));
    assert!(!home.join("plugins/example-ticket-source").exists());
}

#[test]
fn hs2_0m14ys_negotiating_protobuf_does_not_excuse_failed_ticket_source_methods() {
    let root = tempfile::tempdir().expect("isolated home");
    let home = root.path().join("home");
    let package = source_plugin(root.path(), "ticket_source");
    let manifest = package.join("manifest.toml");
    let original = std::fs::read_to_string(&manifest).expect("manifest");
    std::fs::write(
        &manifest,
        original.replace(
            "\n[[settings]]",
            "\nargs = [\"--ticket-source-probe\"]\n\n[[settings]]",
        ),
    )
    .expect("enable the probe");
    let install = cli(
        &home,
        &[
            "plugin",
            "install",
            package.to_str().expect("path"),
            "--yes",
        ],
    );
    assert!(install.status.success(), "{:?}", text(&install));
    let check = cli(&home, &["plugin", "verify", "diag"]);
    let (stdout, stderr) = text(&check);
    assert!(!check.status.success(), "{stdout}\n{stderr}");
    // The synthetic runtime probe implements Configure and Query, but not ParseNativeId.
    assert!(
        stderr.contains("over json: ticket_source.ParseNativeId failed (unsupported)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("over protobuf: ticket_source.ParseNativeId failed (unsupported)"),
        "{stderr}"
    );
    assert!(!stdout.contains("passed verification"), "{stdout}");
}

#[test]
fn hs2_xy0vtn_install_refuses_unsafe_or_invalid_plugin_directories() {
    let root = tempfile::tempdir().expect("temp");
    let home = root.path().join("home");

    // A manifest that does not validate.
    let src = source_plugin(root.path(), "diagnostics");
    let manifest = std::fs::read_to_string(src.join("manifest.toml")).expect("read");
    std::fs::write(
        src.join("manifest.toml"),
        manifest.replace("min = 1, max = 1", "min = 7, max = 9"),
    )
    .expect("write");
    let out = cli(
        &home,
        &["plugin", "install", src.to_str().expect("utf8"), "--yes"],
    );
    assert!(!out.status.success());
    assert!(text(&out).1.contains("speaks protocol"), "{}", text(&out).1);
    std::fs::write(src.join("manifest.toml"), manifest).expect("restore");

    // A symbolic link inside the directory.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.path(), src.join("escape")).expect("link");
        let out = cli(
            &home,
            &["plugin", "install", src.to_str().expect("utf8"), "--yes"],
        );
        assert!(!out.status.success());
        assert!(text(&out).1.contains("symbolic link"), "{}", text(&out).1);
        std::fs::remove_file(src.join("escape")).expect("unlink");
    }

    // A missing executable.
    let exe = std::fs::read_dir(src.join("bin"))
        .expect("bin")
        .next()
        .expect("one")
        .expect("entry")
        .path();
    std::fs::remove_file(&exe).expect("remove binary");
    let out = cli(
        &home,
        &["plugin", "install", src.to_str().expect("utf8"), "--yes"],
    );
    assert!(!out.status.success());
    assert!(text(&out).1.contains("cannot run"), "{}", text(&out).1);
    assert!(
        !home.join("plugins/diag").exists(),
        "nothing half-installed"
    );
}

/// Run `hotsheet-cli` interactively: wait for its `[y/N]` prompt, run `between` (the files
/// change while the person reads the disclosure), then answer `y`.
fn answer_after(home: &Path, args: &[&str], between: impl FnOnce()) -> Output {
    use std::io::{Read, Write};
    use std::process::Stdio;
    let mut child = Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hotsheet-cli");
    let mut stdout = child.stdout.take().expect("stdout");
    let mut shown = Vec::new();
    let mut byte = [0u8; 1];
    while !shown.ends_with(b"[y/N] ") {
        let read = stdout.read(&mut byte).expect("read prompt");
        assert_ne!(read, 0, "no prompt:\n{}", String::from_utf8_lossy(&shown));
        shown.push(byte[0]);
    }
    between();
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"y\n")
        .expect("answer");
    let mut rest = Vec::new();
    stdout.read_to_end(&mut rest).expect("rest");
    let mut output = child.wait_with_output().expect("wait");
    shown.extend(rest);
    output.stdout = shown;
    output
}

/// HS2-CVX05G: `plugin install` and `plugin trust` approve exactly the digest they showed.
/// Files changed between the disclosure and the answer are refused and nothing is trusted;
/// an unchanged interactive answer still trusts.
#[test]
fn hs2_cvx05g_trust_and_install_refuse_files_changed_after_they_were_shown() {
    let root = tempfile::tempdir().expect("temp");
    let home = root.path().join("home");
    let src = source_plugin(root.path(), "diagnostics");
    let src_arg = src.to_str().expect("utf8");

    let out = answer_after(&home, &["plugin", "install", src_arg], || {
        std::fs::write(src.join("README.md"), "swapped after review\n").expect("edit");
    });
    let (stdout, stderr) = text(&out);
    assert!(!out.status.success(), "{stdout}\n{stderr}");
    assert!(
        stderr.contains("changed after it was shown") && stderr.contains("nothing was trusted"),
        "{stderr}"
    );
    assert!(!home.join("plugins/diag").exists(), "nothing is installed");
    let approvals =
        std::fs::read_to_string(home.join("plugins/approvals.json")).unwrap_or_default();
    assert!(!approvals.contains("\"diag\""), "{approvals}");

    // Unchanged files install and trust as before.
    let out = cli(&home, &["plugin", "install", src_arg, "--yes"]);
    assert!(out.status.success(), "{:?}", text(&out));
    let installed = home.join("plugins/diag");
    std::fs::write(installed.join("README.md"), "first edit\n").expect("edit");

    // `trust` shows the first edit; a second edit before the answer is refused.
    let out = answer_after(&home, &["plugin", "trust", "diag"], || {
        std::fs::write(installed.join("README.md"), "second edit nobody reviewed\n").expect("edit");
    });
    let (stdout, stderr) = text(&out);
    assert!(!out.status.success(), "{stdout}\n{stderr}");
    assert!(stderr.contains("changed after it was shown"), "{stderr}");
    let (list, _) = text(&cli(&home, &["plugin", "list"]));
    assert!(
        list.lines()
            .any(|l| l.starts_with("diag ") && l.contains("changed")),
        "{list}"
    );

    let out = answer_after(&home, &["plugin", "trust", "diag"], || {});
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert!(stdout.contains("Trusted plugin 'diag' at"), "{stdout}");
    assert!(cli(&home, &["plugin", "verify", "diag"]).status.success());
}
