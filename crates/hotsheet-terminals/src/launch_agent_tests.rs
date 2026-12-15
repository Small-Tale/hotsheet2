//! HS2-HYF56Y: the relay LaunchAgent's definition and idempotent install state machine, driven
//! through a fake `launchctl` and a temporary agents directory. Nothing here reaches launchd.

use super::*;
use crate::launch_relay::{BrokerLauncher, LaunchRequest};
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct FakeLaunchctl {
    calls: Mutex<Vec<Vec<String>>>,
    loaded: Mutex<bool>,
    manager: String,
    fail_bootstrap: bool,
    fail_bootout: bool,
}

impl FakeLaunchctl {
    fn aqua() -> Self {
        Self {
            manager: "Aqua".into(),
            ..Self::default()
        }
    }

    fn verbs(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|call| call[0].clone())
            .collect()
    }

    fn reset_calls(&self) {
        self.calls.lock().unwrap().clear();
    }
}

impl Launchctl for FakeLaunchctl {
    fn run(&self, args: &[String]) -> io::Result<LaunchctlOutput> {
        self.calls.lock().unwrap().push(args.to_vec());
        let ok = |stdout: &str| LaunchctlOutput {
            success: true,
            code: Some(0),
            stdout: stdout.into(),
            stderr: String::new(),
        };
        let failed = |code: i32, stderr: &str| LaunchctlOutput {
            success: false,
            code: Some(code),
            stdout: String::new(),
            stderr: stderr.into(),
        };
        let mut loaded = self.loaded.lock().unwrap();
        Ok(match args[0].as_str() {
            "managername" => ok(&format!("{}\n", self.manager)),
            "print" if *loaded => ok("state = running"),
            "print" => failed(113, "Could not find service"),
            "bootstrap" if self.fail_bootstrap => {
                failed(5, "Bootstrap failed: 5: Input/output error")
            }
            "bootstrap" => {
                *loaded = true;
                ok("")
            }
            "bootout" if self.fail_bootout => failed(5, "Boot-out failed: 5: Input/output error"),
            "bootout" => {
                *loaded = false;
                ok("")
            }
            "kickstart" => ok(""),
            other => failed(64, &format!("unexpected verb {other}")),
        })
    }
}

struct NoLaunch;

impl BrokerLauncher for NoLaunch {
    fn broker(&self) -> (PathBuf, bool) {
        (PathBuf::from("/opt/hotsheet-server"), true)
    }

    fn launch(&self, _request: &LaunchRequest) -> io::Result<u32> {
        Err(io::Error::other("not in this test"))
    }
}

struct Fixture {
    _directory: tempfile::TempDir,
    agent: RelayAgent,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let home = directory.path().join("home");
    fs::create_dir(&home).unwrap();
    let agent = RelayAgent {
        label: "test.hotsheet2.terminal-relay".into(),
        plist: directory
            .path()
            .join("agents")
            .join("test.hotsheet2.terminal-relay.plist"),
        program: PathBuf::from("/opt/Hot Sheet 2.app/Contents/MacOS/hotsheet-server"),
        socket: directory.path().join("relay.sock"),
        log: home.join("logs").join("terminal-relay.log"),
        home,
    };
    Fixture {
        _directory: directory,
        agent,
    }
}

struct TestRelay {
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for TestRelay {
    fn drop(&mut self) {
        // Closing the channel cancels the listener before its socket directory is dropped.
        drop(self.shutdown.take());
        if let Some(thread) = self.thread.take() {
            let joined = thread.join();
            if !std::thread::panicking() {
                joined.expect("relay fixture thread panicked");
            }
        }
    }
}

/// Stand in for the relay launchd would start: a real relay server on the agent's socket.
fn serve_relay_at(socket: &Path) -> TestRelay {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (shutdown, stopped) = tokio::sync::oneshot::channel();
    let socket = socket.to_path_buf();
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let (listener, _ownership) = crate::broker_socket::bind(&socket).unwrap();
            ready_tx.send(()).unwrap();
            tokio::select! {
                _ = stopped => {}
                _ = crate::launch_relay::serve_relay(listener, Arc::new(NoLaunch)) => {}
            }
        });
    });
    ready_rx.recv().unwrap();
    TestRelay {
        shutdown: Some(shutdown),
        thread: Some(thread),
    }
}

#[test]
fn hs2_ayvm8a_relay_fixture_releases_its_socket_on_drop() {
    let fixture = fixture();
    let socket = &fixture.agent.socket;
    let relay = serve_relay_at(socket);
    assert!(socket.try_exists().unwrap());
    drop(relay);
    assert!(!socket.try_exists().unwrap());
}

const QUICK: Duration = Duration::from_millis(200);

#[test]
fn hs2_hyf56y_plist_runs_the_server_relay_mode_in_the_aqua_session() {
    let mut fixture = fixture();
    fixture.agent.home = PathBuf::from("/opt/a&b/.hotsheet2");
    let plist = fixture.agent.render_plist();
    assert!(plist.contains("<string>test.hotsheet2.terminal-relay</string>"));
    assert!(plist.contains("<string>/opt/Hot Sheet 2.app/Contents/MacOS/hotsheet-server</string>"));
    assert!(plist.contains("<string>--terminal-launch-relay</string>"));
    assert!(plist.contains(&format!(
        "<string>{}</string>",
        fixture.agent.socket.display()
    )));
    assert!(plist.contains("<key>LimitLoadToSessionType</key>\n\t<string>Aqua</string>"));
    assert!(plist.contains("<key>AbandonProcessGroup</key>\n\t<true/>"));
    assert!(plist.contains("<key>KeepAlive</key>\n\t<true/>"));
    assert!(plist.contains("<string>/opt/a&amp;b/.hotsheet2</string>"));
    assert!(!plist.contains("a&b"));
    // `plutil -lint` of an installed definition runs in the CLI's terminal_relay E2E.
}

#[test]
fn hs2_8mqbkz_plist_publications_keep_independent_staging_and_complete_contents() {
    let fixture = fixture();
    let plist = &fixture.agent.plist;
    let directory = plist.parent().unwrap();
    fs::create_dir_all(directory).unwrap();

    let first = fixture.agent.render_plist();
    let mut second_agent = fixture.agent.clone();
    second_agent.program = PathBuf::from("/opt/Another Synthetic App/hotsheet-server");
    let second = second_agent.render_plist();
    let other_stage = plist.with_extension("plist.tmp");
    fs::write(&other_stage, &second).unwrap();
    let mode = fs::metadata(&other_stage).unwrap().permissions().mode();

    let publish = |contents: &str| {
        let staged = stage_plist(plist, contents).unwrap();
        hotsheet_sync::files::persist(staged, plist).unwrap();
    };
    publish(&first);
    assert_eq!(fs::read_to_string(plist).unwrap(), first);
    assert!(
        other_stage.is_file(),
        "the other writer's stage must remain"
    );

    let ready = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let writer_one = scope.spawn(|| {
            ready.wait();
            publish(&first);
        });
        let writer_two = scope.spawn(|| {
            ready.wait();
            publish(&second);
        });
        writer_one.join().unwrap();
        writer_two.join().unwrap();
    });

    let published = fs::read_to_string(plist).unwrap();
    assert!(published == first || published == second);
    assert_eq!(fs::read_to_string(other_stage).unwrap(), second);
    assert_eq!(fs::metadata(plist).unwrap().permissions().mode(), mode);
    assert_eq!(fs::read_dir(directory).unwrap().count(), 2);
}

#[test]
fn hs2_8mqbkz_failed_plist_publication_removes_its_staged_file() {
    let fixture = fixture();
    let plist = &fixture.agent.plist;
    fs::create_dir_all(plist).unwrap();

    let staged = stage_plist(plist, &fixture.agent.render_plist()).unwrap();
    assert!(hotsheet_sync::files::persist(staged, plist).is_err());
    assert!(plist.is_dir());
    assert_eq!(fs::read_dir(plist.parent().unwrap()).unwrap().count(), 1);
}

#[test]
fn hs2_hyf56y_only_the_default_home_gets_the_plain_label() {
    let directory = tempfile::tempdir_in("/tmp").unwrap();
    let home = directory.path().join(".hotsheet2");
    let other = directory.path().join("dev-home");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&other).unwrap();
    let agents = directory.path().join("agents");
    let program = Path::new("/opt/hotsheet-server");
    let default = RelayAgent::for_home(&home, program, &agents, Some(&home)).unwrap();
    assert_eq!(default.label, BASE_LABEL);
    assert_eq!(default.plist, agents.join(format!("{BASE_LABEL}.plist")));
    let development = RelayAgent::for_home(&other, program, &agents, Some(&home)).unwrap();
    assert!(development.label.starts_with(&format!("{BASE_LABEL}.")));
    assert_ne!(development.label, default.label);
    assert_ne!(development.socket, default.socket);
    assert_eq!(
        development,
        RelayAgent::for_home(&other, program, &agents, Some(&home)).unwrap()
    );
}

#[test]
fn hs2_hyf56y_install_is_idempotent_and_reloads_only_a_changed_definition() {
    let fixture = fixture();
    let _relay = serve_relay_at(&fixture.agent.socket);
    let launchctl = FakeLaunchctl::aqua();

    let report = install(&fixture.agent, &launchctl, 501, QUICK).unwrap();
    assert_eq!(report.outcome, InstallOutcome::Installed);
    assert_eq!(report.relay.pid, std::process::id());
    assert_eq!(
        fs::read_to_string(&fixture.agent.plist).unwrap(),
        fixture.agent.render_plist()
    );
    assert_eq!(launchctl.verbs(), ["managername", "print", "bootstrap"]);
    assert_eq!(
        launchctl.calls.lock().unwrap()[2],
        [
            "bootstrap".to_owned(),
            "gui/501".to_owned(),
            fixture.agent.plist.to_string_lossy().into_owned()
        ]
    );
    assert!(fixture.agent.log.parent().unwrap().is_dir());

    launchctl.reset_calls();
    let again = install(&fixture.agent, &launchctl, 501, QUICK).unwrap();
    assert_eq!(again.outcome, InstallOutcome::AlreadyCurrent);
    assert_eq!(launchctl.verbs(), ["managername", "print"]);

    launchctl.reset_calls();
    let mut moved = fixture.agent.clone();
    moved.program = PathBuf::from("/Applications/Hot Sheet 2.app/Contents/MacOS/hotsheet-server");
    let updated = install(&moved, &launchctl, 501, QUICK).unwrap();
    assert_eq!(updated.outcome, InstallOutcome::Updated);
    assert_eq!(
        launchctl.verbs(),
        ["managername", "print", "bootout", "bootstrap"]
    );
    assert_eq!(
        launchctl.calls.lock().unwrap()[2],
        ["bootout", "gui/501/test.hotsheet2.terminal-relay"]
    );
    assert_eq!(
        fs::read_to_string(&moved.plist).unwrap(),
        moved.render_plist()
    );
}

#[test]
fn hs2_89p9ba_failed_staging_keeps_the_existing_relay_loaded() {
    let fixture = fixture();
    let plist = &fixture.agent.plist;
    let directory = plist.parent().unwrap();
    fs::create_dir_all(directory).unwrap();
    let old = fixture.agent.render_plist();
    fs::write(plist, &old).unwrap();
    let launchctl = FakeLaunchctl::aqua();
    *launchctl.loaded.lock().unwrap() = true;
    let mut replacement = fixture.agent.clone();
    replacement.program = PathBuf::from("/opt/Replacement Synthetic App/hotsheet-server");

    let writable = fs::metadata(directory).unwrap().permissions();
    fs::set_permissions(directory, fs::Permissions::from_mode(0o500)).unwrap();
    let result = install(&replacement, &launchctl, 501, QUICK);
    fs::set_permissions(directory, writable).unwrap();

    let error = result.unwrap_err();
    assert!(
        matches!(&error, InstallError::Io(error) if error.kind() == io::ErrorKind::PermissionDenied),
        "{error}"
    );
    assert_eq!(launchctl.verbs(), ["managername", "print"]);
    assert!(*launchctl.loaded.lock().unwrap());
    assert_eq!(fs::read_to_string(plist).unwrap(), old);
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
}

#[test]
fn hs2_89p9ba_failed_bootout_keeps_the_existing_plist_and_discards_the_stage() {
    let fixture = fixture();
    let plist = &fixture.agent.plist;
    let directory = plist.parent().unwrap();
    fs::create_dir_all(directory).unwrap();
    let old = fixture.agent.render_plist();
    fs::write(plist, &old).unwrap();
    let launchctl = FakeLaunchctl {
        fail_bootout: true,
        ..FakeLaunchctl::aqua()
    };
    *launchctl.loaded.lock().unwrap() = true;
    let mut replacement = fixture.agent.clone();
    replacement.program = PathBuf::from("/opt/Replacement Synthetic App/hotsheet-server");

    let error = install(&replacement, &launchctl, 501, QUICK).unwrap_err();

    assert!(
        matches!(
            &error,
            InstallError::Launchctl {
                step: "bootout",
                ..
            }
        ),
        "{error}"
    );
    assert_eq!(launchctl.verbs(), ["managername", "print", "bootout"]);
    assert!(*launchctl.loaded.lock().unwrap());
    assert_eq!(fs::read_to_string(plist).unwrap(), old);
    assert_eq!(fs::read_dir(directory).unwrap().count(), 1);
}

#[test]
fn hs2_hyf56y_install_without_a_desktop_session_changes_nothing_and_names_next_steps() {
    let fixture = fixture();
    let launchctl = FakeLaunchctl {
        manager: "Background".into(),
        ..FakeLaunchctl::default()
    };
    let error = install(&fixture.agent, &launchctl, 501, QUICK).unwrap_err();
    assert!(
        matches!(error, InstallError::NoGuiSession { .. }),
        "{error}"
    );
    let message = error.to_string();
    assert!(message.contains("Background"), "{message}");
    assert!(
        message.contains("hotsheet-cli terminal-relay install"),
        "{message}"
    );
    assert_eq!(launchctl.verbs(), ["managername"]);
    assert!(!fixture.agent.plist.exists());
}

#[test]
fn hs2_hyf56y_a_missing_launchctl_is_no_desktop_session() {
    struct Missing;
    impl Launchctl for Missing {
        fn run(&self, _args: &[String]) -> io::Result<LaunchctlOutput> {
            Err(io::ErrorKind::NotFound.into())
        }
    }
    let fixture = fixture();
    let missing = Missing;
    let error = install(&fixture.agent, &missing, 501, QUICK).unwrap_err();
    assert!(
        matches!(&error, InstallError::NoGuiSession { reason } if reason.contains("unavailable")),
        "{error}"
    );
    assert!(!fixture.agent.plist.exists());
}

#[test]
fn hs2_hyf56y_a_failed_bootstrap_is_reported_with_launchctl_output() {
    let fixture = fixture();
    let launchctl = FakeLaunchctl {
        fail_bootstrap: true,
        ..FakeLaunchctl::aqua()
    };
    let error = install(&fixture.agent, &launchctl, 501, QUICK).unwrap_err();
    let message = error.to_string();
    assert!(
        matches!(
            error,
            InstallError::Launchctl {
                step: "bootstrap",
                ..
            }
        ),
        "{message}"
    );
    assert!(message.contains("Input/output error"), "{message}");
    assert_eq!(launchctl.verbs(), ["managername", "print", "bootstrap"]);
    assert_eq!(
        fs::read_to_string(&fixture.agent.plist).unwrap(),
        fixture.agent.render_plist()
    );
}

enum AfterBootstrapRefusal {
    Unchanged,
    NewerPlist(String),
    RemovedPlist,
    Republished,
    Loaded,
}

struct RefuseReplacement {
    launchctl: FakeLaunchctl,
    agent: RelayAgent,
    replacement: String,
    after_refusal: AfterBootstrapRefusal,
}

impl Launchctl for RefuseReplacement {
    fn run(&self, args: &[String]) -> io::Result<LaunchctlOutput> {
        let plist = &self.agent.plist;
        if args[0] == "bootstrap" && fs::read_to_string(plist)? == self.replacement {
            self.launchctl.calls.lock().unwrap().push(args.to_vec());
            let mut loaded = self.launchctl.loaded.lock().unwrap();
            assert!(!*loaded, "prior job must have been unloaded");
            assert_eq!(
                lock_relay_agent(&self.agent.home, &self.agent.label)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::WouldBlock
            );
            match &self.after_refusal {
                AfterBootstrapRefusal::Unchanged => {}
                AfterBootstrapRefusal::NewerPlist(contents) => fs::write(plist, contents)?,
                AfterBootstrapRefusal::RemovedPlist => fs::remove_file(plist)?,
                AfterBootstrapRefusal::Republished => {
                    let newer = stage_plist(plist, &self.replacement)?;
                    hotsheet_sync::files::persist(newer, plist)?;
                }
                AfterBootstrapRefusal::Loaded => *loaded = true,
            }
            return Ok(LaunchctlOutput {
                success: false,
                code: Some(5),
                stdout: String::new(),
                stderr: "synthetic refusal of the replacement definition".into(),
            });
        }
        self.launchctl.run(args)
    }
}

fn refused_replacement(
    prior: &RelayAgent,
    after_refusal: AfterBootstrapRefusal,
    fail_recovery: bool,
) -> (RelayAgent, RefuseReplacement) {
    fs::create_dir_all(prior.plist.parent().unwrap()).unwrap();
    fs::write(&prior.plist, prior.render_plist()).unwrap();
    let mut replacement = prior.clone();
    replacement.program = PathBuf::from("/synthetic/replacement/hotsheet-server");
    let launchctl = FakeLaunchctl {
        loaded: Mutex::new(true),
        fail_bootstrap: fail_recovery,
        ..FakeLaunchctl::aqua()
    };
    let refused = RefuseReplacement {
        launchctl,
        agent: replacement.clone(),
        replacement: replacement.render_plist(),
        after_refusal,
    };
    (replacement, refused)
}

fn assert_original_bootstrap_refusal(error: InstallError) {
    assert!(
        matches!(&error,
            InstallError::Launchctl { step: "bootstrap", output }
            if output.code == Some(5) && output.stderr == "synthetic refusal of the replacement definition"
        ),
        "{error}"
    );
}

#[test]
fn hs2_48bea6_restores_the_old_plist_and_reports_the_original_refusal() {
    for fail_recovery in [false, true] {
        let fixture = fixture();
        let (replacement, launchctl) = refused_replacement(
            &fixture.agent,
            AfterBootstrapRefusal::Unchanged,
            fail_recovery,
        );

        assert_original_bootstrap_refusal(
            install(&replacement, &launchctl, 501, QUICK).unwrap_err(),
        );

        assert_eq!(
            launchctl.launchctl.verbs(),
            [
                "managername",
                "print",
                "bootout",
                "bootstrap",
                "print",
                "bootstrap"
            ]
        );
        assert_eq!(
            fs::read_to_string(&replacement.plist).unwrap(),
            fixture.agent.render_plist()
        );
        assert_eq!(*launchctl.launchctl.loaded.lock().unwrap(), !fail_recovery);
        assert_eq!(
            fs::read_dir(replacement.plist.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
    }
}

#[test]
fn hs2_48bea6_preserves_a_newer_removed_or_loaded_replacement() {
    let fixture = fixture();
    let mut newer = fixture.agent.clone();
    newer.program = PathBuf::from("/synthetic/newer/hotsheet-server");
    let newer = newer.render_plist();
    for (after_refusal, expected, loaded, probes) in [
        (
            AfterBootstrapRefusal::NewerPlist(newer.clone()),
            Some(newer),
            false,
            1,
        ),
        (AfterBootstrapRefusal::RemovedPlist, None, false, 1),
        (AfterBootstrapRefusal::Loaded, None, true, 2),
    ] {
        let (replacement, launchctl) = refused_replacement(&fixture.agent, after_refusal, false);
        let expected = if loaded {
            Some(replacement.render_plist())
        } else {
            expected
        };

        assert_original_bootstrap_refusal(
            install(&replacement, &launchctl, 501, QUICK).unwrap_err(),
        );

        let verbs = launchctl.launchctl.verbs();
        assert_eq!(verbs.iter().filter(|verb| *verb == "bootstrap").count(), 1);
        assert_eq!(verbs.iter().filter(|verb| *verb == "print").count(), probes);
        assert_eq!(fs::read_to_string(&replacement.plist).ok(), expected);
        assert_eq!(*launchctl.launchctl.loaded.lock().unwrap(), loaded);
    }
}

#[test]
fn hs2_48bea6_leaves_a_republished_identical_definition_alone() {
    let fixture = fixture();
    let (replacement, launchctl) =
        refused_replacement(&fixture.agent, AfterBootstrapRefusal::Republished, false);

    assert_original_bootstrap_refusal(install(&replacement, &launchctl, 501, QUICK).unwrap_err());

    assert_eq!(
        launchctl.launchctl.verbs(),
        ["managername", "print", "bootout", "bootstrap"]
    );
    assert_eq!(
        fs::read_to_string(&replacement.plist).unwrap(),
        replacement.render_plist()
    );
    assert!(!*launchctl.launchctl.loaded.lock().unwrap());
}

#[test]
fn hs2_48bea6_install_and_uninstall_share_the_private_label_lock() {
    let fixture = fixture();
    let _held = lock_relay_agent(&fixture.agent.home, &fixture.agent.label).unwrap();
    let launchctl = FakeLaunchctl::aqua();
    let mut same = fixture.agent.clone();
    same.home = fixture._directory.path().join("home-alias");
    std::os::unix::fs::symlink(&fixture.agent.home, &same.home).unwrap();
    same.plist = fixture
        ._directory
        .path()
        .join("other-agents")
        .join("relay.plist");
    same.socket = same.socket.with_file_name("another-relay.sock");

    for error in [
        install(&same, &launchctl, 501, Duration::ZERO).unwrap_err(),
        uninstall(&same, &launchctl, 501).unwrap_err(),
    ] {
        assert!(
            matches!(error, InstallError::Io(error) if error.kind() == io::ErrorKind::WouldBlock)
        );
    }
    assert_eq!(launchctl.verbs(), ["managername"]);
    assert!(!same.plist.exists());

    same.label.push_str(".different");
    assert!(matches!(
        install(&same, &launchctl, 501, Duration::ZERO),
        Err(InstallError::NotReady { .. })
    ));
    assert!(*launchctl.loaded.lock().unwrap());
    assert_eq!(
        fs::read_to_string(&same.plist).unwrap(),
        same.render_plist()
    );
}

#[test]
fn hs2_48bea6_failed_lock_validation_prevents_mutation() {
    let fixture = fixture();
    let agent = &fixture.agent;
    fs::create_dir_all(agent.plist.parent().unwrap()).unwrap();
    let original = agent.render_plist();
    fs::write(&agent.plist, &original).unwrap();
    let locks = agent.home.join("terminal-relay-locks");
    fs::create_dir(&locks).unwrap();
    fs::set_permissions(&locks, fs::Permissions::from_mode(0o755)).unwrap();
    let launchctl = FakeLaunchctl::aqua();
    *launchctl.loaded.lock().unwrap() = true;
    for error in [
        install(agent, &launchctl, 501, Duration::ZERO).unwrap_err(),
        uninstall(agent, &launchctl, 501).unwrap_err(),
    ] {
        assert!(
            matches!(error, InstallError::Io(error) if error.kind() == io::ErrorKind::PermissionDenied)
        );
    }
    assert_eq!(launchctl.verbs(), ["managername"]);
    assert!(*launchctl.loaded.lock().unwrap());
    assert_eq!(fs::read_to_string(&agent.plist).unwrap(), original);
}

#[test]
fn hs2_hyf56y_a_loaded_but_silent_relay_is_restarted_then_reported() {
    let fixture = fixture();
    let launchctl = FakeLaunchctl::aqua();
    // Loaded with the current definition, but nothing answers on the socket.
    fs::create_dir_all(fixture.agent.plist.parent().unwrap()).unwrap();
    fs::write(&fixture.agent.plist, fixture.agent.render_plist()).unwrap();
    *launchctl.loaded.lock().unwrap() = true;
    let error = install(&fixture.agent, &launchctl, 501, QUICK).unwrap_err();
    assert!(matches!(error, InstallError::NotReady { .. }), "{error}");
    assert!(error.to_string().contains("terminal-relay.log"), "{error}");
    assert_eq!(launchctl.verbs(), ["managername", "print", "kickstart"]);
    assert_eq!(
        launchctl.calls.lock().unwrap()[2],
        ["kickstart", "-k", "gui/501/test.hotsheet2.terminal-relay"]
    );
}

#[test]
fn hs2_hyf56y_uninstall_boots_out_and_removes_then_is_a_no_op() {
    let fixture = fixture();
    let _relay = serve_relay_at(&fixture.agent.socket);
    let launchctl = FakeLaunchctl::aqua();
    install(&fixture.agent, &launchctl, 501, QUICK).unwrap();
    let before = status(&fixture.agent, &launchctl, 501);
    assert!(before.plist_present && before.plist_current && before.loaded);
    assert!(before.relay.is_some(), "{:?}", before.relay_error);

    launchctl.reset_calls();
    assert_eq!(
        uninstall(&fixture.agent, &launchctl, 501).unwrap(),
        UninstallOutcome::Removed
    );
    assert_eq!(launchctl.verbs(), ["print", "bootout"]);
    assert!(!fixture.agent.plist.exists());
    assert_eq!(
        uninstall(&fixture.agent, &launchctl, 501).unwrap(),
        UninstallOutcome::NotInstalled
    );
    let after = status(&fixture.agent, &launchctl, 501);
    assert!(!after.plist_present && !after.loaded && !after.healthy());
}

#[test]
fn hs2_hyf56y_status_flags_a_stale_definition() {
    let fixture = fixture();
    let launchctl = FakeLaunchctl::aqua();
    fs::create_dir_all(fixture.agent.plist.parent().unwrap()).unwrap();
    fs::write(&fixture.agent.plist, "<plist/>").unwrap();
    let report = status(&fixture.agent, &launchctl, 501);
    assert!(report.plist_present);
    assert!(!report.plist_current);
    assert!(!report.healthy());
    assert!(report.relay_error.is_some());
}

#[test]
fn hs2_rc0fmm_status_distinguishes_missing_invalid_and_current_plists() {
    let fixture = fixture();
    let agent = &fixture.agent;
    let launchctl = FakeLaunchctl::aqua();

    let missing = status(agent, &launchctl, 501);
    assert!(!missing.plist_present && !missing.plist_current && !missing.loaded);

    fs::create_dir_all(agent.plist.parent().unwrap()).unwrap();
    fs::write(&agent.plist, [0xff, 0xfe]).unwrap();
    let invalid = status(agent, &launchctl, 501);
    assert!(invalid.plist_present);
    assert!(!invalid.plist_current && !invalid.healthy());

    fs::write(&agent.plist, agent.render_plist()).unwrap();
    *launchctl.loaded.lock().unwrap() = true;
    let valid = status(agent, &launchctl, 501);
    assert!(valid.plist_present && valid.plist_current && valid.loaded);
}

/// The test environment must never reach the real launchd or `~/Library/LaunchAgents`
/// (`.cargo/config.toml` `[env]`).
#[test]
fn hs2_hyf56y_tests_never_target_the_real_launch_agents() {
    let agents = default_agents_dir().unwrap();
    assert!(
        !agents.ends_with("Library/LaunchAgents"),
        "{}",
        agents.display()
    );
    let program = launchctl_program();
    // Only macOS can reach the system launchd executable.
    #[cfg(target_os = "macos")]
    assert_ne!(program, PathBuf::from("/bin/launchctl"));
    assert!(!program.exists(), "{}", program.display());
}

fn os(value: &str) -> Option<std::ffi::OsString> {
    Some(std::ffi::OsString::from(value))
}

/// Pure resolver only: injected values, never the real home or launchd (HS2-15ZN8E).
#[test]
fn hs2_15zn8e_agents_dir_treats_blank_override_and_home_as_unset() {
    // Unset override falls back to HOME.
    assert_eq!(
        resolve_agents_dir(None, os("/users/a")).unwrap(),
        PathBuf::from("/users/a/Library/LaunchAgents")
    );
    for blank in ["", " ", "\t", " \n "] {
        // A blank override is unset, so HOME decides.
        assert_eq!(
            resolve_agents_dir(os(blank), os("/users/a")).unwrap(),
            PathBuf::from("/users/a/Library/LaunchAgents"),
            "override {blank:?}"
        );
        // A blank HOME is unset too: an error, never a relative Library/LaunchAgents.
        let error = resolve_agents_dir(None, os(blank)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound, "HOME {blank:?}");
        assert!(resolve_agents_dir(os(blank), os(blank)).is_err());
    }
    assert!(resolve_agents_dir(None, None).is_err());
    // Real values are kept as given.
    assert_eq!(
        resolve_agents_dir(os("/tmp/agents"), os("/users/a")).unwrap(),
        PathBuf::from("/tmp/agents")
    );
    assert_eq!(
        resolve_agents_dir(os("rel/agents"), None).unwrap(),
        PathBuf::from("rel/agents")
    );
    assert_eq!(
        resolve_agents_dir(None, os("rel-home")).unwrap(),
        PathBuf::from("rel-home/Library/LaunchAgents")
    );
}

#[test]
fn hs2_15zn8e_launchctl_program_treats_a_blank_override_as_unset() {
    let fallback = resolve_launchctl_program(None);
    // Check the real system executable on the platform that uses it.
    #[cfg(target_os = "macos")]
    assert_eq!(fallback, PathBuf::from("/bin/launchctl"));
    for blank in ["", " ", "\t", " \n "] {
        assert_eq!(resolve_launchctl_program(os(blank)), fallback, "{blank:?}");
    }
    assert_eq!(
        resolve_launchctl_program(os("/tmp/fake-launchctl")),
        PathBuf::from("/tmp/fake-launchctl")
    );
    assert_eq!(
        resolve_launchctl_program(os("bin/fake-launchctl")),
        PathBuf::from("bin/fake-launchctl")
    );
}

#[test]
fn hs2_ecr42j_failed_publication_recovers_only_an_unchanged_prior_definition() {
    const COMPETING_PLIST: &[u8] = b"synthetic competing definition";

    #[derive(Clone, Copy, Debug)]
    enum PriorChange {
        Keep,
        Replace,
        Remove,
    }

    struct DenyPublication<'a> {
        control: FakeLaunchctl,
        plist: &'a Path,
        desired: String,
        prior_change: PriorChange,
    }

    impl Launchctl for DenyPublication<'_> {
        fn run(&self, args: &[String]) -> io::Result<LaunchctlOutput> {
            let output = self.control.run(args)?;
            if args[0] == "bootout" {
                assert!(output.success);
                let directory = self.plist.parent().unwrap();
                let staged: Vec<_> = fs::read_dir(directory)
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .filter(|path| path != self.plist)
                    .collect();
                assert_eq!(staged.len(), 1);
                assert_eq!(fs::read_to_string(&staged[0]).unwrap(), self.desired);
                match self.prior_change {
                    PriorChange::Keep => {}
                    PriorChange::Replace => fs::write(self.plist, COMPETING_PLIST)?,
                    PriorChange::Remove => fs::remove_file(self.plist)?,
                }
                fs::set_permissions(directory, fs::Permissions::from_mode(0o500))?;
            }
            Ok(output)
        }
    }

    for (prior_known, prior_change, refuse_recovery, try_recovery) in [
        (true, PriorChange::Keep, false, true),
        (true, PriorChange::Keep, true, true),
        (true, PriorChange::Replace, false, false),
        (true, PriorChange::Remove, false, false),
        (false, PriorChange::Keep, false, false),
    ] {
        let fixture = fixture();
        let directory = fixture.agent.plist.parent().unwrap();
        fs::create_dir_all(directory).unwrap();
        let rendered = fixture.agent.render_plist();
        let old = if prior_known {
            rendered.as_bytes()
        } else {
            &[0xff]
        };
        fs::write(&fixture.agent.plist, old).unwrap();
        let writable = fs::metadata(directory).unwrap().permissions();
        let mut replacement = fixture.agent.clone();
        replacement.program = PathBuf::from("/opt/Replacement Synthetic App/hotsheet-server");
        let fake = DenyPublication {
            control: FakeLaunchctl {
                fail_bootstrap: refuse_recovery,
                ..FakeLaunchctl::aqua()
            },
            plist: &fixture.agent.plist,
            desired: replacement.render_plist(),
            prior_change,
        };
        *fake.control.loaded.lock().unwrap() = true;
        let result = install(&replacement, &fake, 501, QUICK);
        fs::set_permissions(directory, writable).unwrap();

        let error = result.unwrap_err();
        assert!(
            matches!(&error, InstallError::Io(error) if error.kind() == io::ErrorKind::PermissionDenied),
            "{error}"
        );
        let mut expected_calls = vec!["managername", "print", "bootout"];
        if try_recovery {
            expected_calls.push("bootstrap");
        }
        assert_eq!(fake.control.verbs(), expected_calls, "{prior_change:?}");
        assert_eq!(
            *fake.control.loaded.lock().unwrap(),
            try_recovery && !refuse_recovery
        );
        let expected_plist = match prior_change {
            PriorChange::Keep => Some(old),
            PriorChange::Replace => Some(COMPETING_PLIST),
            PriorChange::Remove => None,
        };
        assert_eq!(
            fs::read(&fixture.agent.plist).ok().as_deref(),
            expected_plist
        );
    }
}
