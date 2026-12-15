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
