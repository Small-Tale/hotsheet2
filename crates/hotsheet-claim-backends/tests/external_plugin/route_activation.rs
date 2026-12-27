//! HS2-EPAEFN: route activation for external claim backends. A backend built with the
//! packaged `claim-backends` route runs each operation through `hs-claim-backend` only while
//! the package's exact bytes match a machine approval and the bridge answers its handshake;
//! before approval, after the package changes, once its executable is gone or while it
//! will not start, the same v1 command runs in process. Either way the v1 plugin reads the
//! same envelopes and the host gives the same answers. Leases, compare-and-swap renewal,
//! expiry, stale-token refusal, concurrent acquirers and crash replay hold over the routed
//! path, against the in-process path and mixed with it. On Unix a v1 run never outlives a
//! bridge that dies or is stopped. Runs over JSON-RPC and protobuf; synthetic data only.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

use serde_json::Value;

use hotsheet_claim_backends::runner::BRIDGE_ONLY_ENV;
use hotsheet_plugin_host::{HostConfig, PLUGIN_DATA_DIR, PluginStatus};
use hotsheet_plugin_protocol::Transport as Wire;
use hotsheet_resource_claims::conformance::{self, Fixture};
use hotsheet_resource_claims::external::{self, ClaimBackendRoute, SharedSecrets, approve};
use hotsheet_resource_claims::{ClaimBackend, ClaimError};

use super::plugin_route::{envelopes, script, workspace_bin};
#[cfg(unix)]
use super::{KillOnDrop, PROMPT};
use super::{MemorySecrets, Plugin, install, lease, target, unique_namespace};

const PACKAGE: &str = "claim-backends";
const WIRES: [Wire; 2] = [Wire::Json, Wire::Protobuf];

/// A packaged `claim-backends` tree, as `scripts/stage-headless.mjs` lays it out, holding
/// the bundled manifest and a copy of the real `hs-claim-backend`.
struct Package {
    _root: tempfile::TempDir,
    /// `share/hotsheet2/claim-backends`.
    tree: PathBuf,
    dir: PathBuf,
    program: PathBuf,
}

fn package() -> Package {
    let root = tempfile::tempdir().expect("temp dir");
    let canonical = hotsheet_sync::paths::canonicalize(root.path()).expect("canonical root");
    let tree = canonical.join("prefix/share/hotsheet2/claim-backends");
    let dir = tree.join(PACKAGE);
    std::fs::create_dir_all(dir.join("bin")).expect("package bin");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("bundled/claim-backends/manifest.toml"),
        dir.join("manifest.toml"),
    )
    .expect("stage manifest");
    // HS2-4TCTEW: the stable snapshot, copied so the package holds its own bytes.
    let exe = workspace_bin::path("hs-claim-backend");
    let program = dir.join("bin").join(exe.file_name().expect("exe name"));
    std::fs::copy(&exe, &program).expect("stage hs-claim-backend");
    Package {
        _root: root,
        tree,
        dir,
        program,
    }
}

fn route(plugin: &Plugin, package: &Package, wire: Wire, backoff: Duration) -> ClaimBackendRoute {
    let mut config = HostConfig::new(plugin.home.clone(), "hotsheet-test", "0.0.0");
    config.transports = vec![wire];
    config.default_deadline = Duration::from_secs(20);
    config.shutdown_grace = Duration::from_secs(2);
    config.backoff_initial = backoff;
    config.backoff_max = backoff;
    ClaimBackendRoute::owned(config, &package.tree).expect("packaged claim backends")
}

impl Plugin {
    /// The approved v1 plugin `id` through `route` (the resolver `backend_for` uses).
    fn through(&self, id: &str, route: &ClaimBackendRoute) -> Arc<dyn ClaimBackend> {
        approve(&self.home, id, &self.plugin_dir).unwrap();
        external::routed_backend_with(
            &self.home,
            &self.configuration(id),
            SharedSecrets(Arc::new(MemorySecrets::default())),
            Some(route.clone()),
        )
        .unwrap_or_else(|e| panic!("{e}"))
    }

    fn bridged(&self) -> bool {
        self.home.join(PLUGIN_DATA_DIR).join(PACKAGE).exists()
    }

    /// Forget that the bridge ran, and every claim and run so far.
    fn reset_proof(&self) {
        let data = self.home.join(PLUGIN_DATA_DIR).join(PACKAGE);
        if data.exists() {
            std::fs::remove_dir_all(data).expect("reset the proof marker");
        }
        // A fresh backend each phase, so its fencing counter starts again.
        for file in ["runs.log", "state.json"] {
            let _ = std::fs::remove_file(self.state_dir.join(file));
        }
    }

    /// The parent process id of each v1 run so far.
    fn run_parents(&self) -> Vec<u32> {
        self.runs()
            .iter()
            .filter_map(|run| run["ppid"].as_u64())
            .map(|pid| u32::try_from(pid).unwrap())
            .collect()
    }
}

fn running_pid(route: &ClaimBackendRoute) -> Option<u32> {
    match route.host().status(PACKAGE) {
        Some(PluginStatus::Running { pid, .. }) => Some(pid),
        _ => None,
    }
}

/// The in-process answers and envelopes of the DRMG92 script.
fn native_script() -> (Vec<String>, Vec<Value>) {
    let local = install("fake", "none", 20);
    let answers = script(local.approved_backend("fake").as_ref());
    (answers, envelopes(&local))
}

#[test]
fn hs2_epaefn_operations_route_through_the_package_only_while_approved() {
    let (native_answers, native_envelopes) = native_script();
    for wire in WIRES {
        let plugin = install("fake", "none", 20);
        let package = package();
        let route = route(&plugin, &package, wire, Duration::from_millis(50));
        let backend = plugin.through("fake", &route);

        // Discovered but not approved: in process, and the bridge never starts.
        assert_eq!(script(backend.as_ref()), native_answers, "{wire:?}");
        assert_eq!(envelopes(&plugin), native_envelopes, "{wire:?}");
        assert!(
            !plugin.bridged(),
            "{wire:?}: the unapproved package is unused"
        );
        assert!(running_pid(&route).is_none());

        // Approved: the same answers and envelopes, now through one long-lived bridge.
        plugin.reset_proof();
        route
            .host()
            .trust_store()
            .approve(PACKAGE, &package.dir)
            .expect("approve");
        assert_eq!(script(backend.as_ref()), native_answers, "{wire:?}");
        assert_eq!(envelopes(&plugin), native_envelopes, "{wire:?}");
        assert!(plugin.bridged(), "{wire:?}: the approved package ran");
        let bridge = running_pid(&route).expect("the bridge is running");
        assert!(
            plugin.run_parents().iter().all(|parent| *parent == bridge),
            "{wire:?}: every v1 run was the bridge's"
        );

        // Changed bytes no longer match the approval: back in process, nothing restarts it.
        route.host().shutdown_all();
        let route = self::route(&plugin, &package, wire, Duration::from_millis(50));
        let backend = plugin.through("fake", &route);
        plugin.reset_proof();
        let manifest = package.dir.join("manifest.toml");
        let mut text = std::fs::read_to_string(&manifest).expect("manifest");
        text.push_str("# synthetic change\n");
        std::fs::write(&manifest, text).expect("change manifest");
        assert_eq!(script(backend.as_ref()), native_answers, "{wire:?}");
        assert!(!plugin.bridged(), "{wire:?}: a changed package is refused");
        let me = std::process::id();
        assert!(plugin.run_parents().iter().all(|parent| *parent == me));

        // A package without its executable is not runnable either.
        route
            .host()
            .trust_store()
            .approve(PACKAGE, &package.dir)
            .expect("approve the change");
        std::fs::remove_file(&package.program).expect("remove hs-claim-backend");
        plugin.reset_proof();
        assert_eq!(script(backend.as_ref()), native_answers, "{wire:?}");
        assert!(!plugin.bridged(), "{wire:?}: nothing started the bridge");
    }
}

/// A package that is approved but will not start (here an executable that is not a
/// program) is "not answering": every operation runs in process, with the same answers.
#[test]
fn hs2_epaefn_a_package_that_will_not_start_falls_back_in_process() {
    let (native_answers, _) = native_script();
    let plugin = install("fake", "none", 20);
    let package = package();
    std::fs::write(&package.program, "not a program\n").expect("break the bridge");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&package.program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let route = route(&plugin, &package, Wire::Json, Duration::from_millis(50));
    route
        .host()
        .trust_store()
        .approve(PACKAGE, &package.dir)
        .expect("approve");
    let backend = plugin.through("fake", &route);
    assert_eq!(script(backend.as_ref()), native_answers);
    assert!(running_pid(&route).is_none(), "the bridge never ran");
    let me = std::process::id();
    assert!(plugin.run_parents().iter().all(|parent| *parent == me));
}

#[test]
fn hs2_epaefn_the_routed_resolver_passes_the_conformance_suite() {
    for wire in WIRES {
        for wait in ["none", "blocking"] {
            let plugin = install("fake", wait, 20);
            let package = package();
            let route = route(&plugin, &package, wire, Duration::from_millis(50));
            route
                .host()
                .trust_store()
                .approve(PACKAGE, &package.dir)
                .expect("approve");
            let backend = plugin.through("fake", &route);
            conformance::run(&Fixture {
                backend: backend.as_ref(),
                namespace: unique_namespace("routed"),
                advance: &std::thread::sleep,
                short_lease: Duration::from_millis(900),
            });
            let bridge = running_pid(&route).expect("the bridge served the suite");
            assert!(
                plugin.run_parents().iter().all(|parent| *parent == bridge),
                "{wire:?}/{wait}: every v1 run was the bridge's"
            );
        }
    }
}

/// The routed and in-process paths are the same backend: claims taken on one renew,
/// conflict and release on the other, and racing acquirers on both have one winner.
#[test]
fn hs2_epaefn_routed_and_in_process_claims_share_one_lease_table() {
    for wire in WIRES {
        let plugin = install("fake", "none", 20);
        let package = package();
        let route = route(&plugin, &package, wire, Duration::from_millis(50));
        route
            .host()
            .trust_store()
            .approve(PACKAGE, &package.dir)
            .expect("approve");
        let routed = plugin.through("fake", &route);
        let native = plugin.approved_backend("fake");
        let vm = target("vms/shared");

        // Routed grant, in-process conflict, compare-and-swap renewal and release.
        let grant = routed.acquire(&vm, &lease(60)).unwrap();
        let conflict = native.acquire(&vm, &lease(60)).unwrap_err();
        assert_eq!(conflict.code(), "held_by", "{wire:?}");
        assert_eq!(
            conflict.holder().map(|h| h.fencing_token),
            Some(grant.claim.fencing_token)
        );
        let renewed = native
            .renew(grant.renewal_token.expose(), Duration::from_secs(120))
            .unwrap();
        assert_eq!(renewed.fencing_token, grant.claim.fencing_token);
        assert!(renewed.expires_at_ms > grant.claim.expires_at_ms);
        native.release(grant.renewal_token.expose()).unwrap();
        // A released token is stale on either path.
        for backend in [&routed, &native] {
            let stale = backend
                .renew(grant.renewal_token.expose(), Duration::from_secs(60))
                .unwrap_err();
            assert_eq!(stale.code(), "token_invalid", "{wire:?}: {stale}");
        }
        // An expired lease frees the resource for the other path, with a larger fence.
        let short = native
            .acquire(
                &vm,
                &hotsheet_resource_claims::AcquireRequest::new(Duration::from_millis(900)),
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(1_000));
        assert!(routed.get(&vm).unwrap().is_none(), "{wire:?}: expired");
        let after = routed.acquire(&vm, &lease(60)).unwrap();
        assert!(after.claim.fencing_token > short.claim.fencing_token);
        let late = native
            .renew(short.renewal_token.expose(), Duration::from_secs(60))
            .unwrap_err();
        assert!(
            ["token_invalid", "expired", "not_holder"].contains(&late.code()),
            "{wire:?}: {late}"
        );
        routed.release(after.renewal_token.expose()).unwrap();

        // Racing acquirers on both paths: exactly one grant.
        let race = target("vms/race");
        let results: Vec<Result<_, ClaimError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..6)
                .map(|n| {
                    let backend = if n % 2 == 0 { &routed } else { &native };
                    let race = race.clone();
                    scope.spawn(move || backend.acquire(&race, &lease(60)))
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let winners: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
        assert_eq!(winners.len(), 1, "{wire:?}: {results:?}");
        for refused in results.iter().filter_map(|r| r.as_ref().err()) {
            assert_eq!(refused.code(), "held_by", "{wire:?}: {refused}");
        }
        routed.release(winners[0].renewal_token.expose()).unwrap();
    }
}

/// A v1 run under the bridge reads the host's environment exactly as an in-process run
/// does, without the variables the supervisor sets for the bridge itself.
#[test]
fn hs2_epaefn_a_v1_run_under_the_bridge_sees_the_host_environment() {
    let names = |plugin: &Plugin| -> Vec<String> {
        let runs = plugin.runs();
        let mut names: Vec<String> = runs[0]["env"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                let entry = entry.as_str().unwrap();
                entry.split_once('=').map_or(entry, |(k, _)| k).to_owned()
            })
            .collect();
        names.sort();
        names
    };
    let local = install("fake", "none", 20);
    local
        .approved_backend("fake")
        .get(&target("vms/env"))
        .unwrap();
    let expected = names(&local);
    for wire in WIRES {
        let plugin = install("fake", "none", 20);
        let package = package();
        let route = route(&plugin, &package, wire, Duration::from_millis(50));
        route
            .host()
            .trust_store()
            .approve(PACKAGE, &package.dir)
            .expect("approve");
        plugin
            .through("fake", &route)
            .get(&target("vms/env"))
            .unwrap();
        assert!(plugin.bridged());
        let seen = names(&plugin);
        for name in BRIDGE_ONLY_ENV {
            assert!(!seen.iter().any(|n| n == name), "{wire:?}: {name} leaked");
        }
        assert_eq!(
            seen, expected,
            "{wire:?}: the same environment as in process"
        );
    }
}

/// A bridge killed mid-call fails that call closed. While its restart backs off, the
/// next operations (including the withdrawal of the unanswered grant) run in process;
/// then a new bridge serves them, and claims taken before the crash renew and release.
/// On Unix the hung v1 run the dead bridge started is ended with it.
#[cfg(unix)]
// HS2-EPAEFN: kills the bridge by pid; Windows ends v1 run trees through their job objects.
#[test]
fn hs2_epaefn_a_crashed_bridge_fails_closed_ends_its_v1_runs_and_replays() {
    for wire in WIRES {
        let plugin = install("fake", "none", 60);
        let package = package();
        let route = route(&plugin, &package, wire, Duration::from_secs(2));
        route
            .host()
            .trust_store()
            .approve(PACKAGE, &package.dir)
            .expect("approve");
        let backend = plugin.through("fake", &route);
        let before_crash = backend.acquire(&target("vms/kept"), &lease(600)).unwrap();
        let first = running_pid(&route).expect("the bridge is running");

        plugin.mode("forks");
        let (done, result) = std::sync::mpsc::channel();
        let racing = backend.clone();
        std::thread::spawn(move || {
            let _ = done.send(racing.acquire(&target("vms/lost"), &lease(600)));
        });
        let hung = plugin.until_running("acquire", 2);
        let _hung = KillOnDrop(hung);
        let grandchild = until_grandchild(&plugin);
        let _grandchild = KillOnDrop(grandchild);
        // The v1 run has read its mode; the withdrawal after the failure runs in process
        // and must answer at once.
        plugin.mode("");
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
        assert!(super::until_gone(hung), "{wire:?}: the v1 run ended");
        assert!(
            super::until_gone(grandchild),
            "{wire:?}: the v1 run's own child ended"
        );

        // While the restart backs off, operations run in process.
        assert!(matches!(
            route.host().status(PACKAGE),
            Some(PluginStatus::BackingOff { .. })
        ));
        let me = std::process::id();
        let before = plugin.runs().len();
        backend
            .renew(before_crash.renewal_token.expose(), Duration::from_secs(60))
            .unwrap();
        let runs = plugin.run_parents();
        assert_eq!(runs.len(), before + 1);
        assert_eq!(runs.last(), Some(&me), "{wire:?}: renewed in process");

        // After the backoff a new bridge serves the replay, and the old claim lives on.
        assert!(
            route
                .host()
                .wait_for_status(PACKAGE, PROMPT, |status| !matches!(
                    status,
                    PluginStatus::BackingOff { .. }
                )),
            "{wire:?}: the backoff ends"
        );
        let replayed = backend.acquire(&target("vms/lost"), &lease(60)).unwrap();
        let second = running_pid(&route).expect("respawned");
        assert_ne!(first, second, "{wire:?}: a new bridge process");
        assert_eq!(plugin.run_parents().last(), Some(&second));
        backend
            .release(before_crash.renewal_token.expose())
            .unwrap();
        backend.release(replayed.renewal_token.expose()).unwrap();
        assert!(backend.get(&target("vms/kept")).unwrap().is_none());
    }
}

/// Stopping the bridge (the host closes its input) ends a v1 run still in flight.
#[cfg(unix)]
// HS2-EPAEFN: Unix process groups; Windows ends v1 run trees through their job objects.
#[test]
fn hs2_epaefn_a_stopped_bridge_ends_its_v1_run_tree() {
    let plugin = install("fake", "none", 60);
    let package = package();
    let route = route(&plugin, &package, Wire::Protobuf, Duration::from_millis(50));
    route
        .host()
        .trust_store()
        .approve(PACKAGE, &package.dir)
        .expect("approve");
    let backend = plugin.through("fake", &route);
    plugin.mode("forks");
    let racing = backend.clone();
    let call = std::thread::spawn(move || racing.get(&target("vms/stopped")).map(|_| ()));
    let hung = plugin.until_running("get", 1);
    let _hung = KillOnDrop(hung);
    let grandchild = until_grandchild(&plugin);
    let _grandchild = KillOnDrop(grandchild);
    route.host().shutdown_all();
    assert!(super::until_gone(hung), "the v1 run ended with the bridge");
    assert!(super::until_gone(grandchild), "and so did its child");
    let error = call.join().unwrap().unwrap_err();
    assert_eq!(error.code(), "backend_unreachable", "{error}");
}

/// The pid the `forks` mode's child recorded.
#[cfg(unix)]
fn until_grandchild(plugin: &Plugin) -> u32 {
    let file = plugin.state_dir.join("grandchild.pid");
    let started = Instant::now();
    loop {
        if let Some(pid) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| text.trim().parse().ok())
        {
            let _ = std::fs::remove_file(&file);
            return pid;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "no grandchild");
        std::thread::yield_now();
    }
}

/// The shared resolver every surface uses (`resolve`, through `backend_for`) takes the
/// lifetime route installed for its machine home, as the server installs its own; the
/// route is held weakly, so once its supervisor is gone the resolver runs in process.
#[test]
fn hs2_epaefn_the_shared_resolver_uses_the_lifetime_route_for_its_home() {
    use hotsheet_resource_claims::{Namespace, resolve};
    use hotsheet_ticketing::claim_backends::Scope;
    // No secret setting: the shared resolver would read the (denied) native store.
    let plugin = super::install_with("fake", "none", 20, false);
    Scope::Machine {
        home: plugin.home.clone(),
    }
    .update(|r| {
        r.upsert_configuration(plugin.configuration("fake"))?;
        r.bind_namespace("vms", "fake");
        Ok(())
    })
    .unwrap();
    approve(&plugin.home, "fake", &plugin.plugin_dir).unwrap();
    let package = package();
    let vms = Namespace::parse("vms").unwrap();
    {
        let route = route(&plugin, &package, Wire::Protobuf, Duration::from_millis(50));
        route
            .host()
            .trust_store()
            .approve(PACKAGE, &package.dir)
            .expect("approve");
        external::install_lifetime_route(&plugin.home, &route);
        let resolved = resolve(&plugin.home, None, &vms).unwrap();
        let grant = resolved
            .backend
            .acquire(&target("vms/one"), &lease(60))
            .unwrap();
        let bridge = running_pid(&route).expect("the lifetime supervisor ran it");
        assert!(plugin.bridged());
        #[cfg(unix)]
        assert_eq!(plugin.run_parents(), vec![bridge]);
        let _ = bridge;
        resolved
            .backend
            .release(grant.renewal_token.expose())
            .unwrap();
    }
    // The route's supervisor is gone (an owned route stops it on drop).
    plugin.reset_proof();
    let resolved = resolve(&plugin.home, None, &vms).unwrap();
    resolved
        .backend
        .acquire(&target("vms/one"), &lease(60))
        .unwrap();
    assert!(!plugin.bridged(), "nothing restarted a bridge");
    let me = std::process::id();
    #[cfg(unix)]
    assert_eq!(plugin.run_parents(), vec![me]);
    let _ = me;
}

/// Loading a v1 directory warns, once per directory, that the format is deprecated and
/// names the plugin protocol document.
#[test]
fn hs2_epaefn_a_v1_directory_load_warns_once_naming_docs_38() {
    let plugin = install("deprecated-v1", "none", 20);
    let ((), text) = super::logged(|| {
        approve(&plugin.home, "deprecated-v1", &plugin.plugin_dir).unwrap();
        for _ in 0..3 {
            external::PluginManifest::load(&plugin.plugin_dir).unwrap();
        }
    });
    assert_eq!(text.matches("deprecated v1").count(), 1, "{text}");
    assert!(text.contains("WARN"), "{text}");
    assert!(text.contains("docs/38-plugin-protocol.md"), "{text}");
    assert!(text.contains("deprecated-v1"), "{text}");
}
