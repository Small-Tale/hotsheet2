//! HS2-86ES0B: a client that remembered a checkout's old root (a restored project tab)
//! reopens the checkout at the root an explicit relocate moved it to.
use axum::body::Body;
use axum::http::{Request, StatusCode};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const SECRET: &str = "synthetic-relocation-secret";

async fn post(router: &axum::Router, path: &str, body: Value) -> (StatusCode, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(path)
                .header("x-hotsheet-secret", SECRET)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn hs2_86es0b_open_and_follow_reach_a_relocated_checkout_from_its_old_root() {
    #[cfg(windows)]
    let trace_started = std::time::Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let base = hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
    let primary = FsStore::init_git(base.join("bootstrap"), &StoreMetadata::new("BS")).unwrap();
    let registry_path = base.join("home/checkouts.json");
    let state = AppState::new(primary, SECRET.into())
        .unwrap()
        .with_machine_home(base.join("home"))
        .with_checkout_registry(&registry_path);
    #[cfg(windows)]
    let state = state.with_open_background_hook(move |work| {
        eprintln!(
            "HS2-W724W8 real route +{}ms: {work:?}",
            trace_started.elapsed().as_millis()
        );
    });
    let router = app(state);
    let (original, relocated) = (base.join("app"), base.join("moved").join("app"));
    let store = base.join("app.hs2");
    std::fs::create_dir(&original).unwrap();
    std::fs::create_dir(base.join("moved")).unwrap();
    FsStore::init_git(&store, &StoreMetadata::new("SY")).unwrap();

    #[cfg(windows)]
    {
        // Same volume, same source and destination, before opening the checkout.
        let before = std::fs::rename(&original, &relocated);
        windows_diagnostics::report_rename("real route before open", &before);
        before.unwrap();
        std::fs::rename(&relocated, &original).unwrap();
    }
    let (status, opened) = post(
        &router,
        "/projects/open",
        json!({ "root": original, "stores": [store] }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{opened}");
    let id = opened["checkout"]["id"].as_str().unwrap().to_owned();
    let (_, unmoved) = post(
        &router,
        "/projects/follow-relocation",
        json!({ "root": original }),
    )
    .await;
    assert_eq!(unmoved, json!({ "checkout": null }), "an existing folder");

    #[cfg(windows)]
    eprintln!(
        "HS2-W724W8 real route +{}ms: starting live rename",
        trace_started.elapsed().as_millis()
    );
    let moved = std::fs::rename(&original, &relocated);
    #[cfg(windows)]
    {
        eprintln!(
            "HS2-W724W8 real route +{}ms: live rename returned",
            trace_started.elapsed().as_millis()
        );
        windows_diagnostics::report_rename("real route after open", &moved);
        if moved.is_err() {
            windows_diagnostics::snapshot_handles(&base);
        }
    }
    // Keep the original assertion: this live move has exactly one attempt.
    moved.unwrap();
    let (_, untold) = post(
        &router,
        "/projects/follow-relocation",
        json!({ "root": original }),
    )
    .await;
    assert_eq!(
        untold,
        json!({ "checkout": null }),
        "a move the registry was not told about stays unavailable"
    );
    let (status, refused) = post(&router, "/projects/open", json!({ "root": original })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    // The supported relocate path (`hotsheet-cli checkout relocate` calls this).
    CheckoutRegistry::new(&registry_path)
        .relocate(&id, &relocated, None)
        .unwrap();
    let (status, followed) = post(
        &router,
        "/projects/follow-relocation",
        json!({ "root": original }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(followed["checkout"]["id"], id.as_str());
    assert_eq!(
        followed["checkout"]["root"],
        relocated.to_string_lossy().as_ref()
    );

    let (status, reopened) = post(&router, "/projects/open", json!({ "root": original })).await;
    assert_eq!(status, StatusCode::CREATED, "{reopened}");
    assert_eq!(reopened["checkout"]["id"], id.as_str());
    assert_eq!(
        reopened["checkout"]["root"],
        relocated.to_string_lossy().as_ref()
    );
    assert_eq!(
        reopened["checkout"]["stores"],
        json!([store]),
        "the relocated checkout keeps its ticket store"
    );
    assert!(!original.exists(), "nothing was created at the old root");
    assert_eq!(
        CheckoutRegistry::new(&registry_path).list().unwrap().len(),
        1,
        "the old root was not registered as a new checkout"
    );
}

/// HS2-W724W8: diagnostic-only native controls for the non-Git folder monitor.
#[cfg(windows)]
mod windows_diagnostics {
    use hotsheet_jobs::watch::{PathWatcher, RecursiveMode};
    use std::{io, path::Path, process::Command};

    pub(super) fn report_rename(label: &str, result: &io::Result<()>) {
        match result {
            Ok(()) => eprintln!("HS2-W724W8 {label}: rename succeeded"),
            Err(error) => eprintln!(
                "HS2-W724W8 {label}: rename failed, native error {:?}: {error}",
                error.raw_os_error()
            ),
        }
    }

    /// The hosted runner may have the Sysinternals Handle tool. Filter by this
    /// fixture's unique temp-directory name before the failed test unwinds.
    pub(super) fn snapshot_handles(base: &Path) {
        let Some(program) = std::env::var_os("HOTSHEET_WINDOWS_RELOCATION_HANDLE") else {
            eprintln!("HS2-W724W8 scoped handle snapshot unavailable on runner");
            return;
        };
        let output = Command::new(program)
            .args(["-accepteula", "-nobanner"])
            .arg(base.file_name().unwrap())
            .output();
        match output {
            Ok(output) => eprintln!(
                "HS2-W724W8 scoped handle snapshot (status {}):\n{}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
            Err(error) => eprintln!("HS2-W724W8 scoped handle snapshot failed: {error}"),
        }
    }

    #[test]
    fn hs2_w724w8_native_watcher_rename_controls() {
        let mut uncontrolled = Vec::new();
        for (label, watch_root, watch_settings) in [
            ("no watcher", false, false),
            ("root watch", true, false),
            ("settings watch", false, true),
            ("root and settings watches", true, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let base = hotsheet_sync::paths::canonicalize(dir.path()).unwrap();
            let root = base.join("app");
            let settings = root.join(".hotsheet2");
            let relocated = base.join("moved").join("app");
            std::fs::create_dir_all(&settings).unwrap();
            std::fs::write(settings.join("settings.json"), b"{}").unwrap();
            std::fs::create_dir(relocated.parent().unwrap()).unwrap();

            let mut paths = Vec::new();
            if watch_root {
                paths.push((root.as_path(), RecursiveMode::NonRecursive));
            }
            if watch_settings {
                paths.push((settings.as_path(), RecursiveMode::NonRecursive));
            }
            // PathWatcher::start is synchronous on Windows; notify acknowledges
            // each registration after opening the corresponding native handle.
            let watcher = if paths.is_empty() {
                None
            } else {
                Some(PathWatcher::start(&paths, |_| {}).unwrap())
            };
            let live = std::fs::rename(&root, &relocated);
            report_rename(label, &live);
            if live.is_err() {
                snapshot_handles(&base);
            }
            if let Some(mut watcher) = watcher {
                let acknowledgement = base.join("acknowledgement");
                std::fs::create_dir(&acknowledgement).unwrap();
                let removed: Vec<_> = paths.iter().map(|(path, _)| *path).collect();
                // notify processes its command queue in order. The new sibling
                // watch's acknowledgement follows removal of the app watches.
                watcher
                    .change(
                        &removed,
                        &[(acknowledgement.as_path(), RecursiveMode::NonRecursive)],
                    )
                    .unwrap();
                if live.is_err() {
                    let after_release = std::fs::rename(&root, &relocated);
                    report_rename(&format!("{label}, after app-watch removal"), &after_release);
                    if after_release.is_err() {
                        uncontrolled.push(label);
                    }
                }
            } else if live.is_err() {
                uncontrolled.push(label);
            }
        }
        assert!(
            uncontrolled.is_empty(),
            "rename failed with no app watches: {uncontrolled:?}"
        );
    }
}
