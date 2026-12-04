use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use hotsheet_model::Timestamp;
use hotsheet_plugin_host::TrustStore;
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{
    FsStore, ProviderConfigRegistry, ProviderConnection, Scope, Settings, StoreMetadata,
    TRASH_CLEANUP_DAYS_SETTING,
};
use serde_json::json;
use time::OffsetDateTime;

use super::{
    CONNECTION, GITLAB_AUTH, GITLAB_COLLECTION, install_unary_probe, issue, issue_path,
    serve_delete, serve_read, stage_server, start_server,
};

#[test]
fn hs2_5p32mr_startup_retention_uses_approved_packages_and_longest_checkout_policy() {
    let fixture = tempfile::tempdir().expect("isolated retention fixture");
    let root = fixture.path();
    let (server, resources) = stage_server(root);
    let installed = resources.join("gitlab");
    assert_retention(&server, &root.join("native"), None);

    let current = root.join("current-gitlab");
    fs::rename(&installed, &current).unwrap();
    install_unary_probe(&installed, "gitlab");
    assert_retention(&server, &root.join("legacy"), Some(&installed));

    fs::rename(&installed, root.join("legacy-gitlab")).unwrap();
    fs::rename(&current, &installed).unwrap();
    assert_retention(&server, &root.join("current"), Some(&installed));
}

fn assert_retention(server: &Path, root: &Path, approved: Option<&Path>) {
    fs::create_dir(root).unwrap();
    let home = root.join("home");
    let store = FsStore::init_git(root.join("store.hs2"), &StoreMetadata::new("SYN")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let connection: ProviderConnection = serde_json::from_value(json!({
        "id":CONNECTION,"provider":"gitlab","locator":"synthetic/project",
        "settings":{
            "api_base":format!("http://{}",listener.local_addr().unwrap()),
            "credential":{"secret":"synthetic-server-key"}
        }
    }))
    .unwrap();
    let config = ProviderConfigRegistry::for_store_in(&home, store.root()).unwrap();
    config.save(&[connection]).unwrap();
    let registry = CheckoutRegistry::new(home.join("checkouts.json"));
    for (alias, days) in [("short", 4), ("long", 45)] {
        let project = root.join(alias);
        fs::create_dir(&project).unwrap();
        registry
            .register_registered_sources(
                &config,
                &project,
                Some(alias),
                None,
                vec![TicketSource {
                    connection_id: CONNECTION.into(),
                    provider: "gitlab".into(),
                    locator: "synthetic/project".into(),
                }],
                Some(CONNECTION.into()),
            )
            .unwrap();
        Settings::for_project(&project)
            .set(TRASH_CLEANUP_DAYS_SETTING, json!(days), Scope::Shared)
            .unwrap();
    }
    if let Some(package) = approved {
        TrustStore::new(&home).approve("gitlab", package).unwrap();
    }

    let (served, confirm) = mpsc::channel();
    let fixture_http = std::thread::spawn(move || {
        let now = Timestamp::from_datetime(OffsetDateTime::now_utc());
        let mut expired = issue(42, true);
        expired["updated_at"] = json!(now.plus_minutes(-60 * 24 * 60).to_string());
        let mut protected = issue(43, true);
        protected["updated_at"] = json!(now.plus_minutes(-10 * 24 * 60).to_string());
        let mut active = issue(44, false);
        active["updated_at"] = expired["updated_at"].clone();
        serve_read(
            &listener,
            GITLAB_COLLECTION,
            &json!([expired, protected, active]).to_string(),
            GITLAB_AUTH,
        );
        // The ten-day-old deleted row would be selected using the short policy alone.
        // The only detail read and deletion must be the row expired under both policies.
        serve_read(
            &listener,
            &issue_path(42),
            &expired.to_string(),
            GITLAB_AUTH,
        );
        serve_delete(&listener, 42, "204 No Content", "");
        served.send(()).unwrap();
    });
    let (_running, _) = start_server(server, store.root(), &home, root);
    confirm
        .recv_timeout(Duration::from_secs(60))
        .expect("startup sweep deleted only the row past shared retention");
    fixture_http.join().unwrap();
    assert_eq!(
        home.join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
            .join("gitlab")
            .is_dir(),
        approved.is_some(),
        "approved packages are admitted before checking retention capabilities"
    );
}
