use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use hotsheet_extsync::{GitHubTransport, HttpResponse, JiraConfig, JiraProvider};
use hotsheet_ticketing::checkouts::TicketSource;
use hotsheet_ticketing::{FsStore, ProviderConnection, StoreMetadata};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc2822;

use super::{AdvisoryClaimEvent, AdvisoryClaimEventKind, AppState, TicketRef, safe_claim_worker};

struct ClaimProperty {
    event: AdvisoryClaimEvent,
    key: String,
    date: String,
    change_on_read: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    reads: AtomicUsize,
}

impl GitHubTransport for ClaimProperty {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        _: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        assert_eq!(method, "GET", "routing must only read provider properties");
        self.reads.fetch_add(1, Ordering::SeqCst);
        let body = if url.ends_with("/issue/ENG-9/properties") {
            json!({"keys":[{"key": self.key}]})
        } else {
            assert!(url.ends_with(&format!("/issue/ENG-9/properties/{}", self.key)));
            let change = self.change_on_read.lock().unwrap().take();
            if let Some(change) = change {
                change();
            }
            json!({"key": self.key, "value": self.event})
        };
        Ok(HttpResponse {
            status: 200,
            headers: HashMap::from([("date".to_string(), self.date.clone())]),
            body: body.to_string(),
        })
    }
}

#[test]
fn hs2_zkt5sb_discards_a_valid_jira_marker_when_its_source_changes_during_read() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(dir.path().join("machine"))
        .with_advisory_claim_ledger(dir.path().join("claims.sqlite"))
        .unwrap();
    let config = state.provider_config();
    let connection = ProviderConnection {
        id: "jira-eng".into(),
        provider: "jira".into(),
        locator: "ENG".into(),
        name: None,
        default: false,
        disabled: false,
        settings: json!({"base_url": "https://jira.test", "email": "fixture@example.test"}),
    };
    config.save(std::slice::from_ref(&connection)).unwrap();
    let checkout_root = tempfile::tempdir().unwrap();
    let checkout = state
        .checkout_registry
        .register_registered_sources(
            &config,
            checkout_root.path(),
            Some("synthetic-jira"),
            None,
            vec![TicketSource {
                connection_id: connection.id.clone(),
                provider: connection.provider.clone(),
                locator: connection.locator.clone(),
            }],
            Some(connection.id.clone()),
        )
        .unwrap();
    let now = OffsetDateTime::now_utc();
    let now_ms = now.unix_timestamp() * 1000;
    let event = AdvisoryClaimEvent {
        ticket: TicketRef {
            connection_id: connection.id.clone(),
            native_id: "ENG-9".into(),
        },
        worker: "fixture-worker".into(),
        operation_id: format!("v2:{now_ms:013}:0123456789abcdef"),
        provider_order: 0,
        kind: AdvisoryClaimEventKind::Claim {
            expires_unix_ms: now_ms + 3_600_000,
        },
    };
    let digest = Sha256::digest(serde_json::to_vec(&event).unwrap());
    let transport = Arc::new(ClaimProperty {
        event,
        key: format!("hotsheet.advisory.v2.0.{:020}.{digest:x}", 0),
        date: now.format(&Rfc2822).unwrap(),
        change_on_read: Mutex::new(None),
        reads: AtomicUsize::new(0),
    });
    let state = state.with_ticket_provider(Arc::new(JiraProvider::new(
        JiraConfig {
            connection_id: connection.id.clone(),
            project_key: connection.locator.clone(),
            base_url: "https://jira.test".into(),
            email: "fixture@example.test".into(),
            api_root: None,
            token: "fixture".into(),
            default: false,
            up_next_label: "up-next".into(),
            group_labels: false,
        },
        transport.clone(),
    )));
    let selected = || safe_claim_worker(&state, &checkout.id, &connection.id, "ENG-9");
    assert_eq!(selected().as_deref(), Some("fixture-worker"));
    assert_eq!(transport.reads.load(Ordering::SeqCst), 2);
    assert_eq!(
        safe_claim_worker(&state, &checkout.id, "unlinked-jira", "ENG-9"),
        None
    );
    assert_eq!(transport.reads.load(Ordering::SeqCst), 2);

    let updated_config = config.clone();
    *transport.change_on_read.lock().unwrap() = Some(Box::new(move || {
        updated_config
            .update_connection("jira-eng", |connections| {
                connections[0].disabled = true;
                Ok(())
            })
            .unwrap();
    }));
    assert_eq!(selected(), None, "discard the previously bound marker");
    assert_eq!(transport.reads.load(Ordering::SeqCst), 4);
    assert!(config.load().unwrap()[0].disabled);
    assert_eq!(selected(), None, "a disabled source is refused before read");
    assert_eq!(transport.reads.load(Ordering::SeqCst), 4);

    config.save(std::slice::from_ref(&connection)).unwrap();
    let checkouts = state.checkout_registry.clone();
    let root = checkout_root.path().to_path_buf();
    *transport.change_on_read.lock().unwrap() = Some(Box::new(move || {
        checkouts
            .register_registered_sources(&config, &root, Some("synthetic-jira"), None, vec![], None)
            .unwrap();
    }));
    assert_eq!(
        selected(),
        None,
        "discard the marker if its link was removed"
    );
    assert_eq!(transport.reads.load(Ordering::SeqCst), 6);
    assert_eq!(
        selected(),
        None,
        "an unlinked source is refused before read"
    );
    assert_eq!(transport.reads.load(Ordering::SeqCst), 6);
}
