#![cfg(unix)] // HS2-2TD7M7: Unix process-group fixture.

//! Real `hotsheet-server` binaries started at the same instant on one store (HS2-585JCP):
//! exactly one keeps serving and owns the registration; every other starter exits instead
//! of lingering as an unregistered, orphaned listener.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hotsheet_server::lifecycle::InstanceInfo;
use hotsheet_ticketing::{FileLock, FsStore, StoreMetadata};

#[path = "../../test-support/first_launch.rs"]
mod first_launch;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

/// The `hotsheet-server` binary, launched once to completion before any window that times its
/// child starts, so the macOS first-launch assessment is not timed (HS2-04D6DW).
fn server_binary() -> std::path::PathBuf {
    first_launch::launched(workspace_bin::path("hotsheet-server"), &["--version"])
}

struct Group(Vec<Child>);

impl Drop for Group {
    fn drop(&mut self) {
        for child in &mut self.0 {
            // SAFETY: each child leads its own test-only process group.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            let _ = child.wait();
        }
    }
}

#[test]
fn simultaneous_starts_leave_exactly_one_registered_server() {
    const STARTERS: usize = 6;
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    fs::create_dir(&home).unwrap();
    let store = fixture.path().join("store");
    FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
    let project = hotsheet_tls::project_id(&store);
    let instance = home.join("instances").join(format!("{project}.json"));
    let lock = home.join("instances").join(format!("{project}.lock"));

    // Every starter races from the barrier, not from the macOS first-launch queue.
    let server = server_binary();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(STARTERS));
    let mut group = Group(
        (0..STARTERS)
            .map(|i| {
                let barrier = barrier.clone();
                let home = home.clone();
                let store = store.clone();
                let server = server.clone();
                let log = fixture.path().join(format!("server-{i}.log"));
                std::thread::spawn(move || {
                    let output = fs::File::create(log).unwrap();
                    barrier.wait();
                    Command::new(server)
                        .arg("-C")
                        .arg(&store)
                        .args(["--bind", "127.0.0.1:0", "--no-terminal-broker"])
                        .env("HOTSHEET_HOME", &home)
                        .env("PATH", "/usr/bin:/bin")
                        // Piped and held by the fixture: the server stops if this test process dies
                        // without running its teardown (HS2-VQ8ZWT).
                        .arg("--exit-on-stdin-eof")
                        .stdin(Stdio::piped())
                        .stdout(output.try_clone().unwrap())
                        .stderr(output)
                        .process_group(0)
                        .spawn()
                        .unwrap()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect(),
    );
    let logs = || {
        (0..STARTERS)
            .map(|i| fs::read_to_string(fixture.path().join(format!("server-{i}.log"))))
            .filter_map(Result::ok)
            .collect::<Vec<_>>()
            .join("\n---\n")
    };

    // Settle: every loser exits; the survivors must be exactly one registered server.
    let deadline = Instant::now() + Duration::from_secs(30);
    let survivor = loop {
        let alive: Vec<usize> = (0..STARTERS)
            .filter(|&i| group.0[i].try_wait().unwrap().is_none())
            .collect();
        let registered = fs::read_to_string(&instance)
            .ok()
            .and_then(|text| serde_json::from_str::<InstanceInfo>(&text).ok());
        if let [only] = alive.as_slice()
            && registered
                .as_ref()
                .is_some_and(|info| info.pid == group.0[*only].id())
        {
            break *only;
        }
        assert!(
            Instant::now() < deadline,
            "did not settle to one registered server (alive: {alive:?}, registered: {registered:?}):\n{}",
            logs()
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let winner = group.0[survivor].id();
    assert_eq!(fs::read_to_string(&lock).unwrap(), winner.to_string());

    // The losers stay gone and never displaced the winner's registration or lock.
    std::thread::sleep(Duration::from_millis(500));
    for (i, child) in group.0.iter_mut().enumerate() {
        if i != survivor {
            assert!(child.try_wait().unwrap().is_some(), "starter {i} lingers");
        }
    }
    let info: InstanceInfo = serde_json::from_str(&fs::read_to_string(&instance).unwrap()).unwrap();
    assert_eq!(info.pid, winner);
    assert_eq!(fs::read_to_string(&lock).unwrap(), winner.to_string());

    // A graceful stop of the winner releases both.
    // SAFETY: positive pid of this fixture's child.
    assert_eq!(unsafe { libc::kill(winner as i32, libc::SIGTERM) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while group.0[survivor].try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "winner did not stop:\n{}",
            logs()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!instance.exists(), "{}", logs());
    assert!(!lock.exists(), "{}", logs());
}

#[test]
fn hs2_p03szj_listener_serves_while_orphaned_drive_release_waits() {
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::{NewTicket, ops};

    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let primary = fixture.path().join("primary");
    let orphan = fixture.path().join("orphan");
    let primary_store = FsStore::init_git(&primary, &StoreMetadata::new("HS")).unwrap();
    let orphan_store = FsStore::init_git(&orphan, &StoreMetadata::new("ORPHAN")).unwrap();
    let now = Timestamp::new("2026-09-28T00:00:00Z");
    let ticket = ops::create(
        &orphan_store,
        Ulid::new(),
        "ORPHAN",
        now.clone(),
        NewTicket {
            title: "Synthetic orphan claim".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let worker = "fake-previous-connection";
    let claimed = ops::claim(
        &orphan_store,
        &ticket.id,
        &now,
        Timestamp::new("2099-01-01T00:00:00Z"),
        worker,
        None,
    )
    .unwrap();
    let catalog_dir = home
        .join("drive")
        .join(hotsheet_server::multistore::store_url_id(&primary_store));
    fs::create_dir_all(&catalog_dir).unwrap();
    if let Some(host) = claimed.claim_host {
        fs::write(
            home.join(hotsheet_ticketing::claim_host::HOST_ID_FILE),
            host,
        )
        .unwrap();
    }
    fs::write(
        catalog_dir.join("sessions.json"),
        serde_json::json!({"live_drives": [{
            "connection_id": "previous-connection", "worker_id": worker, "store_path": orphan,
        }]})
        .to_string(),
    )
    .unwrap();

    let server = server_binary();
    let lock =
        FileLock::acquire(fs::File::open(orphan.join(".hotsheet-note-mutation.lock")).unwrap())
            .unwrap();
    let log = fs::File::create(fixture.path().join("server.log")).unwrap();
    let mut group = Group(vec![
        Command::new(server)
            .arg("-C")
            .arg(&primary)
            .args([
                "--bind",
                "127.0.0.1:0",
                "--no-terminal-broker",
                "--exit-on-stdin-eof",
            ])
            .env("HOTSHEET_HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .process_group(0)
            .spawn()
            .unwrap(),
    ]);
    let project = hotsheet_tls::project_id(&primary);
    let instance = home.join("instances").join(format!("{project}.json"));
    let deadline = Instant::now() + Duration::from_secs(30);
    let info: InstanceInfo = loop {
        if let Ok(text) = fs::read_to_string(&instance)
            && let Ok(info) = serde_json::from_str(&text)
        {
            break info;
        }
        assert!(
            group.0[0].try_wait().unwrap().is_none(),
            "server exited before serving"
        );
        assert!(
            Instant::now() < deadline,
            "listener held behind orphan store mutation lock"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    let address = info.url.strip_prefix("http://").unwrap().parse().unwrap();
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut status = String::new();
    BufReader::new(stream).read_line(&mut status).unwrap();
    assert!(status.starts_with("HTTP/1.1 200 "), "{status}");
    assert_eq!(
        orphan_store
            .read_ticket(&ticket.id)
            .unwrap()
            .claimed_by
            .as_deref(),
        Some(worker)
    );

    drop(lock);
    let deadline = Instant::now() + Duration::from_secs(15);
    while orphan_store
        .read_ticket(&ticket.id)
        .unwrap()
        .claimed_by
        .is_some()
    {
        assert!(
            Instant::now() < deadline,
            "orphan claim did not clear after lock release"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}
