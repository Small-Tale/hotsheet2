//! HS2-5P32MR: installed provider lists preserve filtering and truncation through ticket streams.

use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    JIRA_EMAIL, SECRET, TOKEN, serve_read, serve_request, stage_server, start_server, workspace_bin,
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
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build();
    let get = |provider: &str, native_ids: &[&str]| -> Value {
        let limit = native_ids.len();
        let response = agent
            .get(&format!(
                "{url}/providers/legacy-{provider}/tickets?text=matched&sort=updated&direction=descending&limit={limit}"
            ))
            .set("x-hotsheet-secret", SECRET)
            .call()
            .expect("authenticated collection");
        assert_eq!(
            response.header("x-hotsheet-truncated"),
            (limit == 1).then_some("true")
        );
        let rows: Value = serde_json::from_reader(response.into_reader()).expect("collection JSON");
        let tickets = rows.as_array().expect("ticket rows");
        assert_eq!(tickets.len(), limit);
        for (ticket, native_id) in tickets.iter().zip(native_ids) {
            assert_eq!(
                ticket["qualified_id"],
                format!("legacy-{provider}:{native_id}")
            );
        }
        assert_eq!(rows[0]["title"], "Matched newest");
        rows
    };

    let data = home.join(hotsheet_plugin_host::PLUGIN_DATA_DIR);
    let native = get("gitlab", &["42"]);
    assert!(!data.exists(), "unapproved collection uses the native path");
    let trust = TrustStore::new(&home);
    let staged_gitlab = resources.join("gitlab");
    let current_gitlab = root.join("current-gitlab");
    fs::rename(&staged_gitlab, &current_gitlab).expect("save current fixture package");
    install_unary_probe(&staged_gitlab);
    trust
        .approve("gitlab", &staged_gitlab)
        .expect("approve exact unary-only fixture");
    assert_eq!(
        get("gitlab", &["42"]),
        native,
        "older approved package uses the native collection"
    );
    assert!(
        data.join("gitlab").is_dir(),
        "older provider reached the capability check"
    );
    fs::remove_dir(data.join("gitlab")).expect("reset isolated process marker");
    fs::rename(&staged_gitlab, root.join("unary-gitlab")).expect("retire unary fixture");
    fs::rename(&current_gitlab, &staged_gitlab).expect("restore streamed fixture package");
    for (provider, ordered) in [
        ("gitlab", ["42", "43"]),
        ("github", ["42", "43"]),
        ("jira", ["SYNTH-42", "SYNTH-43"]),
    ] {
        trust
            .approve(provider, &resources.join(provider))
            .expect("approve exact provider package");
        let routed = get(provider, &ordered[..1]);
        assert!(
            data.join(provider).is_dir(),
            "approved collection starts its real process"
        );
        if provider == "gitlab" {
            assert_eq!(
                routed, native,
                "stream preserves native collection rows and shape"
            );
        }
        get(provider, &ordered);
    }
    fixture_http
        .join()
        .expect("synthetic native collection exchanges");
}

fn install_unary_probe(package: &Path) {
    let probe = workspace_bin::path("hs-plugin-diagnostics");
    let executable = probe.file_name().unwrap();
    fs::create_dir_all(package.join("bin")).expect("create unary fixture directory");
    fs::copy(&probe, package.join("bin").join(executable)).expect("stage unary fixture executable");
    fs::write(package.join("manifest.toml"), format!(
        "id = \"gitlab\"\ndisplay_name = \"Synthetic unary plugin\"\nversion = \"0.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"ticket_source\"]\n\n[executable]\nprogram = \"bin/{}\"\nargs = [\"--ticket-source-probe\"]\n",
        executable.to_string_lossy(),
    )).expect("stage unary fixture manifest");
}

fn serve_collections(listener: TcpListener) {
    let sources = [
        (42, "Matched newest", "04"),
        (43, "Matched earlier", "03"),
        (44, "Outside filter", "05"),
    ];
    let created = "2026-01-01T00:00:00Z";
    let gitlab = sources.map(|(id, title, minute)| json!({
        "iid":id,"title":title,"state":"opened","web_url":"https://gitlab.example.invalid/issue",
        "created_at":created,"updated_at":format!("2026-01-01T00:{minute}:00Z"),"labels":[],"assignees":[]
    }));
    let github = sources.map(|(id, title, minute)| json!({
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
        serve_read(
            &listener,
            "/projects/synthetic%2Fproject/issues",
            &json!(gitlab).to_string(),
            ("private-token", TOKEN),
        );
    }
    let bearer = format!("Bearer {TOKEN}");
    for _ in 0..2 {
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
