//! HS2-5P32MR: hosted orchestration detail uses the same package admission as provider HTTP.

use std::{fs, net::TcpListener, sync::mpsc, time::Duration};

use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata};
use serde_json::json;

use super::{
    AnswerStatus, SECRET, TITLE, collection::install_unary_probe, json_body, refused,
    register_gitlab_checkout, serve_gitlab_detail, serve_startup_gitlab_trash_scan, stage_server,
    start_server, test_agent,
};

const CONNECTION: &str = "hosted-synthetic-gitlab";

#[test]
fn hs2_5p32mr_hosted_detail_uses_an_approved_package_on_the_linked_checkout() {
    let fixture = tempfile::tempdir().expect("isolated package, store and home");
    let root = fixture.path();
    let (binary, resources) = stage_server(root);
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut connection: ProviderConnection = serde_json::from_value(json!({
        "id": CONNECTION,
        "provider": "gitlab",
        "locator": "synthetic/project",
        "settings": {
            "api_base": format!("http://{}", listener.local_addr().unwrap()),
            "credential": {"secret":"synthetic-server-key"}
        }
    }))
    .unwrap();
    config.save(std::slice::from_ref(&connection)).unwrap();
    let checkout = register_gitlab_checkout(&home, root, &config, CONNECTION);
    let other_project = root.join("other-checkout");
    fs::create_dir(&other_project).unwrap();
    let other = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&other_project, None, None, vec![store.root().to_path_buf()])
        .unwrap();

    let (startup_seen, wait_for_startup) = mpsc::channel();
    let upstream = std::thread::spawn(move || {
        serve_startup_gitlab_trash_scan(&listener, startup_seen);
        for _ in 0..3 {
            serve_gitlab_detail(&listener, "", "0042");
        }
    });
    let (_server, url) = start_server(&binary, store.root(), &home, root);
    wait_for_startup
        .recv_timeout(Duration::from_secs(30))
        .expect("observe the unapproved startup Trash scan");
    let agent = test_agent(Duration::from_secs(30));
    let detail = |checkout| {
        agent
            .get(&format!(
                "{url}/checkouts/{checkout}/target-tickets?connection_id={CONNECTION}&native_id=0042"
            ))
            .header("x-hotsheet-secret", SECRET)
            .answer_status()
            .call()
    };
    let get = || {
        let response = detail(checkout.as_str()).unwrap();
        assert_eq!(response.status(), 200);
        let hosted = json_body(response);
        assert_eq!(hosted["ticket"]["qualified_id"], format!("{CONNECTION}:42"));
        assert_eq!(hosted["ticket"]["title"], TITLE);
        assert_eq!(hosted["created"], false);
        assert!(hosted["due"].is_object());
        hosted
    };

    let data = home
        .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
        .join("gitlab");
    let native = get();
    assert!(!data.exists(), "unapproved hosted detail is native");
    let trust = TrustStore::new(&home);
    let package = resources.join("gitlab");
    trust
        .approve("gitlab", &package)
        .expect("approve the relocated provider bytes");
    assert_eq!(
        refused(detail(&other.id), 404, "unlinked checkout")["code"],
        "target_ticket_not_found"
    );
    connection.disabled = true;
    config.save(std::slice::from_ref(&connection)).unwrap();
    assert_eq!(
        refused(detail(&checkout), 409, "disabled source")["code"],
        "target_source_disabled"
    );
    assert!(
        !data.exists(),
        "denied hosted reads must not launch a provider"
    );

    connection.disabled = false;
    config.save(&[connection]).unwrap();
    let current_package = root.join("current-gitlab");
    fs::rename(&package, &current_package).unwrap();
    install_unary_probe(&package, "gitlab");
    trust.approve("gitlab", &package).unwrap();
    assert_eq!(get(), native, "older approved package keeps native detail");
    assert!(data.is_dir(), "older package reached its capability check");
    fs::remove_dir_all(&data).expect("reset the isolated process witness");
    fs::rename(&package, root.join("older-gitlab")).unwrap();
    fs::rename(&current_package, &package).unwrap();
    trust.approve("gitlab", &package).unwrap();
    assert_eq!(get(), native);
    upstream.join().expect("synthetic provider exchanges");
    assert!(data.is_dir(), "approved hosted detail launches its package");
}
