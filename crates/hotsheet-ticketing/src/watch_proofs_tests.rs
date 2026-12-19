//! HS2-SFQ7C0: published watch proofs count only for live, current server processes.

use std::time::{Duration, SystemTime};

use super::*;

fn proof(id: &str) -> WatchProof {
    WatchProof {
        connection_id: id.into(),
        provider: "jira".into(),
        locator: "https://jira.example.test/projects/SYN".into(),
        secret_ref: "synthetic-hook".into(),
        verified_at: "2026-12-19T00:00:00Z".into(),
    }
}

fn instance(home: &Path, name: &str, pid: u32, at: SystemTime) {
    let dir = home.join("instances");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.json"));
    std::fs::write(
        &path,
        format!("{{\"pid\":{pid},\"url\":\"http://127.0.0.1:1\"}}"),
    )
    .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

fn age(home: &Path, pid: u32, at: SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(proof_path(home, pid))
        .unwrap()
        .set_modified(at)
        .unwrap();
}

#[test]
fn hs2_sfq7c0_live_server_proofs_are_read_by_connection() {
    let home = tempfile::tempdir().unwrap();
    let past = SystemTime::now() - Duration::from_secs(60);
    instance(home.path(), "a", 41, past);
    publish(home.path(), 41, &[proof("jira-b"), proof("github-a")]).unwrap();
    let live = live_proofs(home.path(), |pid| pid == 41);
    assert_eq!(
        live.keys().map(String::as_str).collect::<Vec<_>>(),
        ["github-a", "jira-b"]
    );
    assert_eq!(live["jira-b"], vec![proof("jira-b")]);
}

#[test]
fn hs2_sfq7c0_dead_or_unregistered_servers_prove_nothing() {
    let home = tempfile::tempdir().unwrap();
    let past = SystemTime::now() - Duration::from_secs(60);
    // Registered but no longer running.
    instance(home.path(), "a", 41, past);
    publish(home.path(), 41, &[proof("jira-a")]).unwrap();
    // Running but with no instance record (a graceful stop removes the record).
    publish(home.path(), 42, &[proof("jira-b")]).unwrap();
    assert!(live_proofs(home.path(), |pid| pid == 42).is_empty());
    assert!(live_proofs(home.path(), |_| false).is_empty());
}

#[test]
fn hs2_sfq7c0_a_proof_older_than_the_instance_record_is_stale() {
    let home = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    publish(home.path(), 41, &[proof("jira-a")]).unwrap();
    age(home.path(), 41, now - Duration::from_secs(120));
    // A restarted server reused pid 41 and registered after the old proof.
    instance(home.path(), "a", 41, now - Duration::from_secs(60));
    assert!(live_proofs(home.path(), |pid| pid == 41).is_empty());
    // Its own first verified delivery republishes the set.
    publish(home.path(), 41, &[proof("jira-a")]).unwrap();
    assert_eq!(live_proofs(home.path(), |pid| pid == 41).len(), 1);
}

#[test]
fn hs2_sfq7c0_empty_set_removes_the_file_and_bad_files_are_ignored() {
    let home = tempfile::tempdir().unwrap();
    let past = SystemTime::now() - Duration::from_secs(60);
    instance(home.path(), "a", 41, past);
    publish(home.path(), 41, &[proof("jira-a")]).unwrap();
    publish(home.path(), 41, &[]).unwrap();
    assert!(!proof_path(home.path(), 41).exists());
    // Removing an absent file is not an error.
    publish(home.path(), 41, &[]).unwrap();
    let dir = proof_dir(home.path());
    std::fs::write(dir.join("41.json"), "not json").unwrap();
    std::fs::write(
        dir.join("43.json"),
        serde_json::json!({"schema": 1, "pid": 41, "proofs": [proof("jira-a")]}).to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("44.json"),
        serde_json::json!({"schema": 2, "pid": 44, "proofs": [proof("jira-a")]}).to_string(),
    )
    .unwrap();
    instance(home.path(), "b", 44, past);
    assert!(live_proofs(home.path(), |_| true).is_empty());
}

#[test]
fn hs2_sfq7c0_published_files_carry_no_key_values() {
    let home = tempfile::tempdir().unwrap();
    publish(home.path(), 41, &[proof("jira-a")]).unwrap();
    let text = std::fs::read_to_string(proof_path(home.path(), 41)).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let keys: Vec<_> = value["proofs"][0]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        keys,
        [
            "connection_id",
            "locator",
            "provider",
            "secret_ref",
            "verified_at"
        ]
    );
}
