//! Content-free diagnostics for the current terminal's host services (HS2-V0WMCD).

use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use clap::Subcommand;
use hotsheet_terminals::BootstrapHealth;
use serde::Serialize;

const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
const DNS_PROBE_HOST: &str = "example.com";

#[derive(Subcommand)]
pub(crate) enum DoctorTarget {
    /// Report bootstrap, broker, FSEvents, and DNS observations from this terminal.
    Host,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ProbeState {
    Observed,
    Unavailable,
    TimedOut,
    #[cfg(not(target_os = "macos"))]
    Unsupported,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum BrokerHealth {
    #[cfg(unix)]
    Reported {
        bootstrap: BootstrapHealth,
    },
    #[cfg(unix)]
    NoSocket,
    #[cfg(unix)]
    UnsupportedHealth,
    #[cfg(unix)]
    Unavailable,
    TimedOut,
    #[cfg(not(unix))]
    Unsupported,
}

#[derive(Serialize)]
struct HostHealth {
    bootstrap: BootstrapHealth,
    broker: BrokerHealth,
    fsevents: ProbeState,
    dns: ProbeState,
}

pub(super) fn run(store: &Path) -> anyhow::Result<()> {
    let bootstrap = hotsheet_terminals::bootstrap::probe();
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let store = store.to_path_buf();
    let home = hotsheet_plugins::hotsheet_home();
    let broker = start_probe(move || broker_health(&home, &store));
    let dns = start_probe(|| dns_health(DNS_PROBE_HOST));
    #[cfg(target_os = "macos")]
    let scratch = tempfile::tempdir().ok();
    #[cfg(target_os = "macos")]
    let directory = scratch
        .as_ref()
        .and_then(|dir| hotsheet_sync::paths::canonicalize(dir.path()).ok());
    #[cfg(not(target_os = "macos"))]
    let directory = None;
    let fsevents = start_probe(move || fsevents_health(directory, deadline));

    let report = HostHealth {
        bootstrap,
        broker: observe(broker, deadline, BrokerHealth::TimedOut),
        fsevents: observe(fsevents, deadline, ProbeState::TimedOut),
        dns: observe(dns, deadline, ProbeState::TimedOut),
    };
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

fn start_probe<T: Send + 'static>(operation: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (sender, receiver) = mpsc::channel();
    // Detach the probe so a stalled OS service cannot keep the CLI waiting after the deadline.
    drop(std::thread::Builder::new().spawn(move || sender.send(operation())));
    receiver
}

fn observe<T>(receiver: Receiver<T>, deadline: Instant, fallback: T) -> T {
    receiver
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .unwrap_or(fallback)
}

#[cfg(unix)]
fn broker_health(home: &Path, store: &Path) -> BrokerHealth {
    use hotsheet_terminals::broker_socket::{existing_socket, probe_bootstrap_health};

    let project = hotsheet_tls::project_id(store);
    let socket = match existing_socket(home, &project) {
        Ok(Some(socket)) => socket,
        Ok(None) => return BrokerHealth::NoSocket,
        Err(_) => return BrokerHealth::Unavailable,
    };
    match probe_bootstrap_health(&socket) {
        Ok(Some(bootstrap)) => BrokerHealth::Reported { bootstrap },
        Ok(None) => BrokerHealth::UnsupportedHealth,
        Err(_) => BrokerHealth::Unavailable,
    }
}

#[cfg(not(unix))]
fn broker_health(_home: &Path, _store: &Path) -> BrokerHealth {
    BrokerHealth::Unsupported
}

#[cfg(target_os = "macos")]
fn fsevents_health(directory: Option<PathBuf>, deadline: Instant) -> ProbeState {
    use hotsheet_jobs::watch::{PathWatcher, RecursiveMode};

    let Some(directory) = directory else {
        return ProbeState::Unavailable;
    };
    let marker = directory.join("host-doctor-wake");
    let expected = marker.clone();
    let (sender, receiver) = mpsc::channel();
    let Ok(_watcher) =
        PathWatcher::start(&[(&directory, RecursiveMode::NonRecursive)], move |event| {
            if event.is_ok_and(|event| event.paths.contains(&expected)) {
                drop(sender.send(ProbeState::Observed));
            }
        })
    else {
        return ProbeState::Unavailable;
    };
    if std::fs::write(marker, []).is_err() {
        return ProbeState::Unavailable;
    }
    observe(receiver, deadline, ProbeState::TimedOut)
}

#[cfg(not(target_os = "macos"))]
fn fsevents_health(_directory: Option<PathBuf>, _deadline: Instant) -> ProbeState {
    ProbeState::Unsupported
}

fn dns_health(host: &str) -> ProbeState {
    if (host, 443)
        .to_socket_addrs()
        .is_ok_and(|mut addresses| addresses.next().is_some())
    {
        ProbeState::Observed
    } else {
        ProbeState::Unavailable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_v0wmcd_a_finished_probe_is_preserved_at_the_deadline() {
        let (sender, receiver) = mpsc::channel();
        assert_eq!(
            observe(receiver, Instant::now(), ProbeState::TimedOut),
            ProbeState::TimedOut
        );
        drop(sender);

        let (sender, receiver) = mpsc::channel();
        sender.send(ProbeState::Observed).unwrap();
        assert_eq!(
            observe(receiver, Instant::now(), ProbeState::TimedOut),
            ProbeState::Observed
        );
    }

    #[test]
    fn hs2_v0wmcd_resolver_reports_only_the_observed_state() {
        assert_eq!(dns_health("127.0.0.1"), ProbeState::Observed);
    }
}
