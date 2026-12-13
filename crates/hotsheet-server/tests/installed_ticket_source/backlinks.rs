//! HS2-5P32MR. The real checkout backlink scan keeps source identity across package modes.

use std::fs;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};

use super::{
    GITLAB_AUTH, GITLAB_COLLECTION, SECRET, TITLE, TOKEN, collection::install_unary_probe,
    read_synthetic_request, respond, serve_read, serve_startup_gitlab_trash_scan, stage_server,
    start_server,
};

const GITHUB: &str = "legacy-github";
const GITLAB: &str = "legacy-gitlab";
const GITHUB_COLLECTION: &str = "/api/v3/repos/synthetic/project/issues";
const GITLAB_ISSUE: &str = "/projects/synthetic%2Fproject/issues/42";

#[test]
fn hs2_5p32mr_installed_duplicate_backlinks_preserve_qualified_source() {
    let fixture = tempfile::tempdir().expect("isolated backlink fixture");
    let root = fixture.path();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let (server, resources) = stage_server(root);
    let github = TcpListener::bind("127.0.0.1:0").unwrap();
    let gitlab = TcpListener::bind("127.0.0.1:0").unwrap();
    let sources = [
        (
            GITHUB,
            "github",
            format!("http://{}/api/v3", github.local_addr().unwrap()),
        ),
        (
            GITLAB,
            "gitlab",
            format!("http://{}", gitlab.local_addr().unwrap()),
        ),
    ];
    let connections = sources
        .iter()
        .map(|(connection, provider, endpoint)| {
            serde_json::from_value::<ProviderConnection>(json!({
                "id":connection, "provider":provider, "locator":"synthetic/project",
                "settings":{"api_base":endpoint,"credential":{"secret":"synthetic-server-key"}}
            }))
            .unwrap()
        })
        .collect::<Vec<_>>();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    config.save(&connections).unwrap();
    let checkout = root.join("checkout");
    fs::create_dir(&checkout).unwrap();
    let registry = CheckoutRegistry::new(home.join("checkouts.json"));
    let project = registry
        .register_registered_sources(
            &config,
            &checkout,
            Some("backlink-fixture"),
            None,
            sources
                .iter()
                .map(|(connection, provider, _)| TicketSource {
                    connection_id: (*connection).into(),
                    provider: (*provider).into(),
                    locator: "synthetic/project".into(),
                })
                .collect(),
            Some(GITLAB.into()),
        )
        .unwrap()
        .id;
    // HS2-G0X8KH: the same source can be linked in another project, but the
    // backlink must appear once, under the checkout through which it was read.
    let other_checkout = root.join("other-checkout");
    fs::create_dir(&other_checkout).unwrap();
    registry
        .register_registered_sources(
            &config,
            &other_checkout,
            Some("another-project"),
            None,
            vec![TicketSource {
                connection_id: GITHUB.into(),
                provider: "github".into(),
                locator: "synthetic/project".into(),
            }],
            Some(GITHUB.into()),
        )
        .unwrap();
    let (github_ready, github_scan) = mpsc::channel();
    let (stop_github, github_done) = mpsc::channel();
    let github_address = github.local_addr().unwrap();
    let duplicate_target = format!("@{project}/{GITLAB}:42");
    let github_http = std::thread::spawn(move || {
        let bearer = format!("Bearer {TOKEN}");
        let auth = ("authorization", bearer.as_str());
        let rows = json!([
            github_issue(59, &duplicate_target),
            github_issue(60, "legacy-gitlab:99"),
        ])
        .to_string();
        // Native reads may share the startup collection cache. Respond with
        // the same closed, non-Trash rows on startup and any later scan.
        serve_read(&github, GITHUB_COLLECTION, &rows, auth);
        github_ready.send(()).unwrap();
        loop {
            let (mut stream, _) = github.accept().unwrap();
            if github_done.try_recv().is_ok() {
                break;
            }
            let request = read_synthetic_request(&stream, auth).unwrap();
            assert_eq!(request.method, "GET");
            assert_eq!(request.path, GITHUB_COLLECTION);
            respond(&mut stream, &rows);
        }
    });
    let (gitlab_ready, gitlab_scan) = mpsc::channel();
    let gitlab_http = std::thread::spawn(move || {
        serve_startup_gitlab_trash_scan(&gitlab, gitlab_ready);
        let target = json!({
            "iid":42, "title":TITLE, "state":"opened",
            "web_url":"https://gitlab.example.invalid/synthetic/project/issues/42",
            "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:01:00Z",
            "assignees":[], "labels":[]
        })
        .to_string();
        let notes = format!("{GITLAB_ISSUE}/notes");
        for read in 0..3 {
            serve_read(&gitlab, GITLAB_ISSUE, &target, GITLAB_AUTH);
            serve_read(&gitlab, &notes, "[]", GITLAB_AUTH);
            // HS2-4Y06PA: GitLab's binding stays the same across GitHub adapter changes.
            if read == 0 {
                serve_read(&gitlab, GITLAB_COLLECTION, "[]", GITLAB_AUTH);
            }
        }
    });
    let (_running, url) = start_server(&server, store.root(), &home, root);
    github_scan.recv_timeout(Duration::from_secs(60)).unwrap();
    gitlab_scan.recv_timeout(Duration::from_secs(60)).unwrap();
    let agent = crate::test_agent(Duration::from_secs(25));
    let read = || {
        let response = agent
            .get(&format!(
                "{url}/checkouts/{project}/tickets/{GITLAB}:42/duplicate-backlinks"
            ))
            .header("x-hotsheet-secret", SECRET)
            .call()
            .unwrap();
        let result: Value = serde_json::from_reader(response.into_body().into_reader()).unwrap();
        assert_eq!(result["inaccessible_projects"], json!([]));
        let rows = result["backlinks"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{result}");
        assert_eq!(rows[0]["reference"], format!("@{project}/{GITHUB}:59"));
        assert_eq!(rows[0]["project_id"], project);
        assert_eq!(rows[0]["connection_id"], GITHUB);
        assert_eq!(rows[0]["native_id"], "59");
        assert_eq!(rows[0]["qualified_id"], format!("{GITHUB}:59"));
        result
    };

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("github");
    let native = read();
    assert!(!data.exists(), "unapproved package stays native");
    let installed = resources.join("github");
    let current = root.join("current-github");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "github");
    let trust = TrustStore::new(&home);
    trust.approve("github", &installed).unwrap();
    assert_eq!(
        read(),
        native,
        "unsupported streaming falls back before the read"
    );
    assert!(data.is_dir(), "legacy package reached the capability check");
    fs::remove_dir_all(&data).unwrap();
    fs::rename(&installed, root.join("legacy-github")).unwrap();
    fs::rename(&current, &installed).unwrap();
    trust.approve("github", &installed).unwrap();
    assert_eq!(
        read(),
        native,
        "the streamed backlink keeps the native shape"
    );
    assert!(
        data.is_dir(),
        "current package served the backlink collection"
    );
    stop_github.send(()).unwrap();
    drop(TcpStream::connect(github_address).unwrap());
    github_http.join().unwrap();
    gitlab_http.join().unwrap();
}

fn github_issue(number: u64, target: &str) -> Value {
    json!({
        "number":number, "title":format!("Synthetic duplicate {number}"), "state":"closed",
        "state_reason":"not_planned", "html_url":"https://github.example.invalid/synthetic/project",
        "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:01:00Z",
        "labels":[{"name":"closed:duplicate"},{"name":format!("duplicate-of:{target}")}],
        "assignees":[]
    })
}
