//! Integration strategies (HS2-NEY1QH).
//!
//! The integrator runs under exactly one strategy per session generation. `serial` is
//! the default and today's behavior: an exact-tree affected gate, then a push, one
//! integration at a time. Other strategies are registered here so their tickets plug in
//! without touching every call site, but this executable refuses any strategy whose
//! descriptor is not `implemented`.
//!
//! A project allows strategies in its committed shared settings
//! ([`STRATEGY_POLICY_SETTING`]); every non-default strategy carries a recorded reason,
//! because such strategies deviate from shared rules such as `push-per-ticket`.

use std::io;
use std::path::Path;

use hotsheet_ticketing::checkouts::{CheckoutError, CheckoutRegistry};
use hotsheet_ticketing::{Scope, Settings, settings::SettingsError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::development_strategy::DevelopmentPolicy;

/// Failures shared by integration and development strategy policy (HS2-KT24W3).
#[derive(Debug, thiserror::Error)]
pub enum StrategyPolicyError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Unsupported(String),
    /// HS2-NK2F6K: a conditional write's expected revision no longer matches the policy.
    #[error("{0}")]
    Stale(String),
    #[error("invalid {key} setting: {error}")]
    InvalidSetting {
        key: &'static str,
        error: serde_json::Error,
    },
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Serialization(#[from] serde_json::Error),
}

pub(super) type PolicyResult<T> = Result<T, StrategyPolicyError>;

/// Shared project settings key holding the [`StrategyPolicy`].
pub const STRATEGY_POLICY_SETTING: &str = "integration_strategies";

/// Longest accepted allow reason, in characters.
pub const MAX_REASON_CHARS: usize = 500;

/// The typed registry of integration strategies. Adding a strategy means adding a
/// variant, its [`StrategyDescriptor`] and its [`StrategyRules`]; call sites consult
/// those rather than matching on names.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    clap::ValueEnum,
)]
#[serde(rename_all = "kebab-case")]
pub enum IntegrationStrategy {
    /// Per-ticket exact-tree affected gate, then push; one integration at a time.
    #[default]
    Serial,
    /// One smoke gate and one push for a batch of handoffs (HS2-9G0M3V).
    Batch,
    /// Batches staged on an integration branch; main fast-forwards to green (HS2-GT57BQ).
    CiStaged,
    /// One pull request per ticket, merged through the code host after approval and CI
    /// (HS2-SHA5NM).
    PrReview,
}

/// Metadata reported by `coordination capabilities` and `coordination strategies`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct StrategyDescriptor {
    pub name: &'static str,
    /// Whether this executable can run an integrator under the strategy.
    pub implemented: bool,
    /// The ticket that owns the strategy's behavior.
    pub ticket: &'static str,
    pub summary: &'static str,
}

/// Behavior switches the coordination runtime consults. Only rules some code path reads
/// belong here; a later strategy adds the rule together with the code that reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct StrategyRules {
    /// At most one assignment may be integrating or verifying at a time through `mark`
    /// and `resume-integration`. A batch opened atomically counts as one integration unit.
    pub exclusive_integration: bool,
    /// The integrator may open one batch of several integrating code handoffs, smoke-gate
    /// and push it once, and let CI test it together (HS2-9G0M3V).
    pub batch_integration: bool,
    /// Batches are pushed to an integration branch, may stack while CI runs, and `main`
    /// only fast-forwards to an exact green staged SHA (HS2-GT57BQ).
    pub staged_integration: bool,
    /// Each code handoff reaches `main` through its own reviewed pull request, merged by the
    /// code host after approval and CI; the integrator never pushes `main` (HS2-SHA5NM).
    pub review_integration: bool,
}

impl IntegrationStrategy {
    pub const ALL: [Self; 4] = [Self::Serial, Self::Batch, Self::CiStaged, Self::PrReview];

    pub const fn descriptor(self) -> StrategyDescriptor {
        match self {
            Self::Serial => StrategyDescriptor {
                name: "serial",
                implemented: true,
                ticket: "HS2-NEY1QH",
                summary: "Integrate one handoff at a time: exact-tree affected gate, push, then CI per ticket.",
            },
            Self::Batch => StrategyDescriptor {
                name: "batch",
                implemented: true,
                ticket: "HS2-9G0M3V",
                summary: "Integrate several handoffs, run one smoke gate, push once and let CI test the batch.",
            },
            Self::CiStaged => StrategyDescriptor {
                name: "ci-staged",
                implemented: true,
                ticket: "HS2-GT57BQ",
                summary: "Stage batches on an integration branch and fast-forward main only to a green SHA.",
            },
            Self::PrReview => StrategyDescriptor {
                name: "pr-review",
                implemented: true,
                ticket: "HS2-SHA5NM",
                summary: "Open one pull request per ticket and merge it through the code host after approval and CI.",
            },
        }
    }

    pub const fn rules(self) -> StrategyRules {
        match self {
            Self::Serial => StrategyRules {
                exclusive_integration: true,
                batch_integration: false,
                staged_integration: false,
                review_integration: false,
            },
            Self::Batch => StrategyRules {
                exclusive_integration: true,
                batch_integration: true,
                staged_integration: false,
                review_integration: false,
            },
            // HS2-GT57BQ: ci-staged reuses every batch rule and stages before main.
            Self::CiStaged => StrategyRules {
                exclusive_integration: true,
                batch_integration: true,
                staged_integration: true,
                review_integration: false,
            },
            // HS2-SHA5NM: several pull requests may await review at once, so pr-review
            // integration is not exclusive; the code host serializes merges into main.
            Self::PrReview => StrategyRules {
                exclusive_integration: false,
                batch_integration: false,
                staged_integration: false,
                review_integration: true,
            },
        }
    }

    pub const fn name(self) -> &'static str {
        self.descriptor().name
    }

    pub fn is_serial(&self) -> bool {
        *self == Self::Serial
    }

    pub fn parse(raw: &str) -> PolicyResult<Self> {
        Self::ALL
            .into_iter()
            .find(|strategy| strategy.name() == raw)
            .ok_or_else(|| {
                StrategyPolicyError::Invalid(format!(
                    "unknown integration strategy {raw}; known strategies: {}",
                    Self::ALL.map(Self::name).join(", ")
                ))
            })
    }
}

impl std::fmt::Display for IntegrationStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Every registered strategy's descriptor, in registry order.
pub const REGISTRY: [StrategyDescriptor; 4] = [
    IntegrationStrategy::Serial.descriptor(),
    IntegrationStrategy::Batch.descriptor(),
    IntegrationStrategy::CiStaged.descriptor(),
    IntegrationStrategy::PrReview.descriptor(),
];

/// A non-default strategy the project explicitly allows, with the recorded reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowedStrategy {
    pub strategy: IntegrationStrategy,
    pub reason: String,
    /// Batch only: when `main` stays red this long, the integrator falls back to serial
    /// (HS2-9G0M3V). Absent means [`CircuitBreaker::default`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circuit_breaker: Option<CircuitBreaker>,
    /// ci-staged only: the integration branch batches are pushed to before `main`
    /// (HS2-GT57BQ). Absent means [`DEFAULT_STAGING_BRANCH`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staging_branch: Option<String>,
}

/// The ci-staged integration branch when the project names none (HS2-GT57BQ).
pub const DEFAULT_STAGING_BRANCH: &str = "integration";

/// A staging branch is one plain, integrator-owned branch name: never `main`, and nothing
/// Git would read as a revision expression.
pub fn validate_staging_branch(name: &str) -> PolicyResult<()> {
    if name.is_empty()
        || name.len() > 100
        || !name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
        || name.contains("..")
        || name.contains("//")
        || name.ends_with('/')
        || name.ends_with('.')
        || name.ends_with(".lock")
    {
        return Err(StrategyPolicyError::Invalid(
            "staging branch must be a plain branch name of ASCII letters, digits, '-', '_', '.' or '/'".into(),
        ));
    }
    if name == "main" || name == "HEAD" {
        return Err(StrategyPolicyError::Invalid(
            "the staging branch must not be main".into(),
        ));
    }
    Ok(())
}

/// Batch circuit breaker thresholds (HS2-9G0M3V). Either limit trips the breaker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CircuitBreaker {
    /// Consecutive red batches that trip the breaker (1-100).
    pub max_red_batches: u32,
    /// Minutes `main` may stay red after the first red batch (1-10080).
    pub max_red_minutes: u32,
}

impl Default for CircuitBreaker {
    fn default() -> Self {
        Self {
            max_red_batches: 2,
            max_red_minutes: 120,
        }
    }
}

impl CircuitBreaker {
    pub fn validate(&self) -> PolicyResult<()> {
        if !(1..=100).contains(&self.max_red_batches) {
            return Err(StrategyPolicyError::Invalid(
                "circuit breaker max_red_batches must be 1-100".into(),
            ));
        }
        if !(1..=10_080).contains(&self.max_red_minutes) {
            return Err(StrategyPolicyError::Invalid(
                "circuit breaker max_red_minutes must be 1-10080".into(),
            ));
        }
        Ok(())
    }
}

/// The project's integration strategy policy. `serial` is always allowed and needs no
/// reason; an absent setting is the serial-only default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StrategyPolicy {
    #[serde(default)]
    pub default: IntegrationStrategy,
    #[serde(default)]
    pub allowed: Vec<AllowedStrategy>,
}

/// The policy together with the registry, as read by CLI and REST clients.
#[derive(Clone, Debug, Serialize)]
pub struct StrategyReport {
    pub policy: StrategyPolicy,
    pub registry: [StrategyDescriptor; 4],
    /// HS2-NK2F6K: the policy's content revision, for a conditional replacement
    /// (`If-Match`), so a read-modify-write cannot overwrite another client's edit.
    pub revision: String,
}

impl StrategyPolicy {
    /// Resolve the same linked legacy settings as the checkout API before any settings lock.
    /// Unregistered checkouts retain project-root settings without assuming a ticket source.
    pub fn settings_for_checkout(
        project: &Path,
        registry_home: &Path,
    ) -> Result<Settings, CheckoutError> {
        let registry = CheckoutRegistry::new(registry_home.join("checkouts.json"));
        let registered = registry.checkout_identity_at_root(project)?;
        Ok(registered.map_or_else(
            || Settings::for_project(project),
            |(checkout, _)| checkout.settings(),
        ))
    }

    pub fn report(self) -> StrategyReport {
        let revision = self.revision();
        StrategyReport {
            policy: self,
            registry: REGISTRY,
            revision,
        }
    }

    /// HS2-NK2F6K: a content revision of the policy (16 hex digits of the SHA-256 of its
    /// JSON). Equal policies share a revision, so it changes exactly when the policy does.
    pub fn revision(&self) -> String {
        use sha2::{Digest, Sha256};
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        Sha256::digest(&bytes)
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// HS2-NK2F6K: replace the policy only if the stored one still has `expected` revision,
    /// checked under the same settings lock as the write. `None` replaces unconditionally.
    pub fn write_if_revision(
        &self,
        settings: &Settings,
        expected: Option<&str>,
    ) -> PolicyResult<()> {
        Self::write_shared(settings, |map| {
            if let Some(expected) = expected {
                let current = Self::from_shared_map(map)?.revision();
                if current != expected {
                    return Err(StrategyPolicyError::Stale(format!(
                        "the integration strategy policy changed since it was read (revision {current}, expected {expected}); read it again"
                    )));
                }
            }
            Ok(self.clone())
        })
        .map(|_| ())
    }

    pub fn validate(&self) -> PolicyResult<()> {
        let mut seen = std::collections::BTreeSet::new();
        for entry in &self.allowed {
            if entry.strategy.is_serial() {
                return Err(StrategyPolicyError::Invalid(
                    "serial is always allowed; do not list it".into(),
                ));
            }
            if !seen.insert(entry.strategy) {
                return Err(StrategyPolicyError::Invalid(format!(
                    "integration strategy {} is listed more than once",
                    entry.strategy
                )));
            }
            let reason = entry.reason.trim();
            if reason.is_empty() || reason.chars().count() > MAX_REASON_CHARS {
                return Err(StrategyPolicyError::Invalid(format!(
                    "allowing integration strategy {} requires a reason of 1-{MAX_REASON_CHARS} characters",
                    entry.strategy
                )));
            }
            if let Some(breaker) = &entry.circuit_breaker {
                if !entry.strategy.rules().batch_integration {
                    return Err(StrategyPolicyError::Invalid(
                        "only the batch and ci-staged strategies have a circuit breaker".into(),
                    ));
                }
                breaker.validate()?;
            }
            if let Some(branch) = &entry.staging_branch {
                if !entry.strategy.rules().staged_integration {
                    return Err(StrategyPolicyError::Invalid(
                        "only the ci-staged strategy has a staging branch".into(),
                    ));
                }
                validate_staging_branch(branch)?;
            }
        }
        if !self.is_allowed(self.default) {
            return Err(StrategyPolicyError::Invalid(format!(
                "default integration strategy {} must be serial or an allowed strategy",
                self.default
            )));
        }
        Ok(())
    }

    pub fn is_allowed(&self, strategy: IntegrationStrategy) -> bool {
        strategy.is_serial() || self.allowed.iter().any(|entry| entry.strategy == strategy)
    }

    /// The batch circuit breaker thresholds: the allowed batch entry's, else the default.
    pub fn circuit_breaker(&self) -> CircuitBreaker {
        self.circuit_breaker_for(IntegrationStrategy::Batch)
    }

    /// The circuit breaker thresholds of one strategy's entry, else the default
    /// (HS2-GT57BQ: batch and ci-staged keep their own).
    pub fn circuit_breaker_for(&self, strategy: IntegrationStrategy) -> CircuitBreaker {
        self.allowed
            .iter()
            .find(|entry| entry.strategy == strategy)
            .and_then(|entry| entry.circuit_breaker)
            .unwrap_or_default()
    }

    /// The ci-staged integration branch (HS2-GT57BQ).
    pub fn staging_branch(&self) -> String {
        self.allowed
            .iter()
            .find(|entry| entry.strategy.rules().staged_integration)
            .and_then(|entry| entry.staging_branch.clone())
            .unwrap_or_else(|| DEFAULT_STAGING_BRANCH.to_owned())
    }

    /// The strategy a new integrator generation runs under: the explicit request, else the
    /// project default. Refused when the project does not allow it or this executable does
    /// not implement it.
    pub fn resolve(
        &self,
        requested: Option<IntegrationStrategy>,
    ) -> PolicyResult<IntegrationStrategy> {
        let strategy = requested.unwrap_or(self.default);
        if !self.is_allowed(strategy) {
            return Err(StrategyPolicyError::Conflict(format!(
                "integration strategy {strategy} is not allowed by this project; allow it with \
                 `coordination strategy-allow --strategy {strategy} --reason <why>`"
            )));
        }
        let descriptor = strategy.descriptor();
        if !descriptor.implemented {
            return Err(StrategyPolicyError::Unsupported(format!(
                "integration strategy {strategy} is not implemented by this executable yet ({}); use serial",
                descriptor.ticket
            )));
        }
        Ok(strategy)
    }

    /// Read the committed project policy. Strategies are a project decision, so a
    /// machine-local or global value is never consulted.
    pub fn read(settings: &Settings) -> PolicyResult<Self> {
        Self::from_shared_map(&settings.map(Scope::Shared)?)
    }

    pub(super) fn from_shared_map(map: &Map<String, Value>) -> PolicyResult<Self> {
        let Some(value) = map.get(STRATEGY_POLICY_SETTING) else {
            return Ok(Self::default());
        };
        let policy =
            Self::deserialize(value).map_err(|error| StrategyPolicyError::InvalidSetting {
                key: STRATEGY_POLICY_SETTING,
                error,
            })?;
        policy.validate()?;
        Ok(policy)
    }

    /// Validate and replace the committed project policy.
    pub fn write(&self, settings: &Settings) -> PolicyResult<()> {
        Self::write_shared(settings, |_| Ok(self.clone())).map(|_| ())
    }

    /// Apply a headless edit to the current allowlist or default under the same lock.
    pub fn update(
        settings: &Settings,
        edit: impl FnOnce(&mut Self) -> PolicyResult<()>,
    ) -> PolicyResult<Self> {
        Self::write_shared(settings, |map| {
            let mut policy = Self::from_shared_map(map)?;
            edit(&mut policy)?;
            Ok(policy)
        })
    }

    fn write_shared(
        settings: &Settings,
        select: impl FnOnce(&Map<String, Value>) -> PolicyResult<Self>,
    ) -> PolicyResult<Self> {
        settings.update_shared_value(STRATEGY_POLICY_SETTING, |map| {
            let mut policy = select(map)?;
            policy.validate()?;
            // HS2-K155DM: validate the saved development policy against the
            // proposed allowlist, including when a replacement repairs the existing key.
            DevelopmentPolicy::from_shared_map(map)?.validate_against(&policy)?;
            for entry in &mut policy.allowed {
                entry.reason = entry.reason.trim().to_owned();
            }
            policy.allowed.sort_by_key(|entry| entry.strategy);
            Ok((serde_json::to_value(&policy)?, policy))
        })
    }

    /// Allow (or re-justify) a non-default strategy.
    pub fn allow(&mut self, strategy: IntegrationStrategy, reason: &str) -> PolicyResult<()> {
        self.allow_with_breaker(strategy, reason, None)
    }

    /// Allow ci-staged (or re-justify it) with an optional integration branch name;
    /// re-allowing without one keeps the recorded branch (HS2-GT57BQ).
    pub fn allow_with_options(
        &mut self,
        strategy: IntegrationStrategy,
        reason: &str,
        circuit_breaker: Option<CircuitBreaker>,
        staging_branch: Option<String>,
    ) -> PolicyResult<()> {
        self.allow_with_breaker(strategy, reason, circuit_breaker)?;
        if staging_branch.is_some()
            && let Some(entry) = self.allowed.iter_mut().find(|e| e.strategy == strategy)
        {
            entry.staging_branch = staging_branch;
        }
        self.validate()
    }

    /// Allow a strategy with batch circuit breaker thresholds. Re-allowing without
    /// thresholds keeps the ones already recorded.
    pub fn allow_with_breaker(
        &mut self,
        strategy: IntegrationStrategy,
        reason: &str,
        circuit_breaker: Option<CircuitBreaker>,
    ) -> PolicyResult<()> {
        if strategy.is_serial() {
            return Err(StrategyPolicyError::Invalid(
                "serial is always allowed; do not list it".into(),
            ));
        }
        let existing = self.allowed.iter().find(|entry| entry.strategy == strategy);
        let kept = existing.and_then(|entry| entry.circuit_breaker);
        let kept_branch = existing.and_then(|entry| entry.staging_branch.clone());
        self.allowed.retain(|entry| entry.strategy != strategy);
        self.allowed.push(AllowedStrategy {
            strategy,
            reason: reason.to_owned(),
            circuit_breaker: circuit_breaker.or(kept),
            staging_branch: kept_branch,
        });
        self.validate()
    }

    /// Withdraw a strategy. The current default cannot be withdrawn.
    pub fn disallow(&mut self, strategy: IntegrationStrategy) -> PolicyResult<()> {
        if strategy.is_serial() {
            return Err(StrategyPolicyError::Invalid(
                "serial is always allowed and cannot be withdrawn".into(),
            ));
        }
        if self.default == strategy {
            return Err(StrategyPolicyError::Conflict(format!(
                "{strategy} is the project default; set another default first"
            )));
        }
        self.allowed.retain(|entry| entry.strategy != strategy);
        self.validate()
    }

    pub fn set_default(&mut self, strategy: IntegrationStrategy) -> PolicyResult<()> {
        self.default = strategy;
        self.validate()
    }
}

/// What an integrator registration asks for. `requested` is an explicit, already
/// policy-checked `--strategy`; `default` is the policy-resolved strategy for a new
/// generation. A renewal of the same generation keeps its recorded strategy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StrategyRequest {
    pub requested: Option<IntegrationStrategy>,
    pub default: IntegrationStrategy,
    /// Confirms every participant runs a schema-eight artifact before the first
    /// non-serial strategy is recorded.
    pub all_participants_upgraded: bool,
}

impl StrategyRequest {
    /// Resolve against the project policy before any state lock is taken.
    pub fn from_policy(
        policy: &StrategyPolicy,
        requested: Option<IntegrationStrategy>,
        all_participants_upgraded: bool,
    ) -> PolicyResult<Self> {
        Ok(Self {
            requested: requested.map(|s| policy.resolve(Some(s))).transpose()?,
            default: policy.resolve(None)?,
            all_participants_upgraded,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch_allowed() -> StrategyPolicy {
        StrategyPolicy {
            default: IntegrationStrategy::Serial,
            allowed: vec![AllowedStrategy {
                strategy: IntegrationStrategy::Batch,
                reason: "throughput".into(),
                circuit_breaker: None,
                staging_branch: None,
            }],
        }
    }

    #[test]
    fn hs2_ney1qh_registry_names_round_trip_and_only_built_strategies_are_implemented() {
        for strategy in IntegrationStrategy::ALL {
            assert_eq!(
                IntegrationStrategy::parse(strategy.name()).unwrap(),
                strategy
            );
            assert_eq!(
                serde_json::to_value(strategy).unwrap(),
                serde_json::json!(strategy.name())
            );
            // HS2-SHA5NM: only pr-review lets several integrations await review at once.
            assert_eq!(
                strategy.rules().exclusive_integration,
                strategy != IntegrationStrategy::PrReview
            );
            assert_eq!(
                strategy.rules().review_integration,
                strategy == IntegrationStrategy::PrReview
            );
            // HS2-9G0M3V/HS2-GT57BQ: batch and ci-staged open multi-handoff units; only
            // ci-staged stages them before main.
            assert_eq!(
                strategy.rules().batch_integration,
                matches!(
                    strategy,
                    IntegrationStrategy::Batch | IntegrationStrategy::CiStaged
                )
            );
            assert_eq!(
                strategy.rules().staged_integration,
                strategy == IntegrationStrategy::CiStaged
            );
        }
        assert_eq!(
            REGISTRY
                .iter()
                .filter(|d| d.implemented)
                .map(|d| d.name)
                .collect::<Vec<_>>(),
            ["serial", "batch", "ci-staged", "pr-review"]
        );
        assert!(IntegrationStrategy::parse("merge-queue").is_err());
    }

    #[test]
    fn hs2_ney1qh_default_policy_resolves_serial_and_refuses_unlisted_strategies() {
        let policy = StrategyPolicy::default();
        assert_eq!(policy.resolve(None).unwrap(), IntegrationStrategy::Serial);
        assert_eq!(
            policy.resolve(Some(IntegrationStrategy::Serial)).unwrap(),
            IntegrationStrategy::Serial
        );
        let refused = policy
            .resolve(Some(IntegrationStrategy::Batch))
            .unwrap_err()
            .to_string();
        assert!(refused.contains("not allowed by this project"), "{refused}");
    }

    #[test]
    fn hs2_gt57bq_ci_staged_resolves_when_allowed_and_keeps_its_staging_branch() {
        assert!(
            StrategyPolicy::default()
                .resolve(Some(IntegrationStrategy::CiStaged))
                .unwrap_err()
                .to_string()
                .contains("not allowed by this project")
        );
        let mut policy = StrategyPolicy::default();
        assert_eq!(policy.staging_branch(), DEFAULT_STAGING_BRANCH);
        policy
            .allow(IntegrationStrategy::CiStaged, "keep main green")
            .unwrap();
        assert_eq!(
            policy.resolve(Some(IntegrationStrategy::CiStaged)).unwrap(),
            IntegrationStrategy::CiStaged
        );
        assert_eq!(policy.staging_branch(), "integration");
        let custom = CircuitBreaker {
            max_red_batches: 4,
            max_red_minutes: 60,
        };
        policy
            .allow_with_options(
                IntegrationStrategy::CiStaged,
                "keep main green",
                Some(custom),
                Some("staging/ci".into()),
            )
            .unwrap();
        assert_eq!(policy.staging_branch(), "staging/ci");
        // Each strategy keeps its own breaker; batch still has the default.
        assert_eq!(
            policy.circuit_breaker_for(IntegrationStrategy::CiStaged),
            custom
        );
        assert_eq!(policy.circuit_breaker(), CircuitBreaker::default());
        // Re-justifying keeps the recorded branch and breaker.
        policy
            .allow(IntegrationStrategy::CiStaged, "re-justified")
            .unwrap();
        assert_eq!(policy.staging_branch(), "staging/ci");
        assert_eq!(
            policy.circuit_breaker_for(IntegrationStrategy::CiStaged),
            custom
        );
        for invalid in [
            "main", "HEAD", "", "-x", "a..b", "a/", "a.lock", "a b", "a~1", "a//b",
        ] {
            assert!(
                StrategyPolicy::default()
                    .allow_with_options(
                        IntegrationStrategy::CiStaged,
                        "x",
                        None,
                        Some(invalid.into())
                    )
                    .is_err(),
                "{invalid}"
            );
        }
        let refused = StrategyPolicy::default()
            .allow_with_options(IntegrationStrategy::Batch, "x", None, Some("int".into()))
            .unwrap_err()
            .to_string();
        assert!(refused.contains("only the ci-staged strategy"), "{refused}");
    }

    #[test]
    fn hs2_9g0m3v_batch_resolves_only_when_the_project_allows_it() {
        assert!(
            StrategyPolicy::default()
                .resolve(Some(IntegrationStrategy::Batch))
                .unwrap_err()
                .to_string()
                .contains("not allowed by this project")
        );
        assert_eq!(
            batch_allowed()
                .resolve(Some(IntegrationStrategy::Batch))
                .unwrap(),
            IntegrationStrategy::Batch
        );
    }

    #[test]
    fn hs2_9g0m3v_circuit_breaker_thresholds_validate_default_and_survive_rejustification() {
        let mut policy = StrategyPolicy::default();
        assert_eq!(policy.circuit_breaker(), CircuitBreaker::default());
        let custom = CircuitBreaker {
            max_red_batches: 3,
            max_red_minutes: 30,
        };
        policy
            .allow_with_breaker(IntegrationStrategy::Batch, "throughput", Some(custom))
            .unwrap();
        assert_eq!(policy.circuit_breaker(), custom);
        policy
            .allow(IntegrationStrategy::Batch, "re-justified")
            .unwrap();
        assert_eq!(policy.circuit_breaker(), custom);
        for invalid in [(0, 30), (2, 0), (101, 30), (2, 10_081)] {
            let invalid = CircuitBreaker {
                max_red_batches: invalid.0,
                max_red_minutes: invalid.1,
            };
            assert!(
                StrategyPolicy::default()
                    .allow_with_breaker(IntegrationStrategy::Batch, "x", Some(invalid))
                    .is_err()
            );
        }
        // HS2-GT57BQ: ci-staged has its own breaker too.
        assert!(
            StrategyPolicy::default()
                .allow_with_breaker(IntegrationStrategy::CiStaged, "x", Some(custom))
                .is_ok()
        );
    }

    #[test]
    fn hs2_ney1qh_policy_validation_requires_reasons_unique_entries_and_an_allowed_default() {
        let mut policy = StrategyPolicy::default();
        assert!(policy.allow(IntegrationStrategy::Batch, "  ").is_err());
        assert!(policy.allow(IntegrationStrategy::Serial, "x").is_err());
        assert!(
            policy
                .allow(
                    IntegrationStrategy::Batch,
                    &"x".repeat(MAX_REASON_CHARS + 1)
                )
                .is_err()
        );
        let mut policy = StrategyPolicy::default();
        assert!(policy.set_default(IntegrationStrategy::Batch).is_err());
        let mut policy = StrategyPolicy::default();
        policy
            .allow(IntegrationStrategy::Batch, "throughput")
            .unwrap();
        policy
            .allow(IntegrationStrategy::Batch, "re-justified")
            .unwrap();
        assert_eq!(policy.allowed.len(), 1);
        assert_eq!(policy.allowed[0].reason, "re-justified");
        policy.set_default(IntegrationStrategy::Batch).unwrap();
        assert!(policy.disallow(IntegrationStrategy::Batch).is_err());
        assert!(policy.disallow(IntegrationStrategy::Serial).is_err());
        policy.set_default(IntegrationStrategy::Serial).unwrap();
        policy.disallow(IntegrationStrategy::Batch).unwrap();
        assert!(policy.allowed.is_empty());
        let duplicate = StrategyPolicy {
            default: IntegrationStrategy::Serial,
            allowed: vec![batch_allowed().allowed[0].clone(); 2],
        };
        assert!(duplicate.validate().is_err());
    }

    #[test]
    fn hs2_ney1qh_policy_round_trips_through_shared_settings_only() {
        let root = tempfile::tempdir().unwrap();
        let settings = Settings::for_project(root.path());
        assert_eq!(
            StrategyPolicy::read(&settings).unwrap(),
            StrategyPolicy::default()
        );
        let mut policy = batch_allowed();
        policy.allowed[0].reason = "  throughput  ".into();
        policy.write(&settings).unwrap();
        assert_eq!(StrategyPolicy::read(&settings).unwrap(), batch_allowed());
        // A machine-local value never changes the committed project decision.
        settings
            .set(
                STRATEGY_POLICY_SETTING,
                serde_json::json!({"default": "serial"}),
                Scope::Local,
            )
            .unwrap();
        assert_eq!(StrategyPolicy::read(&settings).unwrap(), batch_allowed());
        settings
            .set(
                STRATEGY_POLICY_SETTING,
                serde_json::json!({"default": "batch"}),
                Scope::Shared,
            )
            .unwrap();
        assert!(StrategyPolicy::read(&settings).is_err());
        settings
            .set(
                STRATEGY_POLICY_SETTING,
                serde_json::json!({"default": "serial", "extra": 1}),
                Scope::Shared,
            )
            .unwrap();
        assert!(StrategyPolicy::read(&settings).is_err());
    }

    #[test]
    fn hs2_ney1qh_request_resolves_explicit_and_default_before_locking() {
        let request =
            StrategyRequest::from_policy(&StrategyPolicy::default(), None, false).unwrap();
        assert_eq!(request, StrategyRequest::default());
        // Not allowed by the default policy.
        assert!(
            StrategyRequest::from_policy(
                &StrategyPolicy::default(),
                Some(IntegrationStrategy::CiStaged),
                true
            )
            .is_err()
        );
    }
}
