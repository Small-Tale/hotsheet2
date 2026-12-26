//! HS2-5P32MR: installed provider lists preserve filtering and truncation through ticket streams.

use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    JIRA_EMAIL, SECRET, TOKEN, plugin_pid, register_gitlab_checkout, serve_read, serve_request,
    serve_startup_gitlab_trash_scan, stage_server, start_server, workspace_bin,
};

#[test]
fn hs2_5p32mr_installed_provider_collections_stream_without_losing_bounds() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let (server, resources) = stage_server(root);
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let config =
        ProviderConfigRegistry::for_store_in(&home, store.root()).expect("fixture registry");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind synthetic provider HTTP");
    let base = format!("http://{}", listener.local_addr().expect("fixture address"));
    let rows: Vec<ProviderConnection> = serde_json::from_value(json!([
        {"id":"legacy-gitlab", "provider":"gitlab", "locator":"synthetic/project",
         "settings":{"api_base":base,"credential":{"secret":"synthetic-server-key"}}},
        {"id":"legacy-github", "provider":"github", "locator":"synthetic/project",
         "settings":{"api_base":base,"credential":{"secret":"synthetic-server-key"}}},
        {"id":"legacy-jira", "provider":"jira", "locator":"SYNTH",
         "settings":{"base_url":base,"email":JIRA_EMAIL,"credential":{"secret":"synthetic-server-key"}}}
    ])).expect("saved provider connections");
    config.save(&rows).expect("seed explicit fixture home");
    let fixture_http = std::thread::spawn(move || serve_collections(listener));
    let (_server, url) = start_server(&server, store.root(), &home, root);
    let agent = crate::test_agent(Duration::from_secs(30));
    let get = |provider: &str, native_ids: &[&str], title: &str| -> Value {
        let limit = native_ids.len();
        let response = agent
            .get(&format!(
                "{url}/providers/legacy-{provider}/tickets?text=matched&sort=updated&direction=descending&limit={limit}"
            ))
            .header("x-hotsheet-secret", SECRET)
            .call()
            .expect("authenticated collection");
        assert_eq!(
            hotsheet_http::header(&response, "x-hotsheet-truncated"),
            (limit == 1).then_some("true")
        );
        let rows: Value =
            serde_json::from_reader(response.into_body().into_reader()).expect("collection JSON");
        let tickets = rows.as_array().expect("ticket rows");
        assert_eq!(tickets.len(), limit);
        for (ticket, native_id) in tickets.iter().zip(native_ids) {
            assert_eq!(
                ticket["qualified_id"],
                format!("legacy-{provider}:{native_id}")
            );
        }
        assert_eq!(rows[0]["title"], title);
        rows
    };

    let data = home.join(hotsheet_plugin_host::PLUGIN_DATA_DIR);
    let native = get("gitlab", &["42"], "Matched newest");
    assert!(!data.exists(), "unapproved collection uses the native path");
    let trust = TrustStore::new(&home);
    let staged_gitlab = resources.join("gitlab");
    let mut fallback = UnaryFallback::stage(&staged_gitlab, "gitlab");
    trust
        .approve("gitlab", &staged_gitlab)
        .expect("approve exact unary-only fixture");
    assert_eq!(
        get("gitlab", &["42"], "Matched newest"),
        native,
        "older approved package uses the native collection"
    );
    assert!(
        data.join("gitlab").is_dir(),
        "older provider reached the capability check"
    );
    fallback.restore_current(&agent, &url);
    for (provider, ordered) in [
        ("gitlab", ["42", "43"]),
        ("github", ["42", "43"]),
        ("jira", ["SYNTH-42", "SYNTH-43"]),
    ] {
        trust
            .approve(provider, &resources.join(provider))
            .expect("approve exact provider package");
        let routed = get(provider, &ordered[..1], "Matched newest");
        assert!(
            data.join(provider).is_dir(),
            "approved collection starts its real process"
        );
        if provider == "gitlab" {
            fallback.assert_current_started(
                &agent,
                &url,
                "the streamed package replaced the unary provider",
            );
            assert_eq!(
                routed, native,
                "stream preserves native collection rows and shape"
            );
        }
        if provider == "github" {
            let first = plugin_pid(&agent, &url, "github");
            get(provider, &ordered, "Matched refreshed");
            assert_eq!(
                plugin_pid(&agent, &url, "github"),
                first,
                "a reused process sees the remote change"
            );
        } else {
            get(provider, &ordered, "Matched newest");
        }
    }
    fixture_http
        .join()
        .expect("synthetic native collection exchanges");
}

#[test]
fn hs2_5p32mr_installed_checkout_keyset_preserves_bound_and_continuation() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let (server, resources) = stage_server(root);
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN"))
        .expect("temporary store");
    let config =
        ProviderConfigRegistry::for_store_in(&home, store.root()).expect("fixture registry");
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind synthetic provider HTTP");
    let base = format!("http://{}", listener.local_addr().expect("fixture address"));
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id":"legacy-gitlab", "provider":"gitlab", "locator":"synthetic/project",
        "settings":{"api_base":base,"credential":{"secret":"synthetic-server-key"}}
    }))
    .expect("saved provider connection");
    config
        .save(&[connection])
        .expect("seed explicit fixture home");
    let reference = register_gitlab_checkout(&home, root, &config, "legacy-gitlab");
    let (scan_ready, startup_scan) = mpsc::channel();
    let fixture_http = std::thread::spawn(move || {
        let rows = gitlab_rows();
        serve_startup_gitlab_trash_scan(&listener, scan_ready);
        // Each walk reads source-wide counts, the first row and its lookahead,
        // then the resumed row without rereading counts.
        for _ in 0..12 {
            serve_gitlab_collection(&listener, &rows);
        }
    });
    let (mut running_server, url) = start_server(&server, store.root(), &home, root);
    let server_pid = running_server.0.id();
    startup_scan
        .recv_timeout(Duration::from_secs(60))
        .expect("finish the background GitLab Trash query");
    let agent = crate::test_agent(Duration::from_secs(30));
    let summary_days = (1..=8)
        .map(|day| format!("2026-01-{day:02}T00:00:00Z"))
        .collect::<Vec<_>>()
        .join(",");
    let get_page = |cursor: Option<&str>| -> Value {
        let mut request = agent
            .get(&format!("{url}/checkouts/{reference}/tickets"))
            .header("x-hotsheet-secret", SECRET)
            .query("text", "matched")
            .query("sort", "updated")
            .query("direction", "descending")
            .query("page_size", "1")
            .query("counts", if cursor.is_none() { "true" } else { "false" })
            .query("summary_days", &summary_days);
        if let Some(cursor) = cursor {
            request = request.query("cursor", cursor);
        }
        let response = request.call().expect("authenticated checkout page");
        serde_json::from_reader(response.into_body().into_reader()).expect("checkout page JSON")
    };
    let walk = |mode: &str| {
        let first = get_page(None);
        let cursor = first["next_cursor"]
            .as_str()
            .unwrap_or_else(|| panic!("{mode} missing continuation cursor: {first}"));
        let second = get_page(Some(cursor));
        for (page, id) in [(&first, "42"), (&second, "43")] {
            let rows = page["items"].as_array().expect("checkout rows");
            assert_eq!(rows.len(), 1, "{mode}: {page}");
            assert_eq!(rows[0]["qualified_id"], format!("legacy-gitlab:{id}"));
            assert!(page.get("source_errors").is_none(), "{page}");
        }
        assert!(second.get("next_cursor").is_none(), "{second}");
        assert_eq!(first["counts"]["total"], 3);
        assert_eq!(first["counts"]["open"], 3);
        assert_eq!(first["counts"]["trash"], 0);
        assert_eq!(
            first["counts"]["completion_trend"],
            json!([0, 0, 0, 0, 0, 0, 0])
        );
        assert!(second["counts"].is_null(), "{second}");
        [first, second]
    };

    let installed = resources.join("gitlab");
    let plugin_data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let native = walk("unapproved");
    assert!(!plugin_data.exists(), "unapproved package stays native");
    let manifest = installed.join("manifest.toml");
    let current_manifest = fs::read(&manifest).expect("record the current approved manifest bytes");
    install_unary_probe(&installed, "gitlab");
    let trust = TrustStore::new(&home);
    trust
        .approve("gitlab", &installed)
        .expect("approve unary-only package");
    assert_eq!(
        walk("legacy"),
        native,
        "legacy package falls back to native paging"
    );
    assert!(
        plugin_data.is_dir(),
        "legacy package reached capability check"
    );
    let legacy_pid = plugin_pid(&agent, &url, "gitlab");
    let marker = plugin_data.join("owned-fixture-probe");
    fs::write(&marker, b"preserve the live working directory").unwrap();
    // Both executable images were staged before launch. Replacing only the
    // closed manifest keeps the legacy executable and its cwd in place.
    fs::write(&manifest, current_manifest).expect("restore the closed keyset manifest");

    trust
        .approve("gitlab", &installed)
        .expect("approve keyset package");
    assert_eq!(
        plugin_pid(&agent, &url, "gitlab"),
        legacy_pid,
        "writing the exact approval alone does not restart the provider"
    );
    assert_eq!(
        walk("installed"),
        native,
        "installed paging preserves rows and cursor"
    );
    assert!(
        plugin_data.is_dir(),
        "installed checkout read starts its process"
    );
    let current_pid = plugin_pid(&agent, &url, "gitlab");
    assert_ne!(
        current_pid, legacy_pid,
        "the admitted current package launches a new generation"
    );
    assert_eq!(
        fs::read(&marker).unwrap(),
        b"preserve the live working directory"
    );
    assert!(running_server.0.try_wait().unwrap().is_none());
    assert_eq!(running_server.0.id(), server_pid);
    for id in ["github", "jira"] {
        assert!(
            !home
                .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
                .join(id)
                .exists()
        );
    }
    fixture_http.join().expect("synthetic keyset exchanges");
}

fn gitlab_rows() -> [Value; 3] {
    [
        (42, "Matched newest", "04"),
        (43, "Matched earlier", "03"),
        (44, "Outside filter", "05"),
    ]
    .map(|(id, title, minute)| json!({
        "iid":id,"title":title,"state":"opened","web_url":"https://gitlab.example.invalid/issue",
        "created_at":"2026-01-01T00:00:00Z","updated_at":format!("2026-01-01T00:{minute}:00Z"),
        "labels":[],"assignees":[]
    }))
}

fn serve_gitlab_collection(listener: &TcpListener, rows: &[Value; 3]) {
    serve_read(
        listener,
        "/projects/synthetic%2Fproject/issues",
        &json!(rows).to_string(),
        ("private-token", TOKEN),
    );
}

pub(super) fn install_unary_probe(package: &Path, id: &str) {
    let probe = workspace_bin::path("hs-plugin-diagnostics");
    let executable = probe.file_name().unwrap();
    fs::create_dir_all(package.join("bin")).expect("create unary fixture directory");
    super::stage_bin::stage(&probe, &package.join("bin").join(executable))
        .expect("stage unary fixture executable");
    fs::write(package.join("manifest.toml"), format!(
        "id = \"{id}\"\ndisplay_name = \"Synthetic unary plugin\"\nversion = \"0.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"ticket_source\"]\n\n[executable]\nprogram = \"bin/{}\"\nargs = [\"--ticket-source-probe\"]\n",
        executable.to_string_lossy(),
    )).expect("stage unary fixture manifest");
}

/// HS2-PECPT1: moves one installed package from the older unary probe back to its current
/// build while the older provider still runs. Windows refuses to remove a live process's
/// working directory (its plugin data directory) or to rename a directory holding its
/// mapped executable (sharing violation 32). The probe is therefore staged beside the
/// current executable before either starts, the data directory stays in place, and only
/// the closed manifest switches. A new supervised PID, not a recreated data directory,
/// proves the current package served a later request (the HS2-YQPCA3 transition).
pub(super) struct UnaryFallback {
    id: String,
    manifest: std::path::PathBuf,
    current: Vec<u8>,
    legacy_pid: Option<u64>,
}

impl UnaryFallback {
    /// Records the current manifest bytes, then stages the unary probe in the same package.
    pub(super) fn stage(package: &Path, id: &str) -> Self {
        let manifest = package.join("manifest.toml");
        let current = fs::read(&manifest).expect("record the current package manifest");
        install_unary_probe(package, id);
        Self {
            id: id.to_owned(),
            manifest,
            current,
            legacy_pid: None,
        }
    }

    /// Notes the still-running unary provider, then restores only the current manifest.
    pub(super) fn restore_current(&mut self, agent: &ureq::Agent, url: &str) {
        self.legacy_pid = Some(plugin_pid(agent, url, &self.id));
        fs::write(&self.manifest, &self.current).expect("restore the closed current manifest");
    }

    /// Asserts a different process than the unary provider now serves this package.
    pub(super) fn assert_current_started(&self, agent: &ureq::Agent, url: &str, context: &str) {
        let legacy = self
            .legacy_pid
            .expect("restore_current records the unary provider");
        assert_ne!(plugin_pid(agent, url, &self.id), legacy, "{context}");
    }

    /// Asserts nothing launched since the restore: the unary provider still runs or none does.
    pub(super) fn assert_not_restarted(&self, agent: &ureq::Agent, url: &str, context: &str) {
        let legacy = self
            .legacy_pid
            .expect("restore_current records the unary provider");
        let status = super::plugin_status(agent, url, &self.id);
        assert!(
            status["state"] != "running" || status["pid"] == legacy,
            "{context}: {status}"
        );
    }
}

fn serve_collections(listener: TcpListener) {
    let sources = [
        (42, "Matched newest", "04"),
        (43, "Matched earlier", "03"),
        (44, "Outside filter", "05"),
    ];
    let created = "2026-01-01T00:00:00Z";
    let gitlab = gitlab_rows();
    let mut github = sources.map(|(id, title, minute)| json!({
        "number":id,"title":title,"state":"open","html_url":"https://github.example.invalid/issue",
        "created_at":created,"updated_at":format!("2026-01-01T00:{minute}:00Z"),"labels":[],"assignees":[]
    }));
    let jira = sources.map(|(id, title, minute)| {
        json!({"key":format!("SYNTH-{id}"),"fields":{
            "summary":title,"status":{"statusCategory":{"key":"new"}},"issuetype":{"name":"Task"},
            "created":created,"updated":format!("2026-01-01T00:{minute}:00Z"),"labels":[]
        }})
    });
    for _ in 0..4 {
        serve_gitlab_collection(&listener, &gitlab);
    }
    let bearer = format!("Bearer {TOKEN}");
    for title in ["Matched newest", "Matched refreshed"] {
        github[0]["title"] = title.into();
        serve_read(
            &listener,
            "/repos/synthetic/project/issues",
            &json!(github).to_string(),
            ("authorization", &bearer),
        );
    }
    let basic = format!("Basic {}", STANDARD.encode(format!("{JIRA_EMAIL}:{TOKEN}")));
    for _ in 0..2 {
        serve_request(
            &listener,
            "POST",
            "/rest/api/3/search/jql",
            &json!({"issues":jira,"isLast":true}).to_string(),
            ("authorization", &basic),
        );
    }
}
