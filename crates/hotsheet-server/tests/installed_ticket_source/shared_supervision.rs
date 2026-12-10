//! HS2-GGZB37: a relocated server serves a checkout-attached installed source through its
//! lifetime supervisor: authenticated reads share one pinned process, a rotated credential
//! replaces it, a conflicting package revision is refused and ends it, and detach and
//! re-attach retire and restart it. The CLI keeps its own per-command process. Plugin
//! management reports and resets those revisions (HS2-PGJQQY).

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use hotsheet_process_journal::process_liveness::pid_alive;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};

use super::attached_example::{cli, detail_request, refusal, register, success};
use super::{stage_server, start_server, workspace_bin};

const PACKAGE: &str = "probe-source";
const LOCATOR: &str = "synthetic://probe";
const TOKEN_REF: &str = "plugin.probe-source.token";

#[test]
fn hs2_ggzb37_server_supervises_attached_revisions_through_rotation_and_reattach() {
    let fixture = tempfile::tempdir().expect("isolated package, home and checkout");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary ticket store");
    let (binary, _) = stage_server(root);
    let package = root.join(PACKAGE);
    stage_probe(&package);
    let (mut server, url) = start_server(&binary, store.root(), &home, root);
    let agent = crate::test_agent(Duration::from_secs(30));
    let checkout = register(&agent, &url, root, "linked");
    let run = |args: &[&str]| cli(store.root(), &home, args);
    let settings = root.join("settings.json");
    fs::write(
        &settings,
        json!({"credential_refs": {"token": TOKEN_REF}}).to_string(),
    )
    .expect("synthetic attach settings");
    let settings = settings.to_str().expect("synthetic settings path");
    let attach = || {
        let attached: Value = serde_json::from_str(&success(run(&[
            "provider-attach-plugin",
            PACKAGE,
            LOCATOR,
            "--checkout",
            &checkout,
            "--settings",
            settings,
            "--json",
        ])))
        .expect("connection JSON");
        let id = attached["connection_id"].as_str().unwrap().to_owned();
        success(run(&["provider-enable", &id]));
        id
    };

    set_token(&home, "synthetic-first-token");
    success(run(&[
        "plugin",
        "install",
        package.to_str().unwrap(),
        "--yes",
    ]));
    let id = attach();
    let qualified = format!("{id}:process");
    let read = || -> (u32, String) {
        let response = detail_request(&agent, &url, &checkout, &qualified)
            .call()
            .expect("authenticated checkout detail");
        let ticket: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
        assert_eq!(ticket["qualified_id"], qualified.as_str(), "{ticket}");
        parse_probe(ticket["title"].as_str().expect("probe title"))
    };
    let refused_read = || {
        detail_request(&agent, &url, &checkout, &qualified)
            .call()
            .expect_err("refused checkout detail")
    };

    // Reads share one pinned process that saw the resolved credential.
    let (first, token) = read();
    assert_eq!(token, "synthetic-first-token");
    assert_eq!(
        read().0,
        first,
        "the second read reuses the supervised process"
    );

    // The CLI stays headless and isolated: its own process, which leaves the server's alone.
    let get = success(run(&[
        "--test-fixture-credentials",
        "provider-get",
        &id,
        "process",
        "--checkout",
        &checkout,
    ]));
    let cli_ticket: Value = serde_json::from_str(&get).expect("CLI ticket JSON");
    let (cli_pid, _) = parse_probe(cli_ticket["title"].as_str().unwrap());
    assert_ne!(cli_pid, first);
    assert!(pid_alive(first));
    assert_eq!(read().0, first);

    // A rotated credential value replaces the process before the next read uses it.
    set_token(&home, "synthetic-rotated-token");
    let (rotated, token) = read();
    assert_eq!(token, "synthetic-rotated-token");
    assert_ne!(rotated, first);
    assert!(!pid_alive(first), "the stale credential process ended");

    // A newly approved revision with different bytes conflicts with the pinned binding:
    // the read is refused and the pinned revision's process ends.
    let extra = home.join("plugins").join(PACKAGE).join("changed-file");
    fs::write(&extra, "synthetic replacement content").expect("change package bytes");
    success(run(&["plugin", "trust", PACKAGE, "--yes"]));
    assert!(matches!(refused_read(), ureq::Error::StatusCode(409)));
    assert!(
        !pid_alive(rotated),
        "a refused revision cannot keep running"
    );
    refusal(
        run(&[
            "--test-fixture-credentials",
            "provider-get",
            &id,
            "process",
            "--checkout",
            &checkout,
        ]),
        "changed",
    );
    fs::remove_file(extra).expect("restore the pinned bytes");
    success(run(&["plugin", "trust", PACKAGE, "--yes"]));
    let (restored, _) = read();
    assert_ne!(restored, rotated);

    // Detach retires the revision's process; re-attaching starts a fresh one.
    success(run(&["provider-remove", &id, "--json"]));
    assert!(matches!(refused_read(), ureq::Error::StatusCode(404)));
    assert!(
        !pid_alive(restored),
        "a detached connection's process ended"
    );
    let again = attach();
    assert_eq!(again, id, "re-attach keeps the connection id");
    let (reattached, token) = read();
    assert_ne!(reattached, restored);
    assert_eq!(token, "synthetic-rotated-token");
    assert_eq!(read().0, reattached);

    drop(server.0.stdin.take());
    assert!(server.0.wait().unwrap().success());
    assert!(
        !pid_alive(reattached),
        "server shutdown stops the supervised source"
    );
}

/// `pid <n> token <value>` from the probe's `process` ticket.
fn parse_probe(title: &str) -> (u32, String) {
    let mut words = title.split(' ');
    assert_eq!(words.next(), Some("pid"), "{title}");
    let pid = words.next().unwrap().parse().expect("probe pid");
    assert_eq!(words.next(), Some("token"), "{title}");
    (pid, words.next().unwrap().to_owned())
}

fn stage_probe(package: &Path) {
    fs::create_dir(package).expect("create probe package directory");
    let executable = workspace_bin::path("hs-plugin-diagnostics");
    let name = executable.file_name().unwrap().to_str().unwrap().to_owned();
    super::stage_bin::stage(&executable, &package.join(&name)).expect("stage probe executable");
    fs::write(
        package.join("manifest.toml"),
        format!(
            "id = \"{PACKAGE}\"\ndisplay_name = \"Synthetic probe source\"\nversion = \"0.0.0\"\n\
             protocol = {{ min = 1, max = 1 }}\ncapabilities = [\"ticket_source\"]\n\n\
             [executable]\nprogram = \"{name}\"\nargs = [\"--ticket-source-probe\"]\n\n\
             [[settings]]\nkey = \"token\"\nlabel = \"Synthetic token\"\ntype = \"secret\"\n\
             required = true\n"
        ),
    )
    .expect("stage probe manifest");
}

/// Store a synthetic credential value through the isolated fixture key store.
fn set_token(home: &Path, value: &str) {
    let mut child = Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(home)
        .args(["--test-fixture-credentials", "key", "set", TOKEN_REF])
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start isolated synthetic key writer");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(value.as_bytes())
        .expect("write synthetic token");
    let output = child.wait_with_output().expect("complete scoped key write");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

const EXAMPLE: &str = "example-ticket-source";

/// HS2-PGJQQY: plugin management reports each attached revision's live supervisor state, and
/// reset-circuit reaches the attached revisions of its own package only.
#[test]
fn hs2_pgjqqy_management_reports_and_resets_attached_revisions() {
    let fixture = tempfile::tempdir().expect("isolated packages, home and checkout");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary ticket store");
    let (binary, _) = stage_server(root);
    let probe = root.join(PACKAGE);
    stage_probe(&probe);
    let example = root.join(EXAMPLE);
    super::attached_example::stage_sample(&example);
    let (_server, url) = start_server(&binary, store.root(), &home, root);
    let agent = crate::test_agent(Duration::from_secs(30));
    let checkout = register(&agent, &url, root, "linked");
    let run = |args: &[&str]| cli(store.root(), &home, args);
    let settings = root.join("settings.json");
    fs::write(
        &settings,
        json!({"credential_refs": {"token": TOKEN_REF}}).to_string(),
    )
    .expect("synthetic attach settings");
    set_token(&home, "synthetic-first-token");
    let attach = |package: &Path, locator: &str, settings: Option<&Path>| {
        let name = package.file_name().unwrap().to_str().unwrap();
        success(run(&[
            "plugin",
            "install",
            package.to_str().unwrap(),
            "--yes",
        ]));
        let mut args = vec![
            "provider-attach-plugin",
            name,
            locator,
            "--checkout",
            &checkout,
            "--json",
        ];
        if let Some(settings) = settings {
            args.extend(["--settings", settings.to_str().unwrap()]);
        }
        let attached: Value = serde_json::from_str(&success(run(&args))).unwrap();
        let id = attached["connection_id"].as_str().unwrap().to_owned();
        success(run(&["provider-enable", &id]));
        id
    };
    let probe_id = attach(&probe, LOCATOR, Some(&settings));
    let example_id = attach(&example, "memory://sample", None);

    let detail = |qualified: &str| detail_request(&agent, &url, &checkout, qualified).call();
    let plugin = |id: &str| {
        let reply = agent
            .get(&format!("{url}/plugins"))
            .header("x-hotsheet-secret", super::SECRET)
            .call()
            .unwrap();
        let body: Value = serde_json::from_reader(reply.into_body().into_reader()).unwrap();
        body["plugins"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("{id} listed: {body}"))
            .clone()
    };
    let reset = |id: &str| {
        let reply = agent
            .post(&format!("{url}/plugins/{id}/reset-circuit"))
            .header("x-hotsheet-secret", super::SECRET)
            .send_empty()
            .expect("authenticated reset");
        assert_eq!(reply.status(), 204);
    };

    // Before any read, no attached revision is registered.
    assert_eq!(plugin(PACKAGE)["attached"], json!([]));

    // A running attached revision reports its real process under its pinned digest,
    // while the management registration of the same package stays stopped.
    let process = format!("{probe_id}:process");
    let response = detail(&process).expect("probe read");
    let ticket: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
    let (probe_pid, _) = parse_probe(ticket["title"].as_str().unwrap());
    let listed = plugin(PACKAGE);
    assert_eq!(listed["status"]["state"], "stopped", "{listed}");
    let attached = listed["attached"].as_array().unwrap();
    assert_eq!(attached.len(), 1, "{listed}");
    assert_eq!(attached[0]["digest"], listed["digest"]);
    assert_eq!(attached[0]["status"]["state"], "running");
    assert_eq!(attached[0]["status"]["pid"], probe_pid);
    detail(&format!("{example_id}:SAMPLE-1")).expect("example read");
    let example_status = plugin(EXAMPLE)["attached"][0]["status"].clone();
    assert_eq!(example_status["state"], "running", "{example_status}");

    // Repeated crashes open the probe revision's circuit; each backoff is waited out from
    // the reported retry time before the next launch.
    let crash = format!("{probe_id}:crash");
    let mut state = String::new();
    for _ in 0..20 {
        let status = plugin(PACKAGE)["attached"][0]["status"].clone();
        state = status["state"].as_str().unwrap().to_owned();
        match state.as_str() {
            "circuit_open" => break,
            "backing_off" => std::thread::sleep(Duration::from_millis(
                status["retry_after_ms"].as_u64().unwrap() + 50,
            )),
            _ => {
                detail(&crash).expect_err("the probe exits without answering");
            }
        }
    }
    assert_eq!(state, "circuit_open");
    assert!(
        detail(&process).is_err(),
        "an open circuit refuses the read"
    );

    // Resetting another package is scoped to it: the probe circuit stays open, and the
    // healthy example process keeps running.
    reset(EXAMPLE);
    assert_eq!(
        plugin(PACKAGE)["attached"][0]["status"]["state"],
        "circuit_open"
    );
    assert_eq!(plugin(EXAMPLE)["attached"][0]["status"], example_status);

    // Resetting the probe package clears its attached revision; the next read launches.
    reset(PACKAGE);
    assert_eq!(plugin(PACKAGE)["attached"][0]["status"]["state"], "stopped");
    let response = detail(&process).expect("read after reset");
    let ticket: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
    let (relaunched, _) = parse_probe(ticket["title"].as_str().unwrap());
    assert_ne!(relaunched, probe_pid);
    assert_eq!(plugin(PACKAGE)["attached"][0]["status"]["pid"], relaunched);
    assert_eq!(plugin(EXAMPLE)["attached"][0]["status"], example_status);
}
