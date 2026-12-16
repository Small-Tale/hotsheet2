//! HS2-747RTD: `remote serve` against a fake Tailscale CLI; nothing here touches the live tailnet.

use std::cell::RefCell;
use std::path::Path;

use serde_json::{Value, json};

use super::{
    HostMode, Route, ServeEnv, ServeTarget, Tailscale, TailscaleError, browser_auth_mode,
    classify_route, locate_tailscale, ownership_path, start, status, stop,
};

const NODE: &str = "host.example-tailnet.ts.net";

struct FakeTailscale {
    installed: bool,
    state: &'static str,
    https: bool,
    config: RefCell<Value>,
    calls: RefCell<Vec<Vec<String>>>,
    /// Make `serve --bg` succeed without changing the configuration.
    ignore_serve: bool,
}

impl FakeTailscale {
    fn ready() -> Self {
        Self {
            installed: true,
            state: "Running",
            https: true,
            config: RefCell::new(json!({})),
            calls: RefCell::default(),
            ignore_serve: false,
        }
    }

    fn mutations(&self) -> Vec<Vec<String>> {
        self.calls
            .borrow()
            .iter()
            .filter(|call| call[0] == "serve" && call[1] != "status")
            .cloned()
            .collect()
    }
}

impl Tailscale for FakeTailscale {
    fn run(&self, args: &[String]) -> Result<String, TailscaleError> {
        if !self.installed {
            return Err(TailscaleError::Missing);
        }
        self.calls.borrow_mut().push(args.to_vec());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match args.as_slice() {
            ["status", "--json"] => Ok(json!({
                "BackendState": self.state,
                "Self": {"DNSName": format!("{NODE}."), "Online": true},
                "CertDomains": if self.https { json!([NODE]) } else { Value::Null },
            })
            .to_string()),
            ["serve", "status", "--json"] => {
                let config = self.config.borrow();
                // The real CLI prints nothing at all for an empty configuration.
                Ok(if config.as_object().is_some_and(|c| c.is_empty()) {
                    String::new()
                } else {
                    config.to_string()
                })
            }
            ["serve", "--bg", "--yes", https, target] => {
                if !self.ignore_serve {
                    let port = https.strip_prefix("--https=").unwrap();
                    let mut config = self.config.borrow_mut();
                    config["TCP"][port] = json!({"HTTPS": true});
                    config["Web"][format!("{NODE}:{port}")] =
                        json!({"Handlers": {"/": {"Proxy": target}}});
                }
                Ok(String::new())
            }
            ["serve", https, "off"] => {
                let port = https.strip_prefix("--https=").unwrap();
                let mut config = self.config.borrow_mut();
                if let Some(tcp) = config.get_mut("TCP").and_then(Value::as_object_mut) {
                    tcp.remove(port);
                }
                if let Some(web) = config.get_mut("Web").and_then(Value::as_object_mut) {
                    web.remove(&format!("{NODE}:{port}"));
                }
                Ok(String::new())
            }
            other => Err(TailscaleError::Failed(format!("unexpected {other:?}"))),
        }
    }
}

fn target() -> ServeTarget {
    ServeTarget {
        port: 4175,
        https_port: 443,
    }
}

fn served(port: &str, proxy: &str) -> Value {
    json!({
        "TCP": {port: {"HTTPS": true}},
        "Web": {format!("{NODE}:{port}"): {"Handlers": {"/": {"Proxy": proxy}}}},
    })
}

fn env<'a>(
    tailscale: &'a FakeTailscale,
    probe: &'a dyn Fn(u16) -> HostMode,
    home: &'a Path,
) -> ServeEnv<'a> {
    ServeEnv {
        tailscale,
        probe_host: probe,
        home,
    }
}

const REMOTE: &dyn Fn(u16) -> HostMode = &|_| HostMode::Remote;

#[test]
fn hs2_747rtd_start_serves_once_records_ownership_and_repeats_without_change() {
    let home = tempfile::tempdir().unwrap();
    let tailscale = FakeTailscale::ready();
    let env = env(&tailscale, REMOTE, home.path());

    let first = start(&env, target()).unwrap();
    assert_eq!(first["url"], format!("https://{NODE}/"));
    assert_eq!(first["changed"], true);
    assert_eq!(first["added_by_hot_sheet"], true);
    assert_eq!(
        tailscale.mutations(),
        [[
            "serve",
            "--bg",
            "--yes",
            "--https=443",
            "http://127.0.0.1:4175"
        ]]
    );
    assert!(ownership_path(home.path()).is_file());

    let again = start(&env, target()).unwrap();
    assert_eq!(again["changed"], false);
    assert_eq!(again["added_by_hot_sheet"], true);
    assert_eq!(tailscale.mutations().len(), 1, "a repeat adds nothing");

    let report = serde_json::to_value(status(&env, target()).unwrap()).unwrap();
    assert_eq!(report["url"], format!("https://{NODE}/"));
    assert_eq!(report["route"]["state"], "served");
    assert_eq!(report["route"]["added_by_hot_sheet"], true);
    assert_eq!(report["next_steps"], json!([]));
}

#[test]
fn hs2_747rtd_stop_removes_only_its_own_route_and_repeats_without_change() {
    let home = tempfile::tempdir().unwrap();
    let tailscale = FakeTailscale::ready();
    let env = env(&tailscale, REMOTE, home.path());
    start(&env, target()).unwrap();

    let stopped = stop(&env, target()).unwrap();
    assert_eq!(stopped["changed"], true);
    assert_eq!(
        tailscale.mutations().last().unwrap(),
        &["serve", "--https=443", "off"]
    );
    assert!(!ownership_path(home.path()).exists());
    assert_eq!(
        classify_route(
            &tailscale.config.borrow(),
            NODE,
            443,
            "http://127.0.0.1:4175"
        ),
        Route::Absent
    );

    let again = stop(&env, target()).unwrap();
    assert_eq!(again["changed"], false);
    assert_eq!(tailscale.mutations().len(), 2, "a repeat removes nothing");
}

#[test]
fn hs2_747rtd_an_identical_route_hot_sheet_did_not_add_is_reported_and_never_removed() {
    let home = tempfile::tempdir().unwrap();
    let tailscale = FakeTailscale::ready();
    // The manual `tailscale serve 4175` this command replaces.
    *tailscale.config.borrow_mut() = served("443", "http://127.0.0.1:4175");
    let env = env(&tailscale, REMOTE, home.path());

    let started = start(&env, target()).unwrap();
    assert_eq!(started["changed"], false);
    assert_eq!(started["added_by_hot_sheet"], false);
    let report = serde_json::to_value(status(&env, target()).unwrap()).unwrap();
    assert_eq!(report["route"]["added_by_hot_sheet"], false);
    assert_eq!(report["url"], format!("https://{NODE}/"));

    let stopped = stop(&env, target()).unwrap();
    assert_eq!(stopped["changed"], false);
    assert!(
        stopped["detail"]
            .as_str()
            .unwrap()
            .contains("tailscale serve --https=443 off")
    );
    assert!(tailscale.mutations().is_empty());
}

#[test]
fn hs2_747rtd_start_refuses_conflicting_routes_and_funnel_without_changes() {
    let cases = [
        served("443", "http://127.0.0.1:3000"),
        json!({"TCP": {"443": {"TCPForward": "127.0.0.1:22"}}}),
        json!({"TCP": {"443": {"HTTP": true}}}),
        {
            let mut config = served("443", "http://127.0.0.1:4175");
            config["Web"][format!("{NODE}:443")]["Handlers"]["/docs"] = json!({"Path": "/srv"});
            config
        },
        {
            let mut config = served("443", "http://127.0.0.1:4175");
            config["AllowFunnel"] = json!({format!("{NODE}:443"): true});
            config
        },
    ];
    for config in cases {
        let home = tempfile::tempdir().unwrap();
        let tailscale = FakeTailscale::ready();
        *tailscale.config.borrow_mut() = config.clone();
        let env = env(&tailscale, REMOTE, home.path());
        let error = start(&env, target()).unwrap_err().to_string();
        assert!(error.contains("did not change"), "{config}: {error}");
        assert!(tailscale.mutations().is_empty(), "{config}");
        assert!(!ownership_path(home.path()).exists());
        let report = serde_json::to_value(status(&env, target()).unwrap()).unwrap();
        assert_eq!(report["route"]["state"], "conflict", "{config}");
        assert_eq!(report["url"], Value::Null);
    }
    // Another HTTPS port is free and unaffected.
    let home = tempfile::tempdir().unwrap();
    let tailscale = FakeTailscale::ready();
    *tailscale.config.borrow_mut() = served("443", "http://127.0.0.1:3000");
    let env = env(&tailscale, REMOTE, home.path());
    let alternate = ServeTarget {
        port: 4175,
        https_port: 8443,
    };
    assert_eq!(
        start(&env, alternate).unwrap()["url"],
        format!("https://{NODE}:8443/")
    );
    stop(&env, alternate).unwrap();
    assert_eq!(
        classify_route(
            &tailscale.config.borrow(),
            NODE,
            443,
            "http://127.0.0.1:3000"
        ),
        Route::Served,
        "the unrelated route on 443 survives"
    );
}

#[test]
fn hs2_747rtd_start_refuses_a_local_mode_down_or_foreign_host() {
    for (mode, needle) in [
        (HostMode::Local, "trusts every local browser"),
        (HostMode::Down, "No browser host answers"),
        (HostMode::NotHotSheet, "not a Hot Sheet browser host"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let tailscale = FakeTailscale::ready();
        let probe = move |_| mode;
        let env = env(&tailscale, &probe, home.path());
        let error = start(&env, target()).unwrap_err().to_string();
        assert!(error.contains(needle), "{mode:?}: {error}");
        assert!(tailscale.mutations().is_empty());
        let report = serde_json::to_value(status(&env, target()).unwrap()).unwrap();
        assert_eq!(report["host"]["mode"], serde_json::to_value(mode).unwrap());
        assert!(
            report["next_steps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|step| step.as_str().unwrap().contains(needle))
        );
    }
}

#[test]
fn hs2_747rtd_readiness_problems_name_the_next_step() {
    let cases: [(FakeTailscale, &str); 4] = [
        (
            FakeTailscale {
                installed: false,
                ..FakeTailscale::ready()
            },
            "Install Tailscale",
        ),
        (
            FakeTailscale {
                state: "NeedsLogin",
                ..FakeTailscale::ready()
            },
            "tailscale login",
        ),
        (
            FakeTailscale {
                state: "Stopped",
                ..FakeTailscale::ready()
            },
            "tailscale up",
        ),
        (
            FakeTailscale {
                https: false,
                ..FakeTailscale::ready()
            },
            "HTTPS Certificates",
        ),
    ];
    for (tailscale, needle) in cases {
        let home = tempfile::tempdir().unwrap();
        let env = env(&tailscale, REMOTE, home.path());
        let error = start(&env, target()).unwrap_err().to_string();
        assert!(error.contains(needle), "{error}");
        assert!(tailscale.mutations().is_empty());
        let report = serde_json::to_value(status(&env, target()).unwrap()).unwrap();
        assert!(
            report["next_steps"]
                .as_array()
                .unwrap()
                .iter()
                .any(|step| step.as_str().unwrap().contains(needle)),
            "{report}"
        );
    }
}

#[test]
fn hs2_747rtd_stop_leaves_a_route_changed_after_start_and_forgets_it() {
    let home = tempfile::tempdir().unwrap();
    let tailscale = FakeTailscale::ready();
    let env = env(&tailscale, REMOTE, home.path());
    start(&env, target()).unwrap();
    // Someone points the same port elsewhere.
    *tailscale.config.borrow_mut() = served("443", "http://127.0.0.1:9999");

    let stopped = stop(&env, target()).unwrap();
    assert_eq!(stopped["changed"], false);
    assert!(
        stopped["detail"]
            .as_str()
            .unwrap()
            .contains("changed after")
    );
    assert_eq!(tailscale.mutations().len(), 1, "only the original start");
    assert!(!ownership_path(home.path()).exists());
    assert_eq!(
        classify_route(
            &tailscale.config.borrow(),
            NODE,
            443,
            "http://127.0.0.1:9999"
        ),
        Route::Served
    );
}

#[test]
fn hs2_747rtd_stop_with_tailscale_down_keeps_the_record_for_a_retry() {
    let home = tempfile::tempdir().unwrap();
    let tailscale = FakeTailscale::ready();
    start(&env(&tailscale, REMOTE, home.path()), target()).unwrap();
    let stopped_daemon = FakeTailscale {
        state: "Stopped",
        config: RefCell::new(tailscale.config.borrow().clone()),
        ..FakeTailscale::ready()
    };
    let error = stop(&env(&stopped_daemon, REMOTE, home.path()), target())
        .unwrap_err()
        .to_string();
    assert!(error.contains("tailscale up"), "{error}");
    assert!(ownership_path(home.path()).is_file());
}

#[test]
fn hs2_747rtd_start_reports_a_route_that_did_not_appear() {
    let home = tempfile::tempdir().unwrap();
    let tailscale = FakeTailscale {
        ignore_serve: true,
        ..FakeTailscale::ready()
    };
    let error = start(&env(&tailscale, REMOTE, home.path()), target())
        .unwrap_err()
        .to_string();
    assert!(error.contains("does not serve the host"), "{error}");
}

#[test]
fn hs2_747rtd_reads_the_browser_auth_stamp_of_both_hosts() {
    // `stampBrowserAuthMode` (production host) and `browserAuthModePlugin` (Vite) output.
    assert_eq!(
        browser_auth_mode(
            r#"<head><meta charset="UTF-8"><meta name="hotsheet-browser-auth" content="remote"></head>"#
        ),
        HostMode::Remote
    );
    assert_eq!(
        browser_auth_mode(r#"<META NAME='hotsheet-browser-auth' CONTENT='local' />"#),
        HostMode::Local
    );
    assert_eq!(
        browser_auth_mode(r#"<meta content="remote" name="hotsheet-browser-auth">"#),
        HostMode::Remote
    );
    assert_eq!(
        browser_auth_mode("<html><head><title>Other</title></head></html>"),
        HostMode::NotHotSheet
    );
    assert_eq!(
        browser_auth_mode(r#"<meta name="hotsheet-browser-auth" content="maybe">"#),
        HostMode::NotHotSheet
    );
}

#[test]
fn hs2_747rtd_locates_the_override_then_path() {
    let directory = tempfile::tempdir().unwrap();
    let missing_app = directory.path().join("Missing.app");
    let name = if cfg!(windows) {
        "tailscale.exe"
    } else {
        "tailscale"
    };
    assert_eq!(
        locate_tailscale(
            Some("  ".into()),
            Some(directory.path().into()),
            &missing_app
        ),
        None,
        "a blank override counts as unset"
    );
    std::fs::write(directory.path().join(name), "").unwrap();
    assert_eq!(
        locate_tailscale(None, Some(directory.path().into()), &missing_app),
        Some(directory.path().join(name))
    );
    assert_eq!(
        locate_tailscale(
            Some("/opt/ts".into()),
            Some(directory.path().into()),
            &missing_app
        ),
        Some("/opt/ts".into())
    );
}
