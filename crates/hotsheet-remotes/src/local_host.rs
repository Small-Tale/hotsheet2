//! Read-only discovery of live Hot Sheet instances under one machine home.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use hotsheet_process_journal::process_liveness::pid_alive as process_is_alive;
use hotsheet_sync::secret::SecretString;
use serde::Deserialize;

/// The subset of the server's machine-local instance record needed by a launched tool.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ServerInstance {
    pub pid: u32,
    pub url: String,
    pub secret: SecretString,
    pub store_path: String,
}

/// Locate the per-store instance record written by `hotsheet-server`.
pub fn instance_path(home: &Path, store: &Path) -> PathBuf {
    let id = hotsheet_tls::project_id(store);
    home.join("instances").join(format!("{id}.json"))
}

/// Read the live server route for a ticket store. Retained terminal sessions may outlive
/// the server whose URL and secret they inherited, so permission hooks call this for each
/// request instead of trusting their launch-time environment indefinitely.
pub fn discover_running_server(store: &Path, home: &Path) -> Result<ServerInstance> {
    let record_path = instance_path(home, store);
    let text = std::fs::read_to_string(&record_path).with_context(|| {
        format!(
            "no running Hot Sheet server found for {}; start the web app or run \
             `hotsheet-cli serve` first (expected {})",
            store.display(),
            record_path.display()
        )
    })?;
    let server: ServerInstance = serde_json::from_str(&text)
        .with_context(|| format!("reading server instance {}", record_path.display()))?;
    if !process_is_alive(server.pid) {
        bail!(
            "the Hot Sheet server instance for {} is stale; start the web app or run \
             `hotsheet-cli serve` first",
            store.display()
        );
    }
    let canonical =
        hotsheet_sync::paths::canonicalize(store).unwrap_or_else(|_| store.to_path_buf());
    let recorded = hotsheet_sync::paths::canonicalize(PathBuf::from(&server.store_path))
        .unwrap_or_else(|_| PathBuf::from(&server.store_path));
    if canonical != recorded {
        bail!("server instance record belongs to a different ticket store");
    }
    Ok(server)
}

/// HS2-J8PRTV: every live server recorded under this machine home, whatever store
/// anchors it. A stale or unreadable record is skipped.
pub fn running_servers(home: &Path) -> Vec<ServerInstance> {
    let Ok(entries) = std::fs::read_dir(home.join("instances")) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    paths.sort();
    paths
        .iter()
        .filter_map(|path| {
            serde_json::from_str::<ServerInstance>(&std::fs::read_to_string(path).ok()?).ok()
        })
        .filter(|server| process_is_alive(server.pid))
        .collect()
}

impl ServerInstance {
    /// Whether this host is anchored on `store`, so its store-default routes (ticket flow,
    /// activity) answer for that store rather than for another one.
    #[must_use]
    pub fn anchors(&self, store: &Path) -> bool {
        let canonical =
            hotsheet_sync::paths::canonicalize(store).unwrap_or_else(|_| store.to_path_buf());
        let recorded = PathBuf::from(&self.store_path);
        hotsheet_sync::paths::canonicalize(&recorded).unwrap_or(recorded) == canonical
    }
}

/// The machine host's instance anchor, `<home>/server-bootstrap.hs2`.
#[must_use]
pub fn machine_host_store(home: &Path) -> PathBuf {
    home.join(hotsheet_ticketing::store_git::MACHINE_ANCHOR_DIR)
}

/// Which host a CLI command addresses (HS2-VG3E8N).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostScope {
    /// Host-wide routes (browser sessions, lifecycle): the machine host first, then a host a
    /// developer started on the selected store with `hotsheet-cli serve`.
    Machine,
    /// Project routes: a host anchored on the selected store first, then the machine host,
    /// which serves every registered project.
    Project,
}

/// Find the running local host for a CLI command (HS2-VG3E8N). Under the single machine
/// host model the desktop app and headless launches anchor one host on
/// `<home>/server-bootstrap.hs2`, so its instance record is keyed by that anchor, never by
/// the project store. A per-store record remains for a host started explicitly on a store.
/// Every CLI command that talks to the local server resolves its host here.
pub fn discover_local_host(store: &Path, home: &Path, scope: HostScope) -> Result<ServerInstance> {
    let machine = machine_host_store(home);
    let same = hotsheet_sync::paths::canonicalize(store).ok()
        == hotsheet_sync::paths::canonicalize(&machine).ok()
        || store == machine;
    let candidates: Vec<&Path> = match (same, scope) {
        (true, _) => vec![machine.as_path()],
        (false, HostScope::Machine) => vec![machine.as_path(), store],
        (false, HostScope::Project) => vec![store, machine.as_path()],
    };
    let mut failures = Vec::new();
    for candidate in candidates {
        match discover_running_server(candidate, home) {
            Ok(server) => return Ok(server),
            Err(error) => failures.push(format!("{error:#}")),
        }
    }
    bail!(
        "no running Hot Sheet host found: open the Hot Sheet app, which runs the machine host, \
         or start one with `hotsheet-cli serve` ({})",
        failures.join("; ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-9ZMC7N: the server secret read from the instance record is redacted under
    /// `Debug`, and the record's plain-string field still parses to the same value.
    #[test]
    fn hs2_9zmc7n_server_instance_secret_is_redacted_and_still_parses() {
        let record = r#"{"pid":7,"url":"http://127.0.0.1:1","secret":"synthetic-bearer","store_path":"/s.hs2","index_path":"/i","started_at":"t","launcher":"cli"}"#;
        let server: ServerInstance = serde_json::from_str(record).unwrap();
        assert_eq!(server.secret.expose(), "synthetic-bearer");
        let printed = format!("{server:?} {server:#?}");
        assert!(!printed.contains("synthetic-bearer"), "{printed}");
        assert!(printed.contains("secret: <redacted>"), "{printed}");
    }

    #[test]
    fn retained_hook_discovers_replaced_server_route() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let store = root.path().join("tickets");
        write_record(&home, &store, std::process::id(), "test-secret");
        let first = discover_running_server(&store, &home).unwrap();
        assert_eq!(first.secret.expose(), "test-secret");

        let path = instance_path(&home, &store);
        std::fs::write(
            &path,
            serde_json::json!({
                "pid": std::process::id(),
                "url": "http://127.0.0.1:9797",
                "secret": "replacement-secret",
                "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
            })
            .to_string(),
        )
        .unwrap();
        let replacement = discover_running_server(&store, &home).unwrap();
        assert_eq!(replacement.url, "http://127.0.0.1:9797");
        assert_eq!(replacement.secret.expose(), "replacement-secret");

        std::fs::write(
            &path,
            serde_json::json!({
                "pid": std::process::id(),
                "url": "http://127.0.0.1:9797",
                "secret": "wrong-project",
                "store_path": root.path(),
            })
            .to_string(),
        )
        .unwrap();
        assert!(discover_running_server(&store, &home).is_err());
    }

    fn write_record(home: &Path, anchor: &Path, pid: u32, secret: &str) {
        std::fs::create_dir_all(anchor).unwrap();
        let path = instance_path(home, anchor);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            serde_json::json!({
                "pid": pid,
                "url": "http://127.0.0.1:8787",
                "secret": secret,
                "store_path": hotsheet_sync::paths::canonicalize(anchor).unwrap(),
            })
            .to_string(),
        )
        .unwrap();
    }

    /// A pid no live process holds, so the record reads as stale.
    #[cfg(unix)]
    const DEAD_PID: u32 = i32::MAX as u32;

    #[test]
    fn hs2_vg3e8n_per_store_host_wins_for_project_and_machine_host_for_host_wide() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let store = root.path().join("project.hs2");
        write_record(&home, &store, std::process::id(), "per-store");

        // Only a per-store host: both scopes reach it.
        for scope in [HostScope::Project, HostScope::Machine] {
            let server = discover_local_host(&store, &home, scope).unwrap();
            assert_eq!(server.secret.expose(), "per-store");
            assert!(server.anchors(&store));
        }

        // With the machine host also running, host-wide routes prefer it.
        write_record(
            &home,
            &machine_host_store(&home),
            std::process::id(),
            "machine",
        );
        assert_eq!(
            discover_local_host(&store, &home, HostScope::Project)
                .unwrap()
                .secret
                .expose(),
            "per-store"
        );
        assert_eq!(
            discover_local_host(&store, &home, HostScope::Machine)
                .unwrap()
                .secret
                .expose(),
            "machine"
        );
    }

    #[test]
    fn hs2_vg3e8n_bootstrap_only_host_serves_a_project_store() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let store = root.path().join("project.hs2");
        std::fs::create_dir_all(&store).unwrap();
        let machine = machine_host_store(&home);
        write_record(&home, &machine, std::process::id(), "machine");

        for scope in [HostScope::Project, HostScope::Machine] {
            let server = discover_local_host(&store, &home, scope).unwrap();
            assert_eq!(server.secret.expose(), "machine");
            assert!(server.anchors(&machine));
            assert!(!server.anchors(&store));
        }
        // Selecting the anchor itself resolves to the same host.
        assert_eq!(
            discover_local_host(&machine, &home, HostScope::Project)
                .unwrap()
                .secret
                .expose(),
            "machine"
        );
    }

    #[cfg(unix)]
    #[test]
    fn hs2_vg3e8n_stale_bootstrap_record_is_not_a_host() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let store = root.path().join("project.hs2");
        std::fs::create_dir_all(&store).unwrap();
        write_record(&home, &machine_host_store(&home), DEAD_PID, "stale");

        for scope in [HostScope::Project, HostScope::Machine] {
            let message = format!(
                "{:#}",
                discover_local_host(&store, &home, scope).unwrap_err()
            );
            assert!(message.contains("machine host"), "{message}");
            assert!(message.contains("stale"), "{message}");
        }

        // A live per-store host still answers past the stale machine record.
        write_record(&home, &store, std::process::id(), "per-store");
        assert_eq!(
            discover_local_host(&store, &home, HostScope::Machine)
                .unwrap()
                .secret
                .expose(),
            "per-store"
        );
    }

    #[test]
    fn hs2_vg3e8n_no_host_names_the_machine_host_and_both_records() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let store = root.path().join("project.hs2");
        std::fs::create_dir_all(&store).unwrap();

        let message = format!(
            "{:#}",
            discover_local_host(&store, &home, HostScope::Project).unwrap_err()
        );
        assert!(
            message.contains("no running Hot Sheet host found"),
            "{message}"
        );
        assert!(message.contains("machine host"), "{message}");
        assert!(message.contains("hotsheet-cli serve"), "{message}");
        let store_record = instance_path(&home, &store);
        let machine_record = instance_path(&home, &machine_host_store(&home));
        assert!(
            message.contains(&store_record.display().to_string()),
            "{message}"
        );
        assert!(
            message.contains(&machine_record.display().to_string()),
            "{message}"
        );
    }
}
