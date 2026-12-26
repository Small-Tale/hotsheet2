//! HS2-H1CBM8: a code handoff carries its admitted completion operation only at pool
//! schema ten, older pools need the one-time upgrade acknowledgement, and `batch_open`
//! copies the operation into the batch ledger. Synthetic data only.

use std::fs;

use hotsheet_model::Ulid;

use super::batch::{LEDGER_FILE, LEDGER_VERSION_COMPLETION};
use super::strategy::CircuitBreaker;
use super::tests::{NOW, SHA, assignment, fixture, register};
use super::*;

const LIMITS: CircuitBreaker = CircuitBreaker {
    max_red_batches: 2,
    max_red_minutes: 120,
};

fn batch_pool() -> (tempfile::TempDir, Coordinator) {
    let (root, c) = fixture();
    c.register_with_strategy(
        Role::Integrator,
        "integrator",
        "generation-1",
        NOW,
        3600,
        ReturnRoute::HumanRelay,
        StrategyRequest {
            requested: Some(IntegrationStrategy::Batch),
            default: IntegrationStrategy::Serial,
            all_participants_upgraded: true,
        },
    )
    .unwrap();
    for (id, worker) in [("a0", "worker-0"), ("a1", "worker-1")] {
        register(&c, Role::Worker, worker, "generation-1", NOW);
        c.assign(
            "integrator",
            "generation-1",
            NOW,
            assignment(id, worker, &format!("native-{id}")),
        )
        .unwrap();
        c.worker_transition(worker, "generation-1", id, Phase::Accepted, None)
            .unwrap();
    }
    (root, c)
}

fn pool_json(c: &Coordinator) -> serde_json::Value {
    serde_json::from_slice(&fs::read(c.directory.join("state.json")).unwrap()).unwrap()
}

#[test]
fn hs2_h1cbm8_admitted_handoff_needs_the_one_time_schema_ten_upgrade() {
    let (_root, c) = batch_pool();
    let before = c.state().unwrap();
    assert!(before.version < COMPLETION_ADMISSION_SCHEMA);
    let operation = Ulid::new();

    // Without the acknowledgement the older pool is refused and left unchanged.
    let refused = c
        .worker_admitted_handoff(
            "worker-0",
            "generation-1",
            "a0",
            SHA.into(),
            operation,
            false,
        )
        .unwrap_err();
    assert!(
        refused.to_string().contains("--all-participants-upgraded")
            && refused.to_string().contains("upgrade hotsheet-cli"),
        "{refused}"
    );
    assert_eq!(c.state().unwrap(), before);

    c.worker_admitted_handoff(
        "worker-0",
        "generation-1",
        "a0",
        SHA.into(),
        operation,
        true,
    )
    .unwrap();
    let state = c.state().unwrap();
    assert_eq!(state.version, COMPLETION_ADMISSION_SCHEMA);
    assert_eq!(
        state.assignments["a0"]
            .handoff
            .as_ref()
            .and_then(HandoffEvidence::completion_operation),
        Some(operation.to_string().as_str())
    );
    let json = pool_json(&c);
    assert_eq!(
        json["assignments"]["a0"]["handoff"],
        serde_json::json!({
            "kind": "code", "commit": SHA, "completion_operation": operation.to_string()
        })
    );

    // A replay is idempotent; once the pool is at schema ten no acknowledgement is needed.
    c.worker_admitted_handoff(
        "worker-0",
        "generation-1",
        "a0",
        SHA.into(),
        operation,
        false,
    )
    .unwrap();
    c.worker_admitted_handoff(
        "worker-1",
        "generation-1",
        "a1",
        SHA.into(),
        Ulid::new(),
        false,
    )
    .unwrap();
    assert_eq!(c.state().unwrap().version, COMPLETION_ADMISSION_SCHEMA);
}

#[test]
fn hs2_h1cbm8_plain_code_handoffs_keep_their_schema_and_bytes() {
    let (_root, c) = batch_pool();
    let version = c.state().unwrap().version;
    c.worker_transition(
        "worker-0",
        "generation-1",
        "a0",
        Phase::Handoff,
        Some(SHA.into()),
    )
    .unwrap();
    assert_eq!(c.state().unwrap().version, version);
    assert_eq!(
        pool_json(&c)["assignments"]["a0"]["handoff"],
        serde_json::json!({ "kind": "code", "commit": SHA })
    );
    // Evidence written by an older executable still reads as a plain code handoff.
    let old: HandoffEvidence =
        serde_json::from_value(serde_json::json!({ "kind": "code", "commit": SHA })).unwrap();
    assert_eq!(old.completion_operation(), None);
}

#[test]
fn hs2_h1cbm8_the_schema_fence_and_operation_shape_are_enforced() {
    let (_root, c) = batch_pool();
    // A malformed operation never reaches the pool.
    let state = c.state().unwrap();
    let mut forged = state.clone();
    forged.assignments.get_mut("a0").unwrap().handoff = Some(HandoffEvidence::Code {
        commit: SHA.into(),
        completion_operation: Some(Ulid::new().to_string()),
    });
    forged.version = COMPLETION_ADMISSION_SCHEMA - 1;
    let fenced = Coordinator::schema_fence(&forged).unwrap_err();
    assert!(fenced.to_string().contains("schema 10"), "{fenced}");
    forged.version = COMPLETION_ADMISSION_SCHEMA;
    Coordinator::schema_fence(&forged).unwrap();

    // A newer pool is refused with the upgrade step and is never rewritten.
    let path = c.directory.join("state.json");
    let mut future = pool_json(&c);
    future["version"] = serde_json::json!(COMPLETION_ADMISSION_SCHEMA + 1);
    let bytes = serde_json::to_vec(&future).unwrap();
    fs::write(&path, &bytes).unwrap();
    let refused = c.state().unwrap_err();
    assert!(
        matches!(refused, CoordinationError::UnsupportedVersion(_))
            && refused.to_string().contains(
                "pool schema 11 is not supported by this executable; upgrade hotsheet-cli"
            ),
        "{refused}"
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn hs2_h1cbm8_a_handoff_operation_must_be_an_exact_ulid() {
    let (_root, c) = batch_pool();
    let before = c.state().unwrap();
    let error = c
        .worker_handoff_transition(
            "worker-0",
            "generation-1",
            "a0",
            Phase::Handoff,
            Some(HandoffEvidence::Code {
                commit: SHA.into(),
                completion_operation: Some("not-a-ulid".into()),
            }),
            true,
        )
        .unwrap_err();
    assert!(error.to_string().contains("exact ULID"), "{error}");
    assert_eq!(c.state().unwrap(), before);
}

#[test]
fn hs2_h1cbm8_batch_open_copies_each_admitted_operation_into_the_ledger() {
    let (_root, c) = batch_pool();
    let operation = Ulid::new();
    c.worker_admitted_handoff(
        "worker-0",
        "generation-1",
        "a0",
        SHA.into(),
        operation,
        true,
    )
    .unwrap();
    c.worker_transition(
        "worker-1",
        "generation-1",
        "a1",
        Phase::Handoff,
        Some(SHA.into()),
    )
    .unwrap();
    let manifest = c
        .batch_open(
            "integrator",
            "generation-1",
            NOW,
            "batch-1",
            vec![
                ("a0".into(), vec!["src/a0.rs".into()]),
                ("a1".into(), vec!["src/a1.rs".into()]),
            ],
            LIMITS,
        )
        .unwrap();
    let operations: Vec<Option<String>> = manifest
        .tickets
        .iter()
        .map(|member| member.completion_operation.clone())
        .collect();
    assert_eq!(operations, vec![Some(operation.to_string()), None]);
    let ledger = c.batch_ledger().unwrap().unwrap();
    assert!(ledger.version >= LEDGER_VERSION_COMPLETION);
    let raw: serde_json::Value =
        serde_json::from_slice(&fs::read(c.directory.join(LEDGER_FILE)).unwrap()).unwrap();
    assert_eq!(
        raw["batches"]["batch-1"]["tickets"][0]["completion_operation"],
        serde_json::json!(operation.to_string())
    );
    // Abort returns members with their admitted handoff intact for a later batch.
    c.batch_abort("integrator", "generation-1", NOW, "batch-1", "smoke failed")
        .unwrap();
    assert_eq!(
        c.state().unwrap().assignments["a0"]
            .handoff
            .as_ref()
            .and_then(HandoffEvidence::completion_operation),
        Some(operation.to_string().as_str())
    );
}
