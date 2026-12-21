//! HS2-5P32MR: a signed delivery shares the installed detail route after host authentication.

use std::{collections::BTreeMap, fs, net::TcpListener, sync::mpsc, time::Duration};

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::json;

use super::{
    AnswerStatus, SECRET, TITLE, TOKEN, json_body, plugin_lifecycle::ROTATED_TOKEN,
    read_synthetic_request, respond, signed_github_webhook, stage_server, start_server, test_agent,
};

const CONNECTION: &str = "synthetic-signed-github-source";
const REPOSITORY: &str = "synthetic/project";
const UPDATED: &str = "2026-01-01T00:01:00Z";

#[test]
fn hs2_5p32mr_signed_github_webhooks_read_through_the_approved_package() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let (binary, resources) = stage_server(root);
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id": CONNECTION,
        "provider": "github",
        "locator": REPOSITORY,
        "settings": {
            "api_base": format!("http://{}/api/v3", listener.local_addr().unwrap()),
            "credential": {"secret": "synthetic-server-key"},
            "webhook": {"secret": "synthetic-rotated-key"}
        }
    }))
    .unwrap();
    config.save(&[connection]).unwrap();
    let (startup_seen, wait_for_startup) = mpsc::channel();
    let upstream = std::thread::spawn(move || {
        let bearer = format!("Bearer {TOKEN}");
        let auth = ("authorization", bearer.as_str());
        let collection = format!("/api/v3/repos/{REPOSITORY}/issues");
        let mut expected = BTreeMap::new();
        for issue in [42, 43] {
            let path = format!("{collection}/{issue}");
            let detail = json!({
                "number": issue, "title": TITLE, "state": "open",
                "html_url": format!("https://github.example.invalid/{REPOSITORY}/issues/{issue}"),
                "created_at": "2026-01-01T00:00:00Z", "updated_at": UPDATED,
                "labels": [], "assignees": []
            });
            expected.insert(format!("{path}/comments"), "[]".into());
            expected.insert(path, detail.to_string());
        }
        while !expected.is_empty() {
            let (mut stream, _) = listener.accept().expect("receive synthetic request");
            let request = read_synthetic_request(&stream, auth).expect("read synthetic request");
            assert_eq!(request.method, "GET");
            if request.path == collection {
                respond(&mut stream, "[]");
                startup_seen
                    .send(())
                    .expect("acknowledge the startup Trash scan");
                continue;
            }
            let response = expected
                .remove(&request.path)
                .expect("expected authoritative issue read");
            respond(&mut stream, &response);
        }
    });

    let project = root.join("checkout");
    fs::create_dir(&project).unwrap();
    CheckoutRegistry::new(home.join("checkouts.json"))
        .register_registered_sources(
            &config,
            &project,
            Some("synthetic-webhook-checkout"),
            None,
            vec![TicketSource {
                connection_id: CONNECTION.into(),
                provider: "github".into(),
                locator: REPOSITORY.into(),
            }],
            Some(CONNECTION.into()),
        )
        .unwrap();
    let (_server, url) = start_server(&binary, store.root(), &home, root);
    // Finish the unapproved startup sweep before it can contribute a process witness.
    wait_for_startup
        .recv_timeout(Duration::from_secs(30))
        .expect("observe the startup Trash scan before approving the package");

    let agent = test_agent(Duration::from_secs(30));
    let payload = |issue| {
        json!({
            "action": "edited",
            "repository": {"full_name": REPOSITORY},
            "issue": {"number": issue, "updated_at": UPDATED}
        })
        .to_string()
    };
    let delivery = |signature: &str, id: &str, body: &str| {
        agent
            .post(&format!("{url}/webhooks/github/{CONNECTION}"))
            .header("x-hub-signature-256", signature)
            .header("x-github-event", "issues")
            .header("x-github-delivery", id)
            .header("content-type", "application/json")
            .answer_status()
            .send(body)
            .unwrap()
    };
    // HS2-WFNQKA: follow the change events the real-time channels mirror.
    let get = |uri: String| {
        let response = agent
            .get(&format!("{url}{uri}"))
            .header("x-hotsheet-secret", SECRET)
            .call()
            .unwrap();
        std::future::ready(json_body(response))
    };
    let plugin_data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("github");
    let start = super::feed(crate::change_feed::mark(get));
    let native_body = payload(42);
    let signature =
        |body: &str| signed_github_webhook::signature(ROTATED_TOKEN.as_bytes(), body.as_bytes());
    let native = delivery(&signature(&native_body), "native-42", &native_body);
    assert_eq!(native.status(), 200);
    let native = json_body(native);
    assert_eq!(native["accepted"], true);
    assert_eq!(native["duplicate"], false);
    assert!(
        !plugin_data.exists(),
        "unapproved source uses native detail"
    );

    TrustStore::new(&home)
        .approve("github", &resources.join("github"))
        .unwrap();
    let installed_body = payload(43);
    let invalid = delivery("sha256=invalid", "installed-43", &installed_body);
    assert_eq!(invalid.status(), 401);
    assert!(
        !plugin_data.exists(),
        "bad signature cannot start the package"
    );

    let signed = signature(&installed_body);
    let installed = delivery(&signed, "installed-43", &installed_body);
    assert_eq!(installed.status(), 200);
    let installed = json_body(installed);
    assert_eq!(installed["accepted"], true);
    assert_eq!(installed["duplicate"], false);
    assert!(
        plugin_data.is_dir(),
        "approved signed delivery uses the real provider process"
    );
    upstream.join().expect("both authoritative reads completed");

    let duplicate = delivery(&signed, "installed-43", &installed_body);
    assert_eq!(duplicate.status(), 200);
    let duplicate = json_body(duplicate);
    assert_eq!(duplicate["accepted"], false);
    assert_eq!(duplicate["duplicate"], true);
    assert_eq!(duplicate["cursor"], installed["cursor"]);

    let (replay, _) = super::feed(crate::change_feed::since(get, &start));
    let events = replay
        .iter()
        .filter(|event| event["store"] == CONNECTION)
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 2);
    for (event, issue) in events.into_iter().zip(["42", "43"]) {
        assert_eq!(event["kind"], "changed");
        assert_eq!(event["id"], issue);
        assert_eq!(event["slug"], format!("{REPOSITORY}#{issue}"));
    }
}
