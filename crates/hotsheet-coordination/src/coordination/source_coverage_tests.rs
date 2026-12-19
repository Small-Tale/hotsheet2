//! HS2-SFQ7C0: an external source is covered only while it has verified change
//! delivery, a bound claim backend and an Up Next selector; otherwise it stays
//! uncovered and `finish drained` stays fenced. Every source, key reference and
//! ticket here is synthetic.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use hotsheet_ticketing::ProviderConnection;
use hotsheet_ticketing::claim_backends::{BackendConfiguration, BackendKind, Scope};
use hotsheet_ticketing::watch_proofs::{self, WatchProof};
use serde_json::json;

use super::contract::{SourceConfiguration, SourceSupport};
use super::source_support::{ExternalFacts, covered_external, reports_with};
use super::tests::{NOW, fixture, register};
use super::*;

fn source(id: &str, provider: &str) -> ProviderConnection {
    ProviderConnection {
        id: id.into(),
        provider: provider.into(),
        locator: if provider == "jira" {
            "SYN"
        } else {
            "synthetic/app"
        }
        .into(),
        name: None,
        default: false,
        disabled: false,
        settings: json!({
            "base_url": "http://127.0.0.1:9",
            "api_base": "http://127.0.0.1:9",
            "email": "fixture@example.test",
            "webhook": {"secret": "synthetic-hook"},
        }),
    }
}

fn proof_of(connection: &ProviderConnection) -> WatchProof {
    WatchProof {
        connection_id: connection.id.clone(),
        provider: connection.provider.clone(),
        locator: connection.locator.clone(),
        secret_ref: "synthetic-hook".into(),
        verified_at: "2026-12-19T00:00:00Z".into(),
    }
}

fn facts(bound: &[&ProviderConnection], proven: &[WatchProof]) -> ExternalFacts {
    let mut proofs: BTreeMap<String, Vec<WatchProof>> = BTreeMap::new();
    for proof in proven {
        proofs
            .entry(proof.connection_id.clone())
            .or_default()
            .push(proof.clone());
    }
    ExternalFacts {
        bound: bound.iter().map(|c| c.id.clone()).collect(),
        proofs,
    }
}

fn entry<'a>(reports: &'a [SourceSupport], id: &str) -> &'a SourceSupport {
    reports.iter().find(|r| r.connection_id == id).unwrap()
}

#[test]
fn hs2_sfq7c0_only_bound_up_next_sources_with_a_live_proof_are_covered() {
    let path = tempfile::tempdir().unwrap();
    let github = source("github", "github");
    let jira = source("jira", "jira");
    let gitlab = source("gitlab", "gitlab");
    let all = [github.clone(), jira.clone(), gitlab.clone()];
    let proofs = [proof_of(&github), proof_of(&jira), proof_of(&gitlab)];
    let report = reports_with(
        Some("selected"),
        path.path(),
        &all,
        &[],
        &facts(&[&github, &jira, &gitlab], &proofs),
    );
    for id in ["github", "jira"] {
        let e = entry(&report, id);
        assert!(e.queue_observed && e.claim_verification && e.event_subscription);
        assert!(e.reasons.is_empty(), "{id}: {:?}", e.reasons);
    }
    // GitLab has no Up Next selector: verified delivery and claims are not enough.
    let e = entry(&report, "gitlab");
    assert!(e.claim_verification && e.event_subscription && !e.queue_observed);
    assert_eq!(e.reasons, ["up_next_unsupported"]);
    assert_eq!(
        covered_external(&report).into_iter().collect::<Vec<_>>(),
        ["github", "jira"]
    );
    // The selected local source is never "external covered".
    assert!(!covered_external(&report).contains("selected"));
}

#[test]
fn hs2_sfq7c0_each_missing_condition_keeps_the_source_uncovered() {
    let path = tempfile::tempdir().unwrap();
    let jira = source("jira", "jira");
    let proof = proof_of(&jira);
    let check = |connection: &ProviderConnection, facts: &ExternalFacts, reason: &str| {
        let report = reports_with(
            None,
            path.path(),
            std::slice::from_ref(connection),
            &[],
            facts,
        );
        let e = entry(&report, &connection.id);
        assert!(!e.queue_observed, "{reason}");
        assert!(e.reasons.iter().any(|r| r == reason), "{:?}", e.reasons);
        assert!(covered_external(&report).is_empty());
    };
    // Unbound: no process claims.
    check(
        &jira,
        &facts(&[], std::slice::from_ref(&proof)),
        "native_claims_unsupported",
    );
    // No live proof (no server, a restart, or never verified).
    check(
        &jira,
        &facts(&[&jira], &[]),
        "coordination_events_unavailable",
    );
    // A proof for another key reference, locator or provider has lapsed.
    for lapsed in [
        WatchProof {
            secret_ref: "rotated-hook".into(),
            ..proof.clone()
        },
        WatchProof {
            locator: "OTHER".into(),
            ..proof.clone()
        },
        WatchProof {
            provider: "gitlab".into(),
            ..proof.clone()
        },
    ] {
        check(
            &jira,
            &facts(&[&jira], &[lapsed]),
            "coordination_events_unavailable",
        );
    }
    // A source whose webhook is no longer configured.
    let mut unhooked = jira.clone();
    unhooked.settings["webhook"] = json!({});
    check(
        &unhooked,
        &facts(&[&unhooked], std::slice::from_ref(&proof)),
        "coordination_events_unavailable",
    );
    // Disabled.
    let mut disabled = jira.clone();
    disabled.disabled = true;
    check(
        &disabled,
        &facts(&[&disabled], std::slice::from_ref(&proof)),
        "source_disabled",
    );
    // Checkout metadata disagrees with the connection.
    let linked: checkouts::Checkout = serde_json::from_value(json!({
        "id": "synthetic", "root": "unused", "alias": "synthetic",
        "sources": [{"connection_id": "jira", "provider": "jira", "locator": "MOVED"}],
    }))
    .unwrap();
    let report = reports_with(
        None,
        path.path(),
        std::slice::from_ref(&jira),
        &[linked],
        &facts(&[&jira], std::slice::from_ref(&proof)),
    );
    let e = entry(&report, "jira");
    assert_eq!(e.configuration, SourceConfiguration::Reconfigured);
    assert!(!e.queue_observed && covered_external(&report).is_empty());
}

/// A synthetic live server under `home`: an instance record naming this test process.
fn live_server(home: &Path, at: SystemTime) {
    let dir = home.join("instances");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("synthetic.json");
    fs::write(
        &path,
        json!({
            "pid": std::process::id(),
            "url": "http://127.0.0.1:9",
            "secret": "synthetic-bearer",
            "store_path": "/nonexistent-synthetic-store",
        })
        .to_string(),
    )
    .unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

fn bind(home: &Path, connection_id: &str) {
    Scope::Machine {
        home: home.to_path_buf(),
    }
    .update(|registry| {
        registry.upsert_configuration(BackendConfiguration::new("shared", BackendKind::Local)?)?;
        registry.bind_source(connection_id, "shared");
        Ok(())
    })
    .unwrap();
}

#[derive(Default)]
struct FakeQueue {
    reads: Mutex<Vec<String>>,
    result: Mutex<Option<Result<ExternalQueueState, String>>>,
}

impl ExternalQueueProbe for FakeQueue {
    fn read(&self, connection_id: &str) -> Result<ExternalQueueState, String> {
        self.reads.lock().unwrap().push(connection_id.to_owned());
        self.result
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| Ok(ExternalQueueState::default()))
    }
}

#[test]
fn hs2_sfq7c0_snapshot_covers_a_verified_bound_source_until_its_proof_lapses() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    let home = c.registry_home.clone();
    let jira = source("jira", "jira");
    let gitlab = source("gitlab", "gitlab");
    let registry =
        hotsheet_ticketing::ProviderConfigRegistry::for_store_in(&home, &c.source).unwrap();
    registry.save(&[jira.clone(), gitlab.clone()]).unwrap();
    let before = c.snapshot(NOW).unwrap();
    assert_eq!(before.uncovered_sources, ["gitlab", "jira"]);

    bind(&home, "jira");
    bind(&home, "gitlab");
    // Bound alone is not enough: no server verified a delivery.
    assert_eq!(
        c.snapshot(NOW).unwrap().uncovered_sources,
        ["gitlab", "jira"]
    );
    live_server(&home, SystemTime::now() - Duration::from_secs(60));
    watch_proofs::publish(
        &home,
        std::process::id(),
        &[proof_of(&jira), proof_of(&gitlab)],
    )
    .unwrap();
    let covered = c.snapshot(NOW).unwrap();
    // GitLab stays uncovered for automatic dispatch: it has no Up Next selector.
    assert_eq!(covered.uncovered_sources, ["gitlab"]);
    assert_eq!(covered.coverage_gaps.len(), 1);
    assert_eq!(covered.coverage_gaps[0].details, ["up_next_unsupported"]);
    assert!(entry(&covered.source_support, "jira").queue_observed);
    assert_ne!(covered.cursor, before.cursor);
    // Coverage fences drained only; mailbox assignment of provider tickets stays refused.
    let refusal = c.unsupported_source("jira").unwrap();
    assert!(refusal.contains("covered for drained only"), "{refusal}");
    assert!(refusal.contains("unsupported"), "{refusal}");

    // A server restart: the instance record is newer than every published proof.
    live_server(&home, SystemTime::now() + Duration::from_secs(60));
    assert_eq!(
        c.snapshot(NOW).unwrap().uncovered_sources,
        ["gitlab", "jira"]
    );
    // The restarted server's own verified delivery covers it again.
    live_server(&home, SystemTime::now() - Duration::from_secs(60));
    watch_proofs::publish(&home, std::process::id(), &[proof_of(&jira)]).unwrap();
    assert_eq!(c.snapshot(NOW).unwrap().uncovered_sources, ["gitlab"]);
    // A stopped server removes its instance record.
    fs::remove_file(home.join("instances/synthetic.json")).unwrap();
    assert_eq!(
        c.snapshot(NOW).unwrap().uncovered_sources,
        ["gitlab", "jira"]
    );
    live_server(&home, SystemTime::now() - Duration::from_secs(60));
    assert_eq!(c.snapshot(NOW).unwrap().uncovered_sources, ["gitlab"]);
    // A changed webhook key reference lapses the proof.
    let mut rotated = jira.clone();
    rotated.settings["webhook"]["secret"] = json!("rotated-hook");
    registry.save(&[rotated, gitlab.clone()]).unwrap();
    assert_eq!(
        c.snapshot(NOW).unwrap().uncovered_sources,
        ["gitlab", "jira"]
    );
    // The diagnostic names the missing condition.
    assert!(
        c.unsupported_source("jira")
            .unwrap()
            .contains("coordination_events_unavailable")
    );
}

#[test]
fn hs2_sfq7c0_finish_drained_reads_each_covered_source_once_and_fails_closed() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    let home = c.registry_home.clone();
    let jira = source("jira", "jira");
    hotsheet_ticketing::ProviderConfigRegistry::for_store_in(&home, &c.source)
        .unwrap()
        .save(std::slice::from_ref(&jira))
        .unwrap();
    bind(&home, "jira");
    live_server(&home, SystemTime::now() - Duration::from_secs(60));
    watch_proofs::publish(&home, std::process::id(), &[proof_of(&jira)]).unwrap();
    assert!(c.snapshot(NOW).unwrap().uncovered_sources.is_empty());

    // No probe: a covered source cannot be declared drained.
    let refusal = c.finish("i", "generation-1", NOW, "drained").unwrap_err();
    assert!(
        refusal.to_string().contains("covered source 'jira'"),
        "{refusal}"
    );
    let probe = FakeQueue::default();
    for (result, expected) in [
        (
            Err("synthetic provider outage".to_owned()),
            "could not confirm its Up Next and claims",
        ),
        (
            Ok(ExternalQueueState {
                up_next: vec!["SYN-1".into()],
                live_claims: vec![],
            }),
            "Up Next is not drained in source 'jira'",
        ),
        (
            Ok(ExternalQueueState {
                up_next: vec![],
                live_claims: vec!["tickets.jira/SYN-2".into()],
            }),
            "live ticket claims remain in flight in source 'jira'",
        ),
    ] {
        *probe.result.lock().unwrap() = Some(result);
        let refusal = c
            .finish_with_probe("i", "generation-1", NOW, "drained", Some(&probe))
            .unwrap_err();
        assert!(refusal.to_string().contains(expected), "{refusal}");
    }
    assert_eq!(probe.reads.lock().unwrap().len(), 3);
    let reads = probe.reads.lock().unwrap().len();
    // An empty queue and no live claims: drained.
    *probe.result.lock().unwrap() = None;
    c.finish_with_probe("i", "generation-1", NOW, "drained", Some(&probe))
        .unwrap();
    assert_eq!(probe.reads.lock().unwrap().len(), reads + 1);
}

#[test]
fn hs2_sfq7c0_blocked_finish_and_uncovered_sources_never_read_providers() {
    let (_root, c) = fixture();
    register(&c, Role::Integrator, "i", "generation-1", NOW);
    let home = c.registry_home.clone();
    let jira = source("jira", "jira");
    hotsheet_ticketing::ProviderConfigRegistry::for_store_in(&home, &c.source)
        .unwrap()
        .save(std::slice::from_ref(&jira))
        .unwrap();
    let probe = FakeQueue::default();
    // Uncovered (no binding, no proof): drained is fenced before any read.
    let refusal = c
        .finish_with_probe("i", "generation-1", NOW, "drained", Some(&probe))
        .unwrap_err();
    assert!(refusal.to_string().contains("not covered"), "{refusal}");
    bind(&home, "jira");
    live_server(&home, SystemTime::now() - Duration::from_secs(60));
    watch_proofs::publish(&home, std::process::id(), &[proof_of(&jira)]).unwrap();
    c.finish_with_probe("i", "generation-1", NOW, "blocked", Some(&probe))
        .unwrap();
    assert!(probe.reads.lock().unwrap().is_empty());
}
