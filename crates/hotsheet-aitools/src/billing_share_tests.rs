use super::*;

fn config(provider: &str, binding: &str) -> BillingShare {
    BillingShare {
        provider: provider.into(),
        binding: binding.into(),
        key_ref: "synthetic.ref-1".into(),
        scope_id: None,
    }
}

#[test]
fn hs2_cajy7q_share_replacement_and_refill_get_fresh_generations() {
    let home = tempfile::tempdir().unwrap();
    assert!(load_shares(home.path()).unwrap().is_empty());
    assert!(!remove_share(home.path(), ApiProvider::OpenAi, "one").unwrap());
    upsert_share(home.path(), config("openai", "one")).unwrap();
    upsert_share(home.path(), config("anthropic", "one")).unwrap();
    let first = load_shares(home.path()).unwrap();
    upsert_share(home.path(), config("openai", "one")).unwrap();
    let second = load_shares(home.path()).unwrap();
    assert!(first[0] == second[0]);
    assert_ne!(first[1].generation, second[1].generation);
    assert!(remove_share(home.path(), ApiProvider::OpenAi, "one").unwrap());
    assert!(remove_share(home.path(), ApiProvider::Anthropic, "one").unwrap());
    assert!(load_shares(home.path()).unwrap().is_empty());
    upsert_share(home.path(), config("openai", "one")).unwrap();
    assert_ne!(
        load_shares(home.path()).unwrap()[0].generation,
        second[1].generation
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for name in [FILE, "provider-billing-shares.lock"] {
            assert_eq!(
                std::fs::metadata(home.path().join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }
    assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 2);
}

#[test]
fn hs2_cajy7q_share_writers_preserve_each_other_and_readers_see_complete_files() {
    let home = tempfile::tempdir().unwrap();
    let barrier = std::sync::Barrier::new(5);
    std::thread::scope(|scope| {
        for worker in 0..4 {
            let barrier = &barrier;
            let home = home.path();
            scope.spawn(move || {
                barrier.wait();
                for index in 0..8 {
                    upsert_share(home, config("openai", &format!("w{worker}-{index}"))).unwrap();
                    assert!(!load_shares(home).unwrap().is_empty());
                }
            });
        }
        barrier.wait();
    });
    assert_eq!(load_shares(home.path()).unwrap().len(), MAX_SHARES);
    assert!(matches!(
        upsert_share(home.path(), config("openai", "extra")),
        Err(ShareError::TooMany)
    ));
    upsert_share(home.path(), config("openai", "w0-0")).unwrap();
    assert_eq!(load_shares(home.path()).unwrap().len(), MAX_SHARES);
}

#[test]
fn hs2_cajy7q_share_validation_rejects_cross_provider_scope_and_bad_references() {
    for provider in ["openai", "anthropic"] {
        let mut value = config(provider, "binding");
        value.scope_id = Some(
            if provider == "openai" {
                "proj_synthetic"
            } else {
                "wrkspc_synthetic"
            }
            .into(),
        );
        validate(&value).unwrap();
        value.scope_id = Some(
            if provider == "openai" {
                "wrkspc_synthetic"
            } else {
                "proj_synthetic"
            }
            .into(),
        );
        assert!(validate(&value).is_err());
    }
    for reference in ["", "a:b", "synthetic key", "a/b"] {
        let mut value = config("openai", "one");
        value.key_ref = reference.into();
        assert!(validate(&value).is_err());
    }
    for value in [
        config("unknown", "one"),
        config("openai", ""),
        config("openai", "not opaque"),
    ] {
        assert!(validate(&value).is_err());
    }
}

#[test]
fn hs2_cajy7q_corrupt_registry_is_never_replaced_as_empty() {
    let home = tempfile::tempdir().unwrap();
    upsert_share(home.path(), config("openai", "one")).unwrap();
    let valid = std::fs::read(home.path().join(FILE)).unwrap();
    let mut duplicate: serde_json::Value = serde_json::from_slice(&valid).unwrap();
    let first = duplicate["shares"][0].clone();
    duplicate["shares"].as_array_mut().unwrap().push(first);
    let mut invalid = serde_json::from_slice::<serde_json::Value>(&valid).unwrap();
    invalid["shares"][0]["share"]["key_ref"] = "invalid:ref".into();
    let mut generation = serde_json::from_slice::<serde_json::Value>(&valid).unwrap();
    generation["shares"][0]["generation"] = "short".into();
    for bytes in [
        b"{".to_vec(),
        vec![b' '; MAX_BYTES as usize + 1],
        b"{\"version\":2,\"shares\":[]}".to_vec(),
        serde_json::to_vec(&duplicate).unwrap(),
        serde_json::to_vec(&invalid).unwrap(),
        serde_json::to_vec(&generation).unwrap(),
    ] {
        std::fs::write(home.path().join(FILE), &bytes).unwrap();
        assert!(matches!(
            load_shares(home.path()),
            Err(ShareError::Unreadable)
        ));
        assert!(upsert_share(home.path(), config("anthropic", "two")).is_err());
        assert!(remove_share(home.path(), ApiProvider::OpenAi, "one").is_err());
        assert_eq!(std::fs::read(home.path().join(FILE)).unwrap(), bytes);
    }
}

#[test]
fn hs2_cajy7q_share_range_is_the_seven_completed_utc_days() {
    let day = 86_400;
    let midnight = 20_000 * day;
    // At midnight the day that just ended is included; one second earlier it is not.
    assert_eq!(share_range(midnight), Some((midnight - 7 * day, midnight)));
    assert_eq!(
        share_range(midnight - 1),
        Some((midnight - 8 * day, midnight - day))
    );
    assert_eq!(
        share_range(midnight + day / 2),
        Some((midnight - 7 * day, midnight))
    );
    assert_eq!(share_range(7 * day - 1), None, "no underflow");
    assert_eq!(share_range(7 * day), Some((0, 7 * day)));
}

#[test]
fn hs2_cajy7q_admin_credentials_are_purpose_bound_per_provider() {
    assert_eq!(
        admin_key_account(ApiProvider::OpenAi, "east.1").as_deref(),
        Some("openai-admin-billing:v1:east.1")
    );
    assert_eq!(
        admin_key_account(ApiProvider::Anthropic, "east.1").as_deref(),
        Some("anthropic-admin-billing:v1:east.1")
    );
    let long = "x".repeat(65);
    for invalid in ["", "a:b", "a b", long.as_str()] {
        assert!(admin_key_account(ApiProvider::OpenAi, invalid).is_none());
    }
}

/// A synthetic OpenAI client: it refuses a binding called `refused` and records each read.
struct Recording;

static READS: std::sync::Mutex<Vec<BillingRequest>> = std::sync::Mutex::new(Vec::new());

impl BillingClient for Recording {
    fn provider(&self) -> ApiProvider {
        ApiProvider::OpenAi
    }

    fn check(&self, request: &BillingRequest) -> Result<(), String> {
        if request.binding == "refused" {
            Err("synthetic query rule".into())
        } else {
            Ok(())
        }
    }

    fn collect(&self, request: &BillingRequest, _key: &SecretString) -> Option<ApiBillingReport> {
        self.check(request).ok()?;
        READS.lock().unwrap().push(request.clone());
        None
    }
}

/// A second client for the same provider; registering it must not replace the first.
struct Shadow;

impl BillingClient for Shadow {
    fn provider(&self) -> ApiProvider {
        ApiProvider::OpenAi
    }

    fn check(&self, _request: &BillingRequest) -> Result<(), String> {
        Err("the shadowing client answered".into())
    }

    fn collect(&self, _request: &BillingRequest, _key: &SecretString) -> Option<ApiBillingReport> {
        panic!("the shadowing client was read")
    }
}

#[test]
fn hs2_rr7j5r_billing_reads_route_to_the_registered_provider_client() {
    let key = SecretString::from("synthetic-admin-key");
    let request = |provider, binding: &str| BillingRequest {
        provider,
        binding: binding.into(),
        scope_id: None,
        start_time: 0,
        end_time: 86_400,
        now: 20_000 * 86_400,
    };
    // Nothing registered: neither provider is checked or read.
    assert_eq!(
        check(&request(ApiProvider::OpenAi, "one")),
        Err(BillingError::Unsupported(ApiProvider::OpenAi))
    );
    assert!(collect_share(&config("openai", "one"), &key, 20_000 * 86_400).is_none());
    register_client(&Recording);
    register_client(&Shadow);
    assert_eq!(check(&request(ApiProvider::OpenAi, "one")), Ok(()));
    assert_eq!(
        check(&request(ApiProvider::OpenAi, "refused"))
            .unwrap_err()
            .to_string(),
        "synthetic query rule"
    );
    assert_eq!(
        check(&request(ApiProvider::Anthropic, "one"))
            .unwrap_err()
            .to_string(),
        "anthropic billing is not available in this build"
    );
    // A share reads the seven completed days before `now` with its binding and scope.
    let mut scoped = config("openai", "east");
    scoped.scope_id = Some("proj_synthetic".into());
    assert!(collect_share(&scoped, &key, 20_000 * 86_400 + 5).is_none());
    // Too early for a complete range, or an unknown provider: no client is asked.
    assert!(collect_share(&config("openai", "early"), &key, 86_400).is_none());
    let mut unknown = config("openai", "one");
    unknown.provider = "github".into();
    assert!(collect_share(&unknown, &key, 20_000 * 86_400).is_none());
    assert_eq!(
        *READS.lock().unwrap(),
        vec![BillingRequest {
            provider: ApiProvider::OpenAi,
            binding: "east".into(),
            scope_id: Some("proj_synthetic".into()),
            start_time: 19_993 * 86_400,
            end_time: 20_000 * 86_400,
            now: 20_000 * 86_400 + 5,
        }]
    );
}

#[test]
fn hs2_rr7j5r_opaque_labels_are_bounded_ascii_words() {
    assert!(opaque_label("east-1_b", 8));
    for invalid in ["", "east.1", "east 1", "\u{e9}ast", "toolong12"] {
        assert!(!opaque_label(invalid, 8), "{invalid}");
    }
}
