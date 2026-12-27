//! HS2-DRMG92: external claim backends through the shared plugin protocol.
//!
//! The first-party bridge `hs-claim-backend` runs under the real supervisor and serves the
//! same fake v1 plugin as the rest of this suite. Each case runs over JSON-RPC and
//! protobuf. The plugin path must be indistinguishable from the in-process one: the
//! conformance suite, the exact envelopes the v1 plugin receives, every answer and refusal,
//! waiting, cancelling, withdrawal of an unanswered grant, approval and the provisional
//! fallback. A bridge that dies mid-call fails closed and the next call respawns it.

#[path = "../../../test-support/workspace_bin.rs"]
pub(super) mod workspace_bin;

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use hotsheet_plugin_host::{HostConfig, PluginHost, PluginStatus};
use hotsheet_plugin_protocol::Transport as Wire;
use hotsheet_resource_claims::conformance::{self, Fixture};
use hotsheet_resource_claims::external::{self, SharedSecrets, approve};
use hotsheet_resource_claims::{
    AcquireRequest, ClaimBackend, ClaimError, Guarantee, OfflinePolicy, WaitCancel, WaitOutcome,
};
use hotsheet_ticketing::secrets::SecretStore;

use super::{
    KillOnDrop, MemorySecrets, PROMPT, Plugin, install, install_with, lease, spawn_plugin_wait,
    target, unique_namespace, until_gone,
};

const PACKAGE: &str = "claim-backends";
const WIRES: [Wire; 2] = [Wire::Json, Wire::Protobuf];

/// The approved bridge package under a supervisor that offers only `wire`.
struct Bridge {
    _root: tempfile::TempDir,
    host: Arc<PluginHost>,
}

fn bridge(plugin: &Plugin, wire: Wire) -> Bridge {
    bridge_with_backoff(plugin, wire, Duration::from_millis(50))
}

/// [`bridge`] whose supervisor waits `backoff` before it respawns a crashed bridge.
fn bridge_with_backoff(plugin: &Plugin, wire: Wire, backoff: Duration) -> Bridge {
    let root = tempfile::tempdir().expect("temp dir");
    let dir = root.path().join("plugins").join(PACKAGE);
    std::fs::create_dir_all(dir.join("bin")).expect("package dir");
    // HS2-4TCTEW: the stable snapshot, never the uplifted target path.
    let exe = workspace_bin::path("hs-claim-backend");
    let binary = dir.join("bin").join(exe.file_name().expect("exe name"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&exe, &binary).expect("link the bridge");
    #[cfg(not(unix))]
    std::fs::copy(&exe, &binary).expect("copy the bridge");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            "id = \"{PACKAGE}\"\ndisplay_name = \"Claim backends\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"claim_backend\"]\n\n[executable]\nprogram = \"bin/{}\"\n",
            binary.file_name().expect("name").to_string_lossy()
        ),
    )
    .expect("manifest");
    let mut config = HostConfig::new(plugin.home.clone(), "hotsheet-test", "0.0.0");
    config.transports = vec![wire];
    config.default_deadline = Duration::from_secs(20);
    config.shutdown_grace = Duration::from_secs(2);
    config.backoff_initial = backoff;
    config.backoff_max = backoff;
    let host = PluginHost::new(config);
    host.register(&dir).expect("register");
    host.trust_store()
        .approve(PACKAGE, &dir)
        .expect("approve the bridge");
    Bridge { _root: root, host }
}

impl Plugin {
    /// The approved v1 plugin `id`, reached through `bridge`.
    fn routed(&self, id: &str, bridge: &Bridge) -> Arc<dyn ClaimBackend> {
        approve(&self.home, id, &self.plugin_dir).unwrap();
        self.routed_with(
            id,
            bridge,
            &self.configuration(id),
            MemorySecrets::default(),
        )
    }

    fn routed_with(
        &self,
        _id: &str,
        bridge: &Bridge,
        configuration: &hotsheet_ticketing::claim_backends::BackendConfiguration,
        secrets: MemorySecrets,
    ) -> Arc<dyn ClaimBackend> {
        external::supervised_backend_with(
            &self.home,
            configuration,
            SharedSecrets(Arc::new(secrets)),
            bridge.host.clone(),
            PACKAGE,
        )
        .unwrap_or_else(|e| panic!("{e}"))
    }
}

fn outcome<T>(result: Result<T, ClaimError>, ok: impl FnOnce(T) -> String) -> String {
    match result {
        Ok(value) => ok(value),
        Err(error) => match error.holder() {
            Some(holder) => format!("{} holder fence {}", error.code(), holder.fencing_token),
            None => error.code().to_owned(),
        },
    }
}

/// One scripted session: every operation, answer and refusal, without random ids.
pub(super) fn script(backend: &dyn ClaimBackend) -> Vec<String> {
    let vm = target("vms/one");
    let mut seen = Vec::new();
    let mut request = AcquireRequest::new(Duration::from_secs(60));
    request
        .metadata
        .insert("owner".into(), "plain:build".into());
    let grant = backend.acquire(&vm, &request).unwrap();
    let fence = grant.claim.fencing_token;
    seen.push(format!(
        "granted fence {fence} {:?} {:?}",
        grant.claim.guarantee, grant.claim.metadata
    ));
    seen.push(outcome(backend.acquire(&vm, &lease(60)), |_| {
        "granted".into()
    }));
    seen.push(outcome(backend.get(&vm), |claim| {
        format!("{:?}", claim.map(|c| (c.fencing_token, c.metadata)))
    }));
    seen.push(outcome(
        backend.list(&hotsheet_resource_claims::Namespace::parse("vms").unwrap()),
        |claims| {
            format!(
                "{:?}",
                claims.iter().map(|c| &c.resource).collect::<Vec<_>>()
            )
        },
    ));
    seen.push(outcome(backend.namespaces(), |names| format!("{names:?}")));
    seen.push(outcome(
        backend.renew(grant.renewal_token.expose(), Duration::from_secs(90)),
        |claim| format!("renewed fence {}", claim.fencing_token),
    ));
    seen.push(outcome(backend.verify_fencing(&vm, fence), |()| {
        "live".into()
    }));
    seen.push(outcome(backend.verify_fencing(&vm, fence + 5), |()| {
        "live".into()
    }));
    seen.push(outcome(backend.wait_free(&vm, Duration::ZERO), |outcome| {
        format!("{outcome:?}").chars().take(8).collect()
    }));
    seen.push(outcome(
        backend.release(grant.renewal_token.expose()),
        |claim| format!("released fence {}", claim.fencing_token),
    ));
    seen.push(outcome(backend.get(&vm), |claim| format!("{claim:?}")));
    seen.push(outcome(
        backend.renew(grant.renewal_token.expose(), Duration::from_secs(60)),
        |_| "renewed".into(),
    ));
    let next = backend.acquire(&vm, &lease(60)).unwrap();
    seen.push(format!("granted fence {}", next.claim.fencing_token));
    seen.push(outcome(backend.verify_fencing(&vm, fence), |()| {
        "live".into()
    }));
    seen.push(outcome(
        backend.release(next.renewal_token.expose()),
        |claim| format!("released fence {}", claim.fencing_token),
    ));
    seen
}

/// The envelopes the v1 plugin read, with the per-run ids and paths replaced.
pub(super) fn envelopes(plugin: &Plugin) -> Vec<Value> {
    plugin
        .runs()
        .iter()
        .map(|run| {
            let mut envelope: Value = serde_json::from_str(run["stdin"].as_str().unwrap()).unwrap();
            for key in ["claim_id", "token_digest"] {
                if envelope["request"].get(key).is_some() {
                    envelope["request"][key] = json!("<minted>");
                }
            }
            envelope["settings"]["state_dir"] = json!("<state>");
            envelope
        })
        .collect()
}

#[test]
fn hs2_drmg92_the_bridge_passes_the_conformance_suite_over_both_transports() {
    for wire in WIRES {
        for wait in ["none", "blocking"] {
            let plugin = install("fake", wait, 20);
            let bridge = bridge(&plugin, wire);
            let backend = plugin.routed("fake", &bridge);
            conformance::run(&Fixture {
                backend: backend.as_ref(),
                namespace: unique_namespace("conf"),
                advance: &std::thread::sleep,
                short_lease: Duration::from_millis(900),
            });
            assert!(
                matches!(
                    bridge.host.status(PACKAGE),
                    Some(PluginStatus::Running { transport, .. }) if transport == wire
                ),
                "{wire:?}: one long-lived bridge process served the suite"
            );
        }
    }
}

#[test]
fn hs2_drmg92_the_plugin_path_matches_the_in_process_path_exactly() {
    let local = install("fake", "none", 20);
    let expected_answers = script(local.approved_backend("fake").as_ref());
    let expected_envelopes = envelopes(&local);
    assert!(expected_envelopes.len() > 10, "{expected_envelopes:?}");
    for wire in WIRES {
        let plugin = install("fake", "none", 20);
        let bridge = bridge(&plugin, wire);
        let answers = script(plugin.routed("fake", &bridge).as_ref());
        assert_eq!(answers, expected_answers, "{wire:?}: the same answers");
        assert_eq!(
            envelopes(&plugin),
            expected_envelopes,
            "{wire:?}: the v1 plugin read the same envelopes"
        );
    }
}

#[test]
fn hs2_drmg92_a_blocking_wait_is_one_invocation_woken_by_a_release() {
    for wire in WIRES {
        let plugin = install("fake", "blocking", 20);
        let bridge = bridge(&plugin, wire);
        let backend = plugin.routed("fake", &bridge);
        let held = backend.acquire(&target("vms/one"), &lease(60)).unwrap();
        let before = plugin.ops().len();
        let started = Instant::now();
        let grant = std::thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                backend.acquire_wait(&target("vms/one"), &lease(60), Duration::from_secs(20))
            });
            plugin.until_running("wait", 1);
            backend.release(held.renewal_token.expose()).unwrap();
            waiter.join().unwrap()
        })
        .unwrap();
        assert!(started.elapsed() < Duration::from_secs(15), "{wire:?}");
        let ops = plugin.ops()[before..].to_vec();
        assert_eq!(
            ops.iter().filter(|op| *op == "wait").count(),
            1,
            "{wire:?}: {ops:?}"
        );
        // A wait that times out names the holder.
        match backend.acquire_wait(&target("vms/one"), &lease(60), Duration::from_millis(300)) {
            Err(ClaimError::WaitTimedOut { holder }) => {
                assert_eq!(holder.claim_id, grant.claim.claim_id, "{wire:?}");
            }
            other => panic!("{wire:?}: expected wait_timeout, got {other:?}"),
        }
        backend.release(grant.renewal_token.expose()).unwrap();
    }
}

#[test]
fn hs2_drmg92_a_cancelled_wait_stops_the_v1_process_through_the_bridge() {
    for wire in WIRES {
        let plugin = install("fake", "blocking", 20);
        let bridge = bridge(&plugin, wire);
        let backend = plugin.routed("fake", &bridge);
        let held = backend.acquire(&target("vms/one"), &lease(60)).unwrap();
        let cancel = WaitCancel::new();
        let parked = spawn_plugin_wait(&backend, &cancel);
        let pid = plugin.until_running("wait", 1);
        let _guard = KillOnDrop(pid);
        let before = plugin.ops().len();

        let began = Instant::now();
        cancel.cancel();
        let error = parked.recv_timeout(PROMPT).unwrap().unwrap_err();
        assert!(began.elapsed() < PROMPT, "{wire:?}: {:?}", began.elapsed());
        assert_eq!(error.code(), "interrupted", "{wire:?}");
        assert_eq!(cancel.registered(), 0, "{wire:?}: the waker was dropped");
        // `$/cancel` reached the bridge, which stopped the v1 wait process.
        assert!(
            until_gone(pid),
            "{wire:?}: the wait process {pid} was stopped"
        );

        backend.release(held.renewal_token.expose()).unwrap();
        assert_eq!(plugin.ops()[before..], ["release"], "{wire:?}");
        assert!(backend.get(&target("vms/one")).unwrap().is_none());

        // Cancelled before it starts: nothing runs.
        let before = plugin.ops().len();
        let error = backend
            .wait_free_cancellable(&target("vms/one"), Duration::from_secs(120), &cancel)
            .unwrap_err();
        assert_eq!(error.code(), "interrupted");
        assert_eq!(plugin.ops().len(), before, "{wire:?}");

        // The same bridge process waits again and a release wakes it.
        let held = backend.acquire(&target("vms/one"), &lease(60)).unwrap();
        let again = spawn_plugin_wait(&backend, &WaitCancel::new());
        plugin.until_running("wait", 2);
        backend.release(held.renewal_token.expose()).unwrap();
        assert_eq!(
            again
                .recv_timeout(Duration::from_secs(20))
                .unwrap()
                .unwrap(),
            WaitOutcome::Free,
            "{wire:?}"
        );
    }
}

#[test]
fn hs2_drmg92_refused_and_unanswered_grants_are_withdrawn_through_the_plugin() {
    for wire in WIRES {
        let plugin = install("fake", "none", 20);
        let bridge = bridge(&plugin, wire);
        let backend = plugin.routed("fake", &bridge);
        for (mode, code, needle) in [
            ("fencing_zero", "invalid", "was released"),
            ("wrong_claim", "invalid", "was released"),
            ("granted_then_crash", "backend_unreachable", "was released"),
            ("garbage", "backend_unreachable", "without a result"),
            ("crash", "backend_unreachable", "exited with 3"),
            (
                "ok_but_failed_exit",
                "backend_unreachable",
                "reported success but exited",
            ),
        ] {
            plugin.mode(mode);
            let vm = target(&format!("vms/w-{}", mode.replace('_', "-")));
            let error = backend.acquire(&vm, &lease(3600)).expect_err(mode);
            assert_eq!(error.code(), code, "{wire:?} {mode}: {error}");
            assert!(
                error.to_string().contains(needle),
                "{wire:?} {mode}: {error}"
            );
            plugin.mode("");
            assert_eq!(backend.get(&vm).unwrap(), None, "{wire:?} {mode}: free");
        }
        // An answered refusal took nothing and releases nothing.
        let held = target("vms/w-held");
        let holder = backend.acquire(&held, &lease(60)).unwrap();
        let before = plugin.ops().len();
        assert_eq!(
            backend.acquire(&held, &lease(60)).unwrap_err().code(),
            "held_by"
        );
        assert_eq!(plugin.ops()[before..], ["acquire"], "{wire:?}");
        backend.release(holder.renewal_token.expose()).unwrap();
    }
}

#[test]
fn hs2_drmg92_a_v1_timeout_is_stopped_and_reported_by_the_bridge() {
    let plugin = install("fake", "none", 1);
    let bridge = bridge(&plugin, Wire::Protobuf);
    let backend = plugin.routed("fake", &bridge);
    plugin.mode("hang");
    let started = Instant::now();
    let error = backend.get(&target("vms/one")).unwrap_err();
    assert_eq!(error.code(), "backend_unreachable");
    assert!(
        error.to_string().contains("did not finish within 1s"),
        "{error}"
    );
    assert!(started.elapsed() < Duration::from_secs(30));
    let pid = plugin.until_running("get", 1);
    assert!(until_gone(pid), "the hung v1 run {pid} was stopped");
    // The bridge itself is still the same healthy process.
    plugin.mode("");
    assert!(backend.get(&target("vms/one")).unwrap().is_none());
}

/// A bridge killed mid-call fails the call closed (no answer, so the possibly-granted claim
/// is withdrawn or reported as possibly held), the supervisor respawns it, and claims held
/// before the crash renew and release through the new process.
#[cfg(unix)]
// HS2-DRMG92: kills the bridge by pid; supervisor crash handling on Windows is covered by hotsheet-plugin-host's own suite.
#[test]
fn hs2_drmg92_a_crashed_bridge_fails_closed_and_the_next_call_replays_on_a_new_process() {
    for wire in WIRES {
        let plugin = install("fake", "none", 60);
        // Long enough that the withdrawal right after the crash meets the backoff.
        let bridge = bridge_with_backoff(&plugin, wire, Duration::from_secs(1));
        let backend = plugin.routed("fake", &bridge);
        let before_crash = backend.acquire(&target("vms/kept"), &lease(600)).unwrap();
        let Some(PluginStatus::Running { pid: first, .. }) = bridge.host.status(PACKAGE) else {
            panic!("{wire:?}: the bridge is running");
        };

        // The mode stays `hang` until the call has failed: the fake reads it after it logs
        // the run, so changing it earlier could let the acquire land.
        plugin.mode("hang");
        let (done, result) = std::sync::mpsc::channel();
        let racing = backend.clone();
        std::thread::spawn(move || {
            let _ = done.send(racing.acquire(&target("vms/lost"), &lease(600)));
        });
        let hung = plugin.until_running("acquire", 2);
        let _hung = KillOnDrop(hung);
        let began = Instant::now();
        assert!(
            std::process::Command::new("kill")
                .args(["-9", &first.to_string()])
                .status()
                .unwrap()
                .success()
        );
        let error = result.recv_timeout(PROMPT).unwrap().unwrap_err();
        assert!(began.elapsed() < PROMPT, "{wire:?}: failed at once");
        assert_eq!(error.code(), "backend_unreachable", "{wire:?}: {error}");
        // HS2-Q9HWQC: no answer was read, and the withdrawal met the backoff, so the
        // failure says a claim may remain rather than implying nothing changed.
        assert!(
            error.to_string().contains("may have taken a claim"),
            "{wire:?}: {error}"
        );
        plugin.mode("");

        assert!(
            bridge
                .host
                .wait_for_status(PACKAGE, PROMPT, |status| !matches!(
                    status,
                    PluginStatus::BackingOff { .. }
                )),
            "{wire:?}: the backoff ends"
        );
        // Replay: the same operation on a fresh process, and the earlier claim lives on.
        let replayed = backend.acquire(&target("vms/lost"), &lease(60)).unwrap();
        let Some(PluginStatus::Running { pid: second, .. }) = bridge.host.status(PACKAGE) else {
            panic!("{wire:?}: respawned");
        };
        assert_ne!(first, second, "{wire:?}: a new bridge process");
        assert!(!super::process_alive(first));
        backend
            .renew(before_crash.renewal_token.expose(), Duration::from_secs(60))
            .unwrap();
        backend
            .release(before_crash.renewal_token.expose())
            .unwrap();
        backend.release(replayed.renewal_token.expose()).unwrap();
        assert!(backend.get(&target("vms/kept")).unwrap().is_none());
    }
}

#[test]
fn hs2_drmg92_an_edited_v1_plugin_is_refused_on_the_plugin_path_without_running() {
    let plugin = install("fake", "none", 20);
    let bridge = bridge(&plugin, Wire::Json);
    let backend = plugin.routed("fake", &bridge);
    backend.acquire(&target("vms/one"), &lease(60)).unwrap();
    let runs = plugin.runs().len();
    std::fs::write(plugin.plugin_dir.join("helper.sh"), "echo changed\n").unwrap();
    let refused = backend.get(&target("vms/one")).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("changed since it was approved"),
        "{refused}"
    );
    assert_eq!(plugin.runs().len(), runs, "edited code never runs");
    approve(&plugin.home, "fake", &plugin.plugin_dir).unwrap();
    assert!(backend.get(&target("vms/one")).unwrap().is_some());
}

#[test]
fn hs2_drmg92_secrets_reach_only_the_v1_stdin_through_the_bridge() {
    let plugin = install_with("fake", "none", 20, true);
    let bridge = bridge(&plugin, Wire::Protobuf);
    approve(&plugin.home, "fake", &plugin.plugin_dir).unwrap();
    let secret = "synthetic-secret-value-456";
    let secrets = MemorySecrets::default();
    secrets
        .set(&external::secret_account("fake", "token"), secret)
        .unwrap();
    let backend = plugin.routed_with("fake", &bridge, &plugin.configuration("fake"), secrets);
    let grant = backend.acquire(&target("vms/one"), &lease(60)).unwrap();
    let run = &plugin.runs()[0];
    let stdin = run["stdin"].as_str().unwrap();
    assert!(stdin.contains(secret), "the v1 envelope carries it");
    assert!(
        !stdin.contains(grant.renewal_token.expose()),
        "only a digest"
    );
    assert!(!run["args"].to_string().contains(secret), "argv must not");
    assert!(!run["env"].to_string().contains(secret), "env must not");
}

#[test]
fn hs2_drmg92_a_provisional_claim_promotes_through_the_plugin_path() {
    let plugin = install_with("fake", "none", 20, false);
    let bridge = bridge(&plugin, Wire::Json);
    approve(&plugin.home, "fake", &plugin.plugin_dir).unwrap();
    let mut configuration = plugin.configuration("fake");
    configuration.offline = OfflinePolicy::Provisional;
    let backend = plugin.routed_with("fake", &bridge, &configuration, MemorySecrets::default());
    let vm = target("vms/nyx-routed");
    plugin.mode("offline");
    let grant = backend.acquire(&vm, &lease(60)).unwrap();
    assert_eq!(grant.claim.guarantee, Guarantee::AdvisoryOnly);
    plugin.mode("");
    let promoted = backend
        .renew(grant.renewal_token.expose(), Duration::from_secs(60))
        .unwrap();
    assert_eq!(promoted.claim_id, grant.claim.claim_id);
    assert_eq!(promoted.guarantee, Guarantee::ExclusiveWithFencing);
    backend.release(grant.renewal_token.expose()).unwrap();
    assert_eq!(backend.get(&vm).unwrap(), None);
}
