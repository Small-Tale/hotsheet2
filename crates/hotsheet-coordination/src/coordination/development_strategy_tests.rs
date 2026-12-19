//! Versioned project development policy and override precedence (HS2-BF79YX).

use super::development_strategy::*;
use super::strategy::{
    CircuitBreaker, IntegrationStrategy, STRATEGY_POLICY_SETTING, StrategyPolicy,
    StrategyPolicyError,
};
use hotsheet_ticketing::{Scope, Settings};

#[test]
fn hs2_kw2r9t_ci_first_breaker_is_validated_and_only_resolves_for_ci_first() {
    let breaker = CircuitBreaker {
        max_red_batches: 3,
        max_red_minutes: 45,
    };
    let mut policy = DevelopmentPolicy {
        configured: true,
        default: DevelopmentPreset::CiFirst,
        ci_first_circuit_breaker: Some(breaker),
        ..DevelopmentPolicy::default()
    };
    let integration = StrategyPolicy::default();
    assert_eq!(
        policy
            .resolve(&integration, None, None)
            .unwrap()
            .ci_first_circuit_breaker,
        Some(breaker)
    );
    assert_eq!(
        policy
            .resolve(&integration, None, Some(DevelopmentPreset::TicketAssured))
            .unwrap()
            .ci_first_circuit_breaker,
        None
    );
    for (count, minutes) in [(0, 45), (101, 45), (3, 0), (3, 10_081)] {
        policy.ci_first_circuit_breaker = Some(CircuitBreaker {
            max_red_batches: count,
            max_red_minutes: minutes,
        });
        assert!(policy.validate().is_err());
    }
}

fn overlapping_edits<T: Send, U: Send>(
    enter_first: impl FnOnce(&dyn Fn()) -> T + Send,
    start_second: impl FnOnce() -> U + Send,
) -> (T, U) {
    let (entered, wait_for_first) = std::sync::mpsc::channel();
    let (ready, wait_for_second) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let first = scope.spawn(move || {
            enter_first(&|| {
                entered.send(()).unwrap();
                wait_for_second.recv().unwrap();
            })
        });
        let second = scope.spawn(move || {
            wait_for_first.recv().unwrap();
            ready.send(()).unwrap();
            start_second()
        });
        (first.join().unwrap(), second.join().unwrap())
    })
}

#[test]
fn hs2_k155dm_conflicting_settings_writers_can_only_commit_one_valid_change() {
    let project = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let settings = Settings::for_project_with_global_home(project.path(), home.path());
    StrategyPolicy::update(&settings, |policy| {
        policy.allow(IntegrationStrategy::CiStaged, "reviewed")
    })
    .unwrap();
    let (stage, withdraw) = overlapping_edits(
        |rendezvous| {
            DevelopmentPolicy::update(&settings, |policy| {
                policy.default = DevelopmentPreset::RiskGuided;
                // This edit owns the Shared lock before the competing writer starts.
                rendezvous();
                Ok(())
            })
        },
        || {
            StrategyPolicy::update(&settings, |policy| {
                policy.disallow(IntegrationStrategy::CiStaged)
            })
        },
    );
    assert_eq!(
        stage.unwrap().effective.integration,
        IntegrationStrategy::CiStaged
    );
    assert!(matches!(withdraw, Err(StrategyPolicyError::Conflict(_))));

    let (saved, integration) = DevelopmentPolicy::read_pair(&settings).unwrap();
    assert_eq!(saved.default, DevelopmentPreset::RiskGuided);
    assert!(integration.is_allowed(IntegrationStrategy::CiStaged));
    DevelopmentPolicy::default().write(&settings).unwrap();
    let (withdraw, stage) = overlapping_edits(
        |rendezvous| {
            StrategyPolicy::update(&settings, |policy| {
                policy.disallow(IntegrationStrategy::CiStaged)?;
                rendezvous();
                Ok(())
            })
        },
        || {
            DevelopmentPolicy {
                default: DevelopmentPreset::RiskGuided,
                ..DevelopmentPolicy::default()
            }
            .write(&settings)
        },
    );
    withdraw.unwrap();
    assert!(matches!(stage, Err(StrategyPolicyError::Conflict(_))));
    let (saved, integration) = DevelopmentPolicy::read_pair(&settings).unwrap();
    assert_eq!(saved.default, DevelopmentPreset::TicketAssured);
    assert!(!integration.is_allowed(IntegrationStrategy::CiStaged));
}

#[test]
fn hs2_k155dm_keeps_distinct_authorizations_and_preserves_or_repairs_shared_settings() {
    let project = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let settings = Settings::for_project_with_global_home(project.path(), home.path());
    let unrecognized = serde_json::json!({"state": [1, 2, 3]});
    settings
        .set("future-setting", unrecognized.clone(), Scope::Shared)
        .unwrap();
    let (batch, staged) = overlapping_edits(
        |rendezvous| {
            StrategyPolicy::update(&settings, |policy| {
                policy.allow(IntegrationStrategy::Batch, "batch approval")?;
                rendezvous();
                Ok(())
            })
        },
        || {
            StrategyPolicy::update(&settings, |policy| {
                policy.allow(IntegrationStrategy::CiStaged, "staged approval")
            })
        },
    );
    batch.unwrap();
    staged.unwrap();
    let (unconfigured, authorized) = DevelopmentPolicy::read_pair(&settings).unwrap();
    assert!(!unconfigured.configured);
    assert_eq!(authorized.default, IntegrationStrategy::Serial);
    assert_eq!(
        authorized
            .allowed
            .iter()
            .map(|entry| entry.reason.as_str())
            .collect::<Vec<_>>(),
        ["batch approval", "staged approval"]
    );
    assert_eq!(
        settings
            .get(DEVELOPMENT_POLICY_SETTING, Scope::Shared)
            .unwrap(),
        None
    );

    // Simulate older on-disk input, including a corrupted value of the key
    // being repaired. A refusal must keep the counterpart and all other keys.
    let future_policy = serde_json::json!({"version": 999, "default": "ticket-assured"});
    settings
        .set(DEVELOPMENT_POLICY_SETTING, future_policy, Scope::Shared)
        .unwrap();
    let before = settings.map(Scope::Shared).unwrap();
    assert!(matches!(
        StrategyPolicy::default().write(&settings),
        Err(StrategyPolicyError::Unsupported(_))
    ));
    assert_eq!(settings.map(Scope::Shared).unwrap(), before);
    DevelopmentPolicy::default().write(&settings).unwrap();
    assert_eq!(StrategyPolicy::read(&settings).unwrap(), authorized);

    DevelopmentPolicy {
        default: DevelopmentPreset::SteadyMain,
        ..DevelopmentPolicy::default()
    }
    .write(&settings)
    .unwrap();
    settings
        .set(
            STRATEGY_POLICY_SETTING,
            serde_json::json!({"default": "serial", "allowed": []}),
            Scope::Shared,
        )
        .unwrap();
    assert!(matches!(
        DevelopmentPolicy::read_pair(&settings),
        Err(StrategyPolicyError::Conflict(_))
    ));
    authorized.write(&settings).unwrap();
    assert_eq!(
        DevelopmentPolicy::read_pair(&settings).unwrap().0.default,
        DevelopmentPreset::SteadyMain
    );
    assert_eq!(
        settings.get("future-setting", Scope::Shared).unwrap(),
        Some(unrecognized)
    );
}

#[test]
fn hs2_kt24w3_strategy_choices_and_settings_keep_typed_diagnostics() {
    let integration = StrategyPolicy::default();
    let development = DevelopmentPolicy::default();
    let unknown = IntegrationStrategy::parse("merge-queue").unwrap_err();
    assert!(matches!(unknown, StrategyPolicyError::Invalid(_)));
    assert_eq!(
        unknown.to_string(),
        "unknown integration strategy merge-queue; known strategies: serial, batch, ci-staged, pr-review"
    );
    assert!(matches!(
        development.resolve_named(&integration, None, Some("unknown")),
        Err(StrategyPolicyError::Invalid(_))
    ));
    let incompatible = development
        .resolve(&integration, None, Some(DevelopmentPreset::SteadyMain))
        .unwrap_err();
    assert!(matches!(incompatible, StrategyPolicyError::Conflict(_)));
    assert!(
        incompatible.to_string().starts_with(
            "development preset steady-main conflicts with project integration policy: "
        )
    );

    let project = tempfile::tempdir().unwrap();
    let settings = Settings::for_project(project.path());
    settings
        .set(
            DEVELOPMENT_POLICY_SETTING,
            serde_json::json!({"version": 999}),
            Scope::Shared,
        )
        .unwrap();
    assert!(matches!(
        DevelopmentPolicy::read(&settings),
        Err(StrategyPolicyError::Unsupported(_))
    ));
    settings
        .set(
            DEVELOPMENT_POLICY_SETTING,
            serde_json::json!({"version": "bad"}),
            Scope::Shared,
        )
        .unwrap();
    let invalid = DevelopmentPolicy::read(&settings).unwrap_err();
    assert!(matches!(
        invalid,
        StrategyPolicyError::InvalidSetting {
            key: DEVELOPMENT_POLICY_SETTING,
            ..
        }
    ));
    assert!(
        invalid
            .to_string()
            .starts_with("invalid development_strategy setting: ")
    );

    std::fs::write(project.path().join(".hotsheet2/settings.json"), b"{").unwrap();
    let malformed = DevelopmentPolicy::read(&settings).unwrap_err();
    assert!(matches!(
        malformed,
        StrategyPolicyError::Settings(hotsheet_ticketing::settings::SettingsError::Parse { .. })
    ));
    assert!(std::error::Error::source(&malformed).is_some());
}

fn custom(
    integration: IntegrationStrategy,
    local_gate: LocalGate,
    minimum_tier: RiskTier,
) -> CustomDevelopmentStrategy {
    CustomDevelopmentStrategy {
        integration,
        local_gate,
        minimum_tier,
        budget_minutes: None,
        browser: false,
        platform: false,
        perf: false,
        test_plan_timing: TestPlanTiming::BeforeWork,
        ci_gate: "CI".to_owned(),
        staging_branch: (integration == IntegrationStrategy::CiStaged)
            .then(|| "integration".to_owned()),
        green_main_goal_minutes: None,
        red_ci_recovery: if integration == IntegrationStrategy::Serial {
            RedCiRecovery::AttributeAndRetry
        } else {
            RedCiRecovery::FallbackToSerial
        },
        release_train: None,
    }
}

#[test]
fn hs2_arjnjv_custom_round_trip_precedence_and_builtin_rollback() {
    let root = tempfile::tempdir().unwrap();
    let settings = Settings::for_project(root.path());
    let integration = staged_allowed();
    integration.write(&settings).unwrap();
    let mut fast = custom(
        IntegrationStrategy::CiStaged,
        LocalGate::Targeted,
        RiskTier::T1,
    );
    fast.budget_minutes = Some(5);
    fast.test_plan_timing = TestPlanTiming::BeforeHandoff;
    fast.green_main_goal_minutes = Some(180);
    fast.red_ci_recovery = RedCiRecovery::FallbackToSerial;
    let mut strict = custom(
        IntegrationStrategy::Serial,
        LocalGate::FullLocal,
        RiskTier::T2,
    );
    strict.browser = true;
    strict.platform = true;
    let policy = DevelopmentPolicy {
        version: 2,
        default_custom: Some("fast".to_owned()),
        custom: [
            ("fast".to_owned(), fast.clone()),
            ("strict".to_owned(), strict.clone()),
        ]
        .into(),
        configured: true,
        ..DevelopmentPolicy::default()
    };
    policy.write(&settings).unwrap();
    assert_eq!(DevelopmentPolicy::read(&settings).unwrap(), policy);
    let effective = policy.resolve_named(&integration, None, None).unwrap();
    assert_eq!(effective.preset, "fast");
    assert_eq!(effective.source, SelectionSource::Project);
    assert_eq!(effective.integration, IntegrationStrategy::CiStaged);
    assert_eq!(effective.custom, Some(fast));
    let session = policy
        .resolve_named(&integration, Some("strict"), None)
        .unwrap();
    assert_eq!(session.source, SelectionSource::Session);
    assert_eq!(session.custom, Some(strict));
    let ticket = policy
        .resolve_named(&integration, Some("strict"), Some("ticket-assured"))
        .unwrap();
    assert_eq!(ticket.source, SelectionSource::Ticket);
    assert_eq!(ticket.integration, IntegrationStrategy::Serial);
    assert_eq!(ticket.custom, None);
    assert!(
        policy
            .resolve_named(&integration, None, Some("missing"))
            .is_err()
    );

    let mut rollback = policy.clone();
    rollback.default_custom = None;
    rollback.default = DevelopmentPreset::RiskGuided;
    rollback.write(&settings).unwrap();
    assert_eq!(
        DevelopmentPolicy::read(&settings)
            .unwrap()
            .report(&integration)
            .unwrap()
            .effective
            .preset,
        "risk-guided"
    );
}

#[test]
fn hs2_arjnjv_custom_refuses_unsupported_capabilities_and_unsafe_fields() {
    let root = tempfile::tempdir().unwrap();
    let settings = Settings::for_project(root.path());
    let mut policy = DevelopmentPolicy {
        version: 2,
        default_custom: Some("fast".to_owned()),
        custom: [(
            "fast".to_owned(),
            custom(
                IntegrationStrategy::CiStaged,
                LocalGate::Targeted,
                RiskTier::T1,
            ),
        )]
        .into(),
        configured: true,
        ..DevelopmentPolicy::default()
    };
    assert!(
        policy
            .write(&settings)
            .unwrap_err()
            .to_string()
            .contains("not allowed")
    );
    let integration = staged_allowed();
    integration.write(&settings).unwrap();
    policy.custom.get_mut("fast").unwrap().staging_branch = None;
    assert!(
        policy
            .write(&settings)
            .unwrap_err()
            .to_string()
            .contains("staging branch")
    );
    policy.custom.get_mut("fast").unwrap().staging_branch = Some("integration".to_owned());
    policy.custom.get_mut("fast").unwrap().ci_gate.clear();
    assert!(
        policy
            .write(&settings)
            .unwrap_err()
            .to_string()
            .contains("CI gate")
    );
    policy.custom.get_mut("fast").unwrap().ci_gate = "Missing CI".to_owned();
    assert!(
        policy
            .write(&settings)
            .unwrap_err()
            .to_string()
            .contains("CI gate")
    );
    policy.custom.get_mut("fast").unwrap().ci_gate = "CI".to_owned();
    policy.custom.get_mut("fast").unwrap().minimum_tier = RiskTier::T2;
    policy.custom.get_mut("fast").unwrap().budget_minutes = Some(5);
    assert!(
        policy
            .write(&settings)
            .unwrap_err()
            .to_string()
            .contains("T2 minimum")
    );
    policy.custom.get_mut("fast").unwrap().budget_minutes = None;
    policy.custom.get_mut("fast").unwrap().red_ci_recovery = RedCiRecovery::AttributeAndRetry;
    assert!(
        policy
            .write(&settings)
            .unwrap_err()
            .to_string()
            .contains("circuit breaker")
    );
    policy.custom.get_mut("fast").unwrap().red_ci_recovery = RedCiRecovery::FallbackToSerial;
    policy.custom.insert(
        "ticket-assured".to_owned(),
        custom(
            IntegrationStrategy::Serial,
            LocalGate::FullLocal,
            RiskTier::T2,
        ),
    );
    assert!(
        policy
            .write(&settings)
            .unwrap_err()
            .to_string()
            .contains("name")
    );
}

fn staged_allowed() -> StrategyPolicy {
    let mut policy = StrategyPolicy::default();
    policy
        .allow(IntegrationStrategy::CiStaged, "green exact-SHA promotion")
        .unwrap();
    policy
}

#[test]
fn hs2_bf79yx_unset_project_preserves_legacy_serial_and_migration_default() {
    let root = tempfile::tempdir().unwrap();
    let settings = Settings::for_project(root.path());
    let policy = DevelopmentPolicy::read(&settings).unwrap();
    assert_eq!(policy, DevelopmentPolicy::default());
    let selection = policy
        .resolve(&StrategyPolicy::default(), None, None)
        .unwrap();
    assert_eq!(selection.preset, DevelopmentPreset::TicketAssured.name());
    assert_eq!(selection.source, SelectionSource::UnconfiguredProject);
    assert_eq!(selection.integration, IntegrationStrategy::Serial);
    assert_eq!(selection.local_gate, LocalGate::RiskSelected);
    assert!(selection.require_green_main_sha);
    assert!(selection.attribute_red_ci_before_completion);
    assert_eq!(selection.green_main_goal_minutes, None);
    let explicit_ticket = policy
        .resolve(
            &StrategyPolicy::default(),
            None,
            Some(DevelopmentPreset::TicketAssured),
        )
        .unwrap();
    assert_eq!(explicit_ticket.source, SelectionSource::Ticket);
    assert_eq!(explicit_ticket.local_gate, LocalGate::FullLocal);
    assert!(
        settings
            .get(DEVELOPMENT_POLICY_SETTING, Scope::Shared)
            .unwrap()
            .is_none()
    );
}

#[test]
fn hs2_bf79yx_unset_project_reports_existing_batch_default() {
    let root = tempfile::tempdir().unwrap();
    let settings = Settings::for_project(root.path());
    let mut integration = StrategyPolicy::default();
    integration
        .allow(IntegrationStrategy::Batch, "reviewed existing batch policy")
        .unwrap();
    integration.default = IntegrationStrategy::Batch;
    integration.write(&settings).unwrap();

    let policy = DevelopmentPolicy::read(&settings).unwrap();
    let effective = policy.resolve(&integration, None, None).unwrap();
    assert_eq!(effective.source, SelectionSource::UnconfiguredProject);
    assert_eq!(effective.integration, IntegrationStrategy::Batch);
    assert_eq!(effective.local_gate, LocalGate::RiskSelected);
    assert_eq!(policy.report(&integration).unwrap().effective, effective);

    let explicit_ticket = policy
        .resolve(&integration, None, Some(DevelopmentPreset::TicketAssured))
        .unwrap();
    assert_eq!(explicit_ticket.integration, IntegrationStrategy::Serial);
    assert_eq!(explicit_ticket.local_gate, LocalGate::FullLocal);
}

#[test]
fn hs2_bf79yx_every_preset_round_trips_in_shared_settings() {
    let root = tempfile::tempdir().unwrap();
    let settings = Settings::for_project(root.path());
    let integration = staged_allowed();
    integration.write(&settings).unwrap();
    for preset in DevelopmentPreset::ALL {
        let policy = DevelopmentPolicy {
            version: DEVELOPMENT_POLICY_VERSION_CUSTOM,
            default: preset,
            green_main_goal_minutes: 420,
            best_effort_budget_minutes: None,
            ci_first_circuit_breaker: None,
            configured: true,
            custom: Default::default(),
            default_custom: None,
        };
        policy.write(&settings).unwrap();
        assert_eq!(DevelopmentPolicy::read(&settings).unwrap(), policy);
        assert!(
            serde_json::to_value(&policy)
                .unwrap()
                .get("configured")
                .is_none()
        );
        let effective = policy.resolve(&integration, None, None).unwrap();
        assert_eq!(effective.preset, preset.name());
        assert_eq!(effective.integration, preset.integration());
        assert_eq!(effective.local_gate, preset.local_gate());
        assert_eq!(effective.source, SelectionSource::Project);
        // HS2-ZGS7JP: only CI First pushes before CI; every preset attributes red CI.
        let ci_first = preset == DevelopmentPreset::CiFirst;
        assert_eq!(effective.require_green_main_sha, !ci_first);
        assert_eq!(effective.push_without_receipt, ci_first);
        assert_eq!(
            effective.local_budget_minutes,
            ci_first.then_some(DEFAULT_BEST_EFFORT_BUDGET_MINUTES)
        );
        assert!(effective.attribute_red_ci_before_completion);
        assert_eq!(
            effective.green_main_goal_minutes,
            (preset == DevelopmentPreset::SteadyMain).then_some(420)
        );
    }
    // A staged preset is the stored default for the refusal below; CI First is serial.
    DevelopmentPolicy {
        default: DevelopmentPreset::RiskGuided,
        ..DevelopmentPolicy::default()
    }
    .write(&settings)
    .unwrap();
    let refused = StrategyPolicy::default()
        .write(&settings)
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("conflicts with project integration policy"),
        "{refused}"
    );
    settings
        .set(
            DEVELOPMENT_POLICY_SETTING,
            serde_json::json!({"version": 1, "default": "ticket-assured"}),
            Scope::Local,
        )
        .unwrap();
    assert_eq!(
        DevelopmentPolicy::read(&settings).unwrap().default,
        DevelopmentPreset::RiskGuided
    );
}

#[test]
fn hs2_bf79yx_ticket_then_session_then_project_precedence_keeps_gates() {
    let policy = DevelopmentPolicy {
        default: DevelopmentPreset::SteadyMain,
        configured: true,
        ..DevelopmentPolicy::default()
    };
    let allowed = staged_allowed();
    let session = policy
        .resolve(&allowed, Some(DevelopmentPreset::RiskGuided), None)
        .unwrap();
    assert_eq!(session.source, SelectionSource::Session);
    assert_eq!(session.local_gate, LocalGate::RiskSelected);
    let ticket = policy
        .resolve(
            &allowed,
            Some(DevelopmentPreset::RiskGuided),
            Some(DevelopmentPreset::TicketAssured),
        )
        .unwrap();
    assert_eq!(ticket.source, SelectionSource::Ticket);
    assert_eq!(ticket.integration, IntegrationStrategy::Serial);
    assert!(ticket.require_green_main_sha);
    assert!(ticket.attribute_red_ci_before_completion);
    let project = policy.resolve(&allowed, None, None).unwrap();
    assert_eq!(project.source, SelectionSource::Project);
    assert_eq!(project.green_main_goal_minutes, Some(360));
}

#[test]
fn hs2_bf79yx_rejects_invalid_policy_and_unauthorized_staging() {
    let root = tempfile::tempdir().unwrap();
    let settings = Settings::for_project(root.path());
    let mut policy = DevelopmentPolicy {
        default: DevelopmentPreset::SteadyMain,
        ..DevelopmentPolicy::default()
    };
    assert!(
        policy
            .write(&settings)
            .unwrap_err()
            .to_string()
            .contains("conflicts with project integration policy")
    );
    assert!(
        policy
            .resolve(
                &StrategyPolicy::default(),
                None,
                Some(DevelopmentPreset::RiskGuided)
            )
            .is_err()
    );
    assert!(
        settings
            .get(DEVELOPMENT_POLICY_SETTING, Scope::Shared)
            .unwrap()
            .is_none()
    );
    // HS2-RCKZSE: three holds release trains; four is unknown.
    policy.version = 4;
    assert!(policy.validate().is_err());
    policy.version = DEVELOPMENT_POLICY_VERSION_CUSTOM;
    policy.green_main_goal_minutes = 0;
    assert!(policy.validate().is_err());
    policy.green_main_goal_minutes = 10_081;
    assert!(policy.validate().is_err());
    settings
        .set(
            DEVELOPMENT_POLICY_SETTING,
            serde_json::json!({"version": 1, "default": "risk-guided", "unknown": true}),
            Scope::Shared,
        )
        .unwrap();
    assert!(DevelopmentPolicy::read(&settings).is_err());
}

/// HS2-ZGS7JP: CI First is a serial, best-effort preset whose budget is configurable and
/// bounded, which a custom strategy cannot imitate, and which session and ticket instructions
/// override in the usual order.
#[test]
fn hs2_zgs7jp_ci_first_validation_budget_and_precedence() {
    let root = tempfile::tempdir().unwrap();
    let settings = Settings::for_project(root.path());
    // Serial is always allowed: no integration permission is needed to select CI First.
    let mut policy = DevelopmentPolicy {
        default: DevelopmentPreset::CiFirst,
        ..DevelopmentPolicy::default()
    };
    policy.write(&settings).unwrap();
    let read = DevelopmentPolicy::read(&settings).unwrap();
    assert_eq!(read.default, DevelopmentPreset::CiFirst);
    let project = read
        .resolve(&StrategyPolicy::default(), None, None)
        .unwrap();
    assert_eq!(project.preset, "ci-first");
    assert_eq!(project.source, SelectionSource::Project);
    assert_eq!(project.integration, IntegrationStrategy::Serial);
    assert_eq!(project.local_gate, LocalGate::BestEffort);
    assert_eq!(project.local_budget_minutes, Some(10));
    assert!(project.push_without_receipt);
    assert!(!project.require_green_main_sha);
    assert!(project.attribute_red_ci_before_completion);
    assert_eq!(project.green_main_goal_minutes, None);
    let json = serde_json::to_value(&project).unwrap();
    assert_eq!(json["local_gate"], "best-effort");
    assert_eq!(json["local_budget_minutes"], 10);

    policy.best_effort_budget_minutes = Some(3);
    policy.write(&settings).unwrap();
    let read = DevelopmentPolicy::read(&settings).unwrap();
    assert_eq!(
        read.resolve(&StrategyPolicy::default(), None, None)
            .unwrap()
            .local_budget_minutes,
        Some(3)
    );
    for invalid in [0, 1_441] {
        policy.best_effort_budget_minutes = Some(invalid);
        assert!(policy.validate().is_err(), "{invalid}");
        assert!(policy.write(&settings).is_err(), "{invalid}");
    }
    assert_eq!(
        DevelopmentPolicy::read(&settings)
            .unwrap()
            .best_effort_budget_minutes,
        Some(3),
        "a refused write keeps the stored policy"
    );

    // Session overrides the project, and a ticket overrides both, in either direction.
    let session = read
        .resolve(
            &StrategyPolicy::default(),
            Some(DevelopmentPreset::TicketAssured),
            None,
        )
        .unwrap();
    assert_eq!(session.source, SelectionSource::Session);
    assert!(!session.push_without_receipt);
    assert_eq!(session.local_budget_minutes, None);
    let ticket = read
        .resolve(
            &StrategyPolicy::default(),
            Some(DevelopmentPreset::TicketAssured),
            Some(DevelopmentPreset::CiFirst),
        )
        .unwrap();
    assert_eq!(ticket.source, SelectionSource::Ticket);
    assert!(ticket.push_without_receipt);
    let assured = DevelopmentPolicy {
        configured: true,
        ..DevelopmentPolicy::default()
    };
    let session_ci_first = assured
        .resolve_named(&StrategyPolicy::default(), Some("ci-first"), None)
        .unwrap();
    assert_eq!(session_ci_first.source, SelectionSource::Session);
    assert_eq!(session_ci_first.local_gate, LocalGate::BestEffort);
    let ticket_wins = assured
        .resolve_named(
            &StrategyPolicy::default(),
            Some("ci-first"),
            Some("ticket-assured"),
        )
        .unwrap();
    assert_eq!(ticket_wins.local_gate, LocalGate::FullLocal);
    assert!(!ticket_wins.push_without_receipt);

    // A custom strategy cannot borrow the best-effort gate or the CI First name.
    let mut borrowed = custom(
        IntegrationStrategy::Serial,
        LocalGate::BestEffort,
        RiskTier::T1,
    );
    borrowed.budget_minutes = Some(10);
    let named = DevelopmentPolicy {
        version: 2,
        configured: true,
        custom: [("quick".to_owned(), borrowed)].into(),
        default_custom: Some("quick".to_owned()),
        ..DevelopmentPolicy::default()
    };
    assert!(
        named
            .validate_against(&StrategyPolicy::default())
            .unwrap_err()
            .to_string()
            .contains("CI First")
    );
    let reserved = DevelopmentPolicy {
        version: 2,
        configured: true,
        custom: [(
            "ci-first".to_owned(),
            custom(
                IntegrationStrategy::Serial,
                LocalGate::Targeted,
                RiskTier::T1,
            ),
        )]
        .into(),
        ..DevelopmentPolicy::default()
    };
    assert!(reserved.validate().is_err());
}

/// HS2-WK6MY7: every policy writer applies one capability rule. A new or changed custom
/// definition needs the checkout's real CI workflow and origin even while a built-in is the
/// project default; removing customs, a built-in rollback and re-saving pre-existing
/// definitions stay possible without them.
#[test]
fn hs2_wk6my7_inactive_custom_definitions_need_the_checkouts_capabilities() {
    let project = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = project.path();
    let settings = Settings::for_project_with_global_home(root, home.path());
    let strict = custom(
        IntegrationStrategy::Serial,
        LocalGate::FullLocal,
        RiskTier::T2,
    );
    let inactive = DevelopmentPolicy {
        version: 2,
        default: DevelopmentPreset::TicketAssured,
        custom: [("strict".to_owned(), strict.clone())].into(),
        configured: true,
        ..DevelopmentPolicy::default()
    };
    let refusal =
        |result: Result<DevelopmentReport, StrategyPolicyError>| result.unwrap_err().to_string();
    // Whole-policy replacement (REST and generic shared settings) and the named writer agree.
    assert!(refusal(inactive.replace(&settings, root)).contains("ci.yml CI workflow"));
    assert!(
        refusal(DevelopmentPolicy::update_checked(
            &settings,
            root,
            |policy| {
                policy.version = 2;
                policy.custom.insert("strict".to_owned(), strict.clone());
                Ok(())
            }
        ))
        .contains("ci.yml CI workflow")
    );
    assert!(settings.map(Scope::Shared).unwrap().is_empty());
    std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
    std::fs::write(
        root.join(".github/workflows/ci.yml"),
        "name: CI\non: push\n",
    )
    .unwrap();
    assert!(refusal(inactive.replace(&settings, root)).contains("origin remote"));
    let git = |args: &[&str]| {
        assert!(
            hotsheet_ticketing::git::launch("git")
                .current_dir(root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    git(&[
        "remote",
        "add",
        "origin",
        "https://example.invalid/synthetic.git",
    ]);
    assert_eq!(
        inactive.replace(&settings, root).unwrap().effective.preset,
        "ticket-assured"
    );

    // The checkout loses its CI workflow: pre-existing saved settings stay repairable.
    std::fs::remove_file(root.join(".github/workflows/ci.yml")).unwrap();
    let mut repaired = inactive.clone();
    repaired.green_main_goal_minutes = 90;
    assert_eq!(
        repaired
            .replace(&settings, root)
            .unwrap()
            .policy
            .green_main_goal_minutes,
        90,
        "re-saving an unchanged pre-existing custom is a repair"
    );
    let mut changed = repaired.clone();
    changed.custom.get_mut("strict").unwrap().browser = true;
    assert!(refusal(changed.replace(&settings, root)).contains("ci.yml CI workflow"));
    let mut activated = repaired.clone();
    activated.default_custom = Some("strict".to_owned());
    assert!(refusal(activated.replace(&settings, root)).contains("ci.yml CI workflow"));
    assert!(
        refusal(DevelopmentPolicy::update_checked(
            &settings,
            root,
            |policy| {
                policy.default_custom = Some("strict".to_owned());
                Ok(())
            }
        ))
        .contains("ci.yml CI workflow")
    );
    let built_in = DevelopmentPolicy::update_checked(&settings, root, |policy| {
        policy.default = DevelopmentPreset::TicketAssured;
        policy.default_custom = None;
        policy.green_main_goal_minutes = 120;
        Ok(())
    })
    .unwrap();
    assert_eq!(built_in.effective.preset, "ticket-assured");
    assert_eq!(built_in.policy.green_main_goal_minutes, 120);
    let mut removed = repaired;
    removed.custom.clear();
    assert!(
        removed
            .replace(&settings, root)
            .unwrap()
            .policy
            .custom
            .is_empty()
    );
}
