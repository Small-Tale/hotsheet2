use super::*;
use hotsheet_ticketing::SecretError;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

fn hmac(secret: &[u8], body: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut key = [0_u8; 64];
    key[..secret.len()].copy_from_slice(secret);
    let mut inner = Sha256::new();
    inner.update(key.map(|byte| byte ^ 0x36));
    inner.update(body);
    let mut outer = Sha256::new();
    outer.update(key.map(|byte| byte ^ 0x5c));
    outer.update(inner.finalize());
    format!(
        "sha256={}",
        outer
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    )
}

#[test]
fn hs2_j3n1tr_jira_signature_and_gitlab_token_are_exact() {
    let body = br#"{"webhookEvent":"jira:issue_updated"}"#;
    let signature = hmac(b"synthetic-jira-secret", body);
    assert!(verify_jira_signature(
        b"synthetic-jira-secret",
        body,
        &signature
    ));
    assert!(!verify_jira_signature(b"other-secret", body, &signature));
    assert!(!verify_jira_signature(
        b"synthetic-jira-secret",
        b"{}",
        &signature
    ));
    assert!(!verify_jira_signature(
        b"synthetic-jira-secret",
        body,
        signature.trim_start_matches("sha256=")
    ));
    assert!(verify_gitlab_token(b"synthetic-token", "synthetic-token"));
    assert!(!verify_gitlab_token(b"synthetic-token", "synthetic-tokem"));
    assert!(!verify_gitlab_token(
        b"synthetic-token",
        "synthetic-token-longer"
    ));
    assert!(!verify_gitlab_token(b"", ""));
}

#[test]
fn hs2_j3n1tr_provider_timestamps_parse_every_documented_spelling() {
    let at = |value| provider_instant(value).map(|instant| instant.unix_timestamp());
    assert_eq!(at("2026-11-01T00:01:00.000+0000"), Some(1_793_491_260));
    assert_eq!(at("2026-11-01T01:01:00.000+0100"), Some(1_793_491_260));
    assert_eq!(at("2026-11-01T00:01:00Z"), Some(1_793_491_260));
    assert_eq!(at("2026-11-01T00:01:00.000Z"), Some(1_793_491_260));
    assert_eq!(at("2026-11-01 00:01:00 UTC"), Some(1_793_491_260));
    assert_eq!(at("yesterday"), None);
}

fn jira(event: &str, key: &str, project: Option<&str>, updated: Option<&str>) -> Vec<u8> {
    let mut fields = json!({"summary": "Synthetic"});
    if let Some(project) = project {
        fields["project"] = json!({"id": "10000", "key": project});
    }
    if let Some(updated) = updated {
        fields["updated"] = json!(updated);
    }
    json!({
        "timestamp": 1_793_491_260_000_u64,
        "webhookEvent": event,
        "issue": {"id": "10001", "key": key, "fields": fields}
    })
    .to_string()
    .into_bytes()
}

#[test]
fn hs2_j3n1tr_jira_deliveries_bind_to_the_source_project() {
    let parsed = parse_jira_webhook(
        &jira(
            "jira:issue_updated",
            "SYN-7",
            Some("SYN"),
            Some("2026-11-01T00:01:00.000+0000"),
        ),
        "SYN",
    )
    .unwrap()
    .unwrap();
    assert_eq!(parsed.native_id, "SYN-7");
    assert!(!parsed.deleted);
    assert_eq!(
        parsed.signed_updated_at.unwrap().unix_timestamp(),
        1_793_491_260
    );
    let deleted = parse_jira_webhook(&jira("jira:issue_deleted", "SYN-7", None, None), "syn")
        .unwrap()
        .unwrap();
    assert!(deleted.deleted);
    assert_eq!(deleted.signed_updated_at, None);
    let comment = parse_jira_webhook(&jira("comment_created", "SYN-8", None, None), "SYN")
        .unwrap()
        .unwrap();
    assert_eq!(comment.native_id, "SYN-8");
    assert_eq!(
        parse_jira_webhook(
            &jira("jira:issue_updated", "OTH-7", Some("OTH"), None),
            "SYN"
        ),
        Err(ProviderWebhookError::OtherSource)
    );
    // A key moved under another prefix never claims this project.
    assert_eq!(
        parse_jira_webhook(
            &jira("jira:issue_updated", "OTH-7", Some("SYN"), None),
            "SYN"
        ),
        Err(ProviderWebhookError::OtherSource)
    );
    assert_eq!(
        parse_jira_webhook(&jira("project_created", "SYN-7", None, None), "SYN"),
        Ok(None)
    );
    for bad in [
        b"not json".to_vec(),
        br#"{"issue":{"key":"SYN-1"}}"#.to_vec(),
        br#"{"webhookEvent":"jira:issue_updated"}"#.to_vec(),
        jira("jira:issue_updated", "SYN-x", None, None),
        jira("jira:issue_updated", "SYN-1", None, Some("soon")),
    ] {
        assert_eq!(
            parse_jira_webhook(&bad, "SYN"),
            Err(ProviderWebhookError::Invalid("Jira"))
        );
    }
}

#[test]
fn hs2_j3n1tr_gitlab_deliveries_bind_to_the_source_project() {
    let issue = json!({
        "object_kind": "issue", "event_type": "issue",
        "project": {"id": 42, "path_with_namespace": "acme/repo"},
        "object_attributes": {"id": 9005, "iid": 5, "action": "update",
            "updated_at": "2026-11-01 00:01:00 UTC"}
    })
    .to_string();
    let parsed = parse_gitlab_webhook("Issue Hook", issue.as_bytes(), "Acme/Repo")
        .unwrap()
        .unwrap();
    assert_eq!(parsed.native_id, "5");
    assert_eq!(
        parsed.signed_updated_at.unwrap().unix_timestamp(),
        1_793_491_260
    );
    assert_eq!(
        parse_gitlab_webhook("Confidential Issue Hook", issue.as_bytes(), "acme/repo")
            .unwrap()
            .unwrap()
            .native_id,
        "5"
    );
    assert_eq!(
        parse_gitlab_webhook("Issue Hook", issue.as_bytes(), "acme/other"),
        Err(ProviderWebhookError::OtherSource)
    );
    let note = json!({
        "object_kind": "note",
        "project": {"id": 42, "path_with_namespace": "acme/repo"},
        "object_attributes": {"id": 1, "noteable_type": "Issue"},
        "issue": {"iid": 6, "updated_at": "2026-11-01T00:01:00.000Z"}
    })
    .to_string();
    assert_eq!(
        parse_gitlab_webhook("Note Hook", note.as_bytes(), "acme/repo")
            .unwrap()
            .unwrap()
            .native_id,
        "6"
    );
    let mr_note = note.replace("\"Issue\"", "\"MergeRequest\"");
    assert_eq!(
        parse_gitlab_webhook("Note Hook", mr_note.as_bytes(), "acme/repo"),
        Ok(None)
    );
    assert_eq!(
        parse_gitlab_webhook("Push Hook", b"{}", "acme/repo"),
        Ok(None)
    );
    for bad in [
        "not json".to_owned(),
        json!({"object_attributes": {"iid": 5}}).to_string(),
        json!({"project": {"path_with_namespace": "acme/repo"}, "object_attributes": {}})
            .to_string(),
    ] {
        assert_eq!(
            parse_gitlab_webhook("Issue Hook", bad.as_bytes(), "acme/repo"),
            Err(ProviderWebhookError::Invalid("GitLab"))
        );
    }
}

#[derive(Clone, Default)]
struct Secrets(Arc<Mutex<BTreeMap<String, String>>>);
impl SecretStore for Secrets {
    fn get(&self, reference: &str) -> Result<Option<String>, SecretError> {
        Ok(self.0.lock().unwrap().get(reference).cloned())
    }
    fn set(&self, reference: &str, value: &str) -> Result<(), SecretError> {
        self.0
            .lock()
            .unwrap()
            .insert(reference.into(), value.into());
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<bool, SecretError> {
        panic!("setup must not delete a key")
    }
}

#[test]
fn hs2_j3n1tr_setup_is_idempotent_keeps_credentials_separate_and_refuses_github() {
    let dir = tempfile::tempdir().unwrap();
    let registry = ProviderConfigRegistry::new(dir.path().join("providers.json"));
    let connection =
        |id: &str, provider: &str, locator: &str, settings: Value| ProviderConnection {
            id: id.into(),
            provider: provider.into(),
            locator: locator.into(),
            name: None,
            default: false,
            disabled: false,
            settings,
        };
    registry
        .save(&[
            connection(
                "jira-synthetic",
                "jira",
                "SYN",
                json!({"base_url":"https://synthetic.atlassian.test","email":"ai@example.test",
                    "credential":{"secret":"synthetic-api-key"}}),
            ),
            connection(
                "gitlab-synthetic",
                "gitlab",
                "acme/repo",
                json!({"credential":{"secret":"synthetic-api-key"}}),
            ),
            connection("github-synthetic", "github", "acme/repo", json!({})),
        ])
        .unwrap();
    let keys = KeyRegistry::new(dir.path(), Secrets::default());
    for reference in ["hs2-j3n1tr-synthetic-hook", "hs2-j3n1tr-rotated-hook"] {
        assert!(std::env::var_os(hotsheet_ticketing::secrets::env_name(reference)).is_none());
        keys.set(reference, "synthetic hook bytes").unwrap();
    }
    for id in ["jira-synthetic", "gitlab-synthetic"] {
        let first =
            configure_provider_webhook(&registry, &keys, id, "hs2-j3n1tr-synthetic-hook").unwrap();
        let second =
            configure_provider_webhook(&registry, &keys, id, "hs2-j3n1tr-synthetic-hook").unwrap();
        assert_eq!(first.connection, second.connection);
        assert_eq!(first.previous_ref, None);
        assert_eq!(
            second.previous_ref.as_deref(),
            Some("hs2-j3n1tr-synthetic-hook")
        );
        assert_eq!(
            first.connection.settings["credential"]["secret"],
            "synthetic-api-key"
        );
        let rotated =
            configure_provider_webhook(&registry, &keys, id, "hs2-j3n1tr-rotated-hook").unwrap();
        assert_eq!(
            rotated.connection.settings["webhook"]["secret"],
            "hs2-j3n1tr-rotated-hook"
        );
        assert!(matches!(
            configure_provider_webhook(&registry, &keys, id, "synthetic-api-key"),
            Err(WebhookSetupError::Provider(ProviderError::Conflict { .. }))
        ));
        assert!(matches!(
            configure_provider_webhook(&registry, &keys, id, "hs2-j3n1tr-missing-hook"),
            Err(WebhookSetupError::KeyUnavailable)
        ));
        assert!(matches!(
            configure_provider_webhook(&registry, &keys, id, " spaced"),
            Err(WebhookSetupError::Provider(ProviderError::Conflict { .. }))
        ));
    }
    // GitHub keeps its own endpoint-guarded workflow (HS2-6H8ZY6).
    assert!(matches!(
        configure_provider_webhook(
            &registry,
            &keys,
            "github-synthetic",
            "hs2-j3n1tr-synthetic-hook"
        ),
        Err(WebhookSetupError::Provider(
            ProviderError::UnknownConnection(_)
        ))
    ));
    assert!(
        registry.load().unwrap()[2]
            .settings
            .get("webhook")
            .is_none()
    );
}
