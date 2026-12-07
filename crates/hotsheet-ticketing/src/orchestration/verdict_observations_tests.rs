//! HS2-K8AJBK: the hosted gate-verdict projection. Synthetic sources and tickets only.

use super::*;
use crate::checkouts::CheckoutRegistry;
use crate::orchestration::milestone_red_gates;

const NOW: u64 = 1_000_000;
const OWNER: &str = "cert-synthetic-owner";
const OTHER: &str = "browser-synthetic-other";

fn sources() -> Vec<String> {
    vec!["source-a".into(), "source-b".into()]
}

fn verdict(connection: &str, native: &str, red: bool, at: u64) -> ObservedVerdict {
    ObservedVerdict {
        connection_id: connection.into(),
        native_id: native.into(),
        verdict: if red {
            GateVerdict::Red
        } else {
            GateVerdict::Clear
        },
        ordered_at_ms: at,
    }
}

fn push(sequence: u64, verdicts: Vec<ObservedVerdict>) -> ObservedVerdicts {
    ObservedVerdicts {
        sequence,
        ttl_ms: Some(60_000),
        verdicts,
    }
}

#[test]
fn hs2_k8ajbk_red_newer_clear_stale_repeat_renewal_and_withdrawal() {
    let mut file = VerdictFile::default();
    let red = file
        .apply(
            OWNER,
            push(1, vec![verdict("source-a", "7", true, 10)]),
            &sources(),
            NOW,
        )
        .unwrap();
    assert_eq!((red.outcome.as_str(), red.material), ("stored", true));

    // A newer clear replaces the red.
    let clear = file
        .apply(
            OWNER,
            push(2, vec![verdict("source-a", "7", false, 20)]),
            &sources(),
            NOW + 1,
        )
        .unwrap();
    assert!(clear.material);
    assert_eq!(
        file.live(NOW + 1)[0].verdicts[0].verdict,
        GateVerdict::Clear
    );

    // An older or repeated delivery cannot restore the red.
    for sequence in [1, 2] {
        let stale = file
            .apply(
                OWNER,
                push(sequence, vec![verdict("source-a", "7", true, 10)]),
                &sources(),
                NOW + 2,
            )
            .unwrap();
        assert_eq!((stale.outcome.as_str(), stale.material), ("stale", false));
        assert_eq!(
            file.live(NOW + 2)[0].verdicts[0].verdict,
            GateVerdict::Clear
        );
    }

    // An identical renewal only extends the expiry.
    let renewed = file
        .apply(
            OWNER,
            push(3, vec![verdict("source-a", "7", false, 20)]),
            &sources(),
            NOW + 30_000,
        )
        .unwrap();
    assert_eq!(
        (renewed.outcome.as_str(), renewed.material),
        ("stored", false)
    );
    assert_eq!(renewed.expires_at_ms, Some(NOW + 90_000));

    // Order within a push does not make a renewal material.
    file.apply(
        OWNER,
        push(
            4,
            vec![
                verdict("source-b", "1", true, 5),
                verdict("source-a", "7", false, 20),
            ],
        ),
        &sources(),
        NOW + 30_001,
    )
    .unwrap();
    let reordered = file
        .apply(
            OWNER,
            push(
                5,
                vec![
                    verdict("source-a", "7", false, 20),
                    verdict("source-b", "1", true, 5),
                ],
            ),
            &sources(),
            NOW + 30_002,
        )
        .unwrap();
    assert!(!reordered.material);

    let withdrawn = file
        .apply(OWNER, push(6, vec![]), &sources(), NOW + 30_003)
        .unwrap();
    assert_eq!(
        (withdrawn.outcome.as_str(), withdrawn.material),
        ("withdrawn", true)
    );
    assert!(file.live(NOW + 30_003).is_empty());
    // Withdrawing nothing is quiet.
    let again = file
        .apply(OWNER, push(7, vec![]), &sources(), NOW + 30_004)
        .unwrap();
    assert!(!again.material);
}

#[test]
fn hs2_k8ajbk_entries_are_scoped_by_requester_and_source_and_expire() {
    let mut file = VerdictFile::default();
    file.apply(
        OWNER,
        push(9, vec![verdict("source-a", "7", true, 10)]),
        &sources(),
        NOW,
    )
    .unwrap();
    // Another requester's lower sequence is its own fence, not the first owner's.
    let other = file
        .apply(
            OTHER,
            push(
                1,
                vec![
                    verdict("source-b", "7", false, 30),
                    verdict("source-unknown", "7", true, 40),
                ],
            ),
            &sources(),
            NOW,
        )
        .unwrap();
    assert_eq!(
        (other.accepted, other.dropped, other.material),
        (1, 1, true)
    );
    let live = file.live(NOW);
    assert_eq!(live.len(), 2);
    assert_eq!(live[0].requester, OWNER);
    assert_eq!(live[1].verdicts, [verdict("source-b", "7", false, 30)]);
    assert_eq!(file.next_expiry(NOW), Some(NOW + 60_000));
    assert!(file.live(NOW + 60_000).is_empty());
    assert_eq!(file.next_expiry(NOW + 60_000), None);

    // A push whose every verdict names another source stores nothing live.
    let mut fresh = VerdictFile::default();
    let foreign = fresh
        .apply(
            OWNER,
            push(1, vec![verdict("source-z", "1", true, 1)]),
            &sources(),
            NOW,
        )
        .unwrap();
    assert!(!foreign.material);
    assert!(fresh.live(NOW).is_empty());
}

#[test]
fn hs2_k8ajbk_rejects_unauthenticated_duplicate_malformed_and_unbounded_pushes() {
    let mut file = VerdictFile::default();
    let one = || push(1, vec![verdict("source-a", "7", true, 1)]);
    for requester in ["", "has space", &"x".repeat(161)] {
        assert!(file.apply(requester, one(), &sources(), NOW).is_err());
    }
    let duplicate = push(
        1,
        vec![
            verdict("source-a", "7", true, 1),
            verdict("source-a", "7", false, 2),
        ],
    );
    assert!(file.apply(OWNER, duplicate, &sources(), NOW).is_err());
    for (connection, native) in [
        ("source a", "7"),
        ("source-a", ""),
        ("source-a", "line\nbreak"),
    ] {
        assert!(
            file.apply(
                OWNER,
                push(1, vec![verdict(connection, native, true, 1)]),
                &sources(),
                NOW
            )
            .is_err()
        );
    }
    let many = (0..=MAX_OBSERVED_VERDICTS)
        .map(|n| verdict("source-a", &n.to_string(), true, 1))
        .collect();
    assert!(file.apply(OWNER, push(1, many), &sources(), NOW).is_err());
    for n in 0..MAX_OBSERVATION_OWNERS {
        file.apply(&format!("cert-owner-{n}"), one(), &sources(), NOW)
            .unwrap();
    }
    assert!(matches!(
        file.apply(OWNER, one(), &sources(), NOW),
        Err(OrchestrationError::Capacity)
    ));
    // The body cannot name its owner: unknown fields are refused on the wire.
    assert!(
        serde_json::from_value::<ObservedVerdicts>(serde_json::json!({
            "sequence": 1, "verdicts": [], "owner_server_id": "spoofed"
        }))
        .is_err()
    );
}

#[test]
fn hs2_k8ajbk_stored_verdicts_drive_milestone_risk_and_report_deadlines() {
    let home = tempfile::tempdir().unwrap();
    let checkouts = CheckoutRegistry::new(home.path().join("checkouts.json"));
    let store = VerdictObservations::new(home.path());
    let checkout = "synthetic-checkout-0123456789ab";
    assert!(milestone_red_gates(home.path(), &checkouts, checkout, NOW).is_empty());
    store
        .put(
            checkout,
            OWNER,
            push(
                1,
                vec![
                    verdict("source-a", "7", true, 10),
                    verdict("source-b", "7", false, 10),
                ],
            ),
            &sources(),
            NOW,
        )
        .unwrap();
    assert_eq!(
        milestone_red_gates(home.path(), &checkouts, checkout, NOW),
        ["source-a:7".to_owned()].into()
    );
    assert_eq!(store.deadlines(NOW), [(checkout.to_owned(), NOW + 60_000)]);

    // A newer clear from another machine wins over the older red; an older one does not.
    store
        .put(
            checkout,
            OTHER,
            push(1, vec![verdict("source-a", "7", false, 5)]),
            &sources(),
            NOW,
        )
        .unwrap();
    assert!(milestone_red_gates(home.path(), &checkouts, checkout, NOW).contains("source-a:7"));
    store
        .put(
            checkout,
            OTHER,
            push(2, vec![verdict("source-a", "7", false, 11)]),
            &sources(),
            NOW,
        )
        .unwrap();
    assert!(milestone_red_gates(home.path(), &checkouts, checkout, NOW).is_empty());

    // Expiry removes the verdicts and, once pruned, the file.
    assert!(milestone_red_gates(home.path(), &checkouts, checkout, NOW + 60_000).is_empty());
    assert!(store.live(checkout, NOW + 60_000).is_empty());
    assert!(store.deadlines(NOW + 60_000).is_empty());
    assert!(!store.directory().join(format!("{checkout}.json")).exists());
}
