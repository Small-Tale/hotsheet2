//! Project development and testing policy (HS2-BF79YX).
//!
//! This is deliberately separate from the integration permission list. A preset
//! chooses an allowed integration strategy but cannot grant that permission.

use std::collections::BTreeMap;
use std::path::Path;

use hotsheet_ticketing::{Scope, Settings};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::strategy::{
    CircuitBreaker, IntegrationStrategy, PolicyResult, StrategyPolicy, StrategyPolicyError,
    validate_staging_branch,
};

pub const DEVELOPMENT_POLICY_SETTING: &str = "development_strategy";
pub const DEVELOPMENT_POLICY_VERSION: u32 = 3;
/// The version that holds custom strategies without a release train (HS2-ARJNJV).
pub const DEVELOPMENT_POLICY_VERSION_CUSTOM: u32 = 2;
/// The version that holds a custom strategy's release train (HS2-RCKZSE). A policy is
/// written at the lowest version that holds its contents, so older readers keep working
/// until a project adopts a train.
pub const DEVELOPMENT_POLICY_VERSION_TRAIN: u32 = 3;
pub const DEFAULT_GREEN_MAIN_GOAL_MINUTES: u32 = 360;
/// CI First's best-effort local budget when the policy names none (HS2-ZGS7JP).
pub const DEFAULT_BEST_EFFORT_BUDGET_MINUTES: u32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum DevelopmentPreset {
    #[default]
    TicketAssured,
    SteadyMain,
    RiskGuided,
    /// HS2-ZGS7JP: best-effort budgeted local checks, a direct push to main without a
    /// full-gate receipt, and the covering main CI run as the gate.
    CiFirst,
}

impl DevelopmentPreset {
    pub const ALL: [Self; 4] = [
        Self::TicketAssured,
        Self::SteadyMain,
        Self::RiskGuided,
        Self::CiFirst,
    ];

    pub const fn integration(self) -> IntegrationStrategy {
        match self {
            Self::TicketAssured | Self::CiFirst => IntegrationStrategy::Serial,
            Self::SteadyMain | Self::RiskGuided => IntegrationStrategy::CiStaged,
        }
    }

    pub const fn local_gate(self) -> LocalGate {
        match self {
            Self::TicketAssured => LocalGate::FullLocal,
            Self::SteadyMain => LocalGate::Targeted,
            Self::RiskGuided => LocalGate::RiskSelected,
            Self::CiFirst => LocalGate::BestEffort,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::TicketAssured => "ticket-assured",
            Self::SteadyMain => "steady-main",
            Self::RiskGuided => "risk-guided",
            Self::CiFirst => "ci-first",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LocalGate {
    FullLocal,
    Targeted,
    RiskSelected,
    /// HS2-ZGS7JP: affected checks within a strict time budget for every tier; the rest is
    /// deferred to CI. Only the CI First preset selects it.
    BestEffort,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RiskTier {
    T0,
    #[default]
    T1,
    T2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TestPlanTiming {
    BeforeWork,
    BeforeHandoff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RedCiRecovery {
    AttributeAndRetry,
    FallbackToSerial,
}

/// A project-owned profile may select only gates the checked-in gate already knows.
/// No field accepts an executable command or waives an affected mandatory stage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomDevelopmentStrategy {
    pub integration: IntegrationStrategy,
    pub local_gate: LocalGate,
    pub minimum_tier: RiskTier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_minutes: Option<u32>,
    #[serde(default)]
    pub browser: bool,
    #[serde(default)]
    pub platform: bool,
    #[serde(default)]
    pub perf: bool,
    pub test_plan_timing: TestPlanTiming,
    /// Name of the connected CI check that will verify the exact main SHA.
    pub ci_gate: String,
    /// Required for ci-staged, matching the allowed integration strategy's branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staging_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green_main_goal_minutes: Option<u32>,
    pub red_ci_recovery: RedCiRecovery,
    /// ci-staged only: promote main only when a release train departs (HS2-RCKZSE).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_train: Option<super::release_train::ReleaseTrain>,
}

impl CustomDevelopmentStrategy {
    fn validate(&self, integration_policy: &StrategyPolicy) -> PolicyResult<()> {
        if self.local_gate == LocalGate::BestEffort {
            return Err(StrategyPolicyError::Invalid(
                "the best-effort local gate belongs to the CI First preset; select --preset ci-first".into(),
            ));
        }
        if self.ci_gate != "CI" {
            return Err(StrategyPolicyError::Invalid(
                "custom development strategy requires the connected CI gate; this checkout supports only CI".into(),
            ));
        }
        if self
            .budget_minutes
            .is_some_and(|minutes| !(1..=1_440).contains(&minutes))
        {
            return Err(StrategyPolicyError::Invalid(
                "custom local budget must be 1-1440 minutes".into(),
            ));
        }
        if self.minimum_tier == RiskTier::T2 && self.budget_minutes.is_some() {
            return Err(StrategyPolicyError::Invalid(
                "a T2 minimum cannot have a local time budget".into(),
            ));
        }
        if self.local_gate == LocalGate::FullLocal && self.budget_minutes.is_some() {
            return Err(StrategyPolicyError::Invalid(
                "a full local gate cannot have a time budget".into(),
            ));
        }
        if self
            .green_main_goal_minutes
            .is_some_and(|minutes| !(1..=10_080).contains(&minutes))
        {
            return Err(StrategyPolicyError::Invalid(
                "custom green-main goal must be 1-10080 minutes".into(),
            ));
        }
        if self.integration == IntegrationStrategy::CiStaged {
            let branch = self.staging_branch.as_deref().ok_or_else(|| {
                StrategyPolicyError::Invalid(
                    "ci-staged custom strategy requires a staging branch".into(),
                )
            })?;
            validate_staging_branch(branch)?;
            if branch != integration_policy.staging_branch() {
                return Err(StrategyPolicyError::Conflict(
                    "custom staging branch must match the allowed integration strategy branch"
                        .into(),
                ));
            }
        } else if self.staging_branch.is_some() {
            return Err(StrategyPolicyError::Invalid(
                "only ci-staged custom strategies have a staging branch".into(),
            ));
        }
        if let Some(train) = &self.release_train {
            if self.integration != IntegrationStrategy::CiStaged {
                return Err(StrategyPolicyError::Invalid(
                    "a release train needs ci-staged integration".into(),
                ));
            }
            train.validate()?;
        }
        if !matches!(
            (self.integration, self.red_ci_recovery),
            (
                IntegrationStrategy::Serial | IntegrationStrategy::PrReview,
                RedCiRecovery::AttributeAndRetry
            ) | (
                IntegrationStrategy::Batch | IntegrationStrategy::CiStaged,
                RedCiRecovery::FallbackToSerial
            )
        ) {
            return Err(StrategyPolicyError::Invalid(
                "custom red-CI recovery must match the integration strategy: serial and pr-review attribute and retry; batch and ci-staged fall back to serial through their circuit breaker".into(),
            ));
        }
        integration_policy.resolve(Some(self.integration))?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevelopmentPolicy {
    pub version: u32,
    #[serde(default)]
    pub default: DevelopmentPreset,
    #[serde(default = "default_green_main_goal")]
    pub green_main_goal_minutes: u32,
    /// CI First's best-effort local budget in minutes (1-1440; default 10, HS2-ZGS7JP).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_effort_budget_minutes: Option<u32>,
    /// Require a local receipt while opted-in CI First is above either red limit (HS2-KW2R9T).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_first_circuit_breaker: Option<CircuitBreaker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_custom: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, CustomDevelopmentStrategy>,
    /// This is runtime provenance, never a committed policy field. An absent
    /// shared setting preserves the pre-BF risk-tier gate (HS2-BF79YX).
    #[serde(skip)]
    pub configured: bool,
}

const fn default_green_main_goal() -> u32 {
    DEFAULT_GREEN_MAIN_GOAL_MINUTES
}

impl Default for DevelopmentPolicy {
    fn default() -> Self {
        Self {
            version: 1,
            default: DevelopmentPreset::TicketAssured,
            green_main_goal_minutes: DEFAULT_GREEN_MAIN_GOAL_MINUTES,
            best_effort_budget_minutes: None,
            ci_first_circuit_breaker: None,
            default_custom: None,
            custom: BTreeMap::new(),
            configured: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SelectionSource {
    UnconfiguredProject,
    Project,
    Session,
    Ticket,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DevelopmentSelection {
    pub preset: String,
    pub source: SelectionSource,
    pub integration: IntegrationStrategy,
    pub local_gate: LocalGate,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<CustomDevelopmentStrategy>,
    /// Every preset except CI First retains the verified exact-SHA main promotion boundary;
    /// under CI First the covering main CI run after the push is the gate (HS2-ZGS7JP).
    pub require_green_main_sha: bool,
    /// CI failure attribution is mandatory before completion for staged presets too.
    pub attribute_red_ci_before_completion: bool,
    pub green_main_goal_minutes: Option<u32>,
    /// The best-effort local budget in minutes; present only for the best-effort gate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_budget_minutes: Option<u32>,
    /// Thresholds for the gate and push to evaluate against exact full main CI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ci_first_circuit_breaker: Option<CircuitBreaker>,
    /// HS2-ZGS7JP: `scripts/push.sh` may push to main without a full-gate receipt.
    pub push_without_receipt: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct DevelopmentReport {
    pub policy: DevelopmentPolicy,
    pub effective: DevelopmentSelection,
    pub presets: [DevelopmentPreset; 4],
}

impl DevelopmentPolicy {
    pub fn validate(&self) -> PolicyResult<()> {
        if !(1..=DEVELOPMENT_POLICY_VERSION).contains(&self.version) {
            return Err(StrategyPolicyError::Unsupported(format!(
                "development strategy version {} is unsupported; expected 1 to {}",
                self.version, DEVELOPMENT_POLICY_VERSION
            )));
        }
        if self.version < DEVELOPMENT_POLICY_VERSION_TRAIN && self.holds_release_train() {
            return Err(StrategyPolicyError::Invalid(format!(
                "a release train needs development strategy version {DEVELOPMENT_POLICY_VERSION_TRAIN}"
            )));
        }
        if !(1..=10_080).contains(&self.green_main_goal_minutes) {
            return Err(StrategyPolicyError::Invalid(
                "green-main goal must be 1-10080 minutes".into(),
            ));
        }
        if self
            .best_effort_budget_minutes
            .is_some_and(|minutes| !(1..=1_440).contains(&minutes))
        {
            return Err(StrategyPolicyError::Invalid(
                "best-effort local budget must be 1-1440 minutes".into(),
            ));
        }
        if let Some(breaker) = self.ci_first_circuit_breaker {
            breaker.validate()?;
        }
        if self.version == 1 && (self.default_custom.is_some() || !self.custom.is_empty()) {
            return Err(StrategyPolicyError::Invalid(
                "version 1 development policy cannot contain custom strategies; use version 2"
                    .into(),
            ));
        }
        if self.custom.len() > 20 {
            return Err(StrategyPolicyError::Invalid(
                "at most 20 custom strategies are supported".into(),
            ));
        }
        for name in self.custom.keys() {
            if !(1..=40).contains(&name.len())
                || !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
                || name.ends_with('-')
                || name.contains("--")
                || DevelopmentPreset::ALL
                    .iter()
                    .any(|preset| preset.name() == name)
            {
                return Err(StrategyPolicyError::Invalid(format!(
                    "custom strategy name {name:?} must be unique lower-case kebab-case, 1-40 characters"
                )));
            }
        }
        if let Some(name) = &self.default_custom
            && !self.custom.contains_key(name)
        {
            return Err(StrategyPolicyError::Invalid(format!(
                "unknown default custom strategy {name}"
            )));
        }
        Ok(())
    }

    /// Whether any custom strategy has a release train (HS2-RCKZSE).
    pub fn holds_release_train(&self) -> bool {
        self.custom
            .values()
            .any(|custom| custom.release_train.is_some())
    }

    /// The lowest version that holds this policy's custom strategies: 2, or 3 with a
    /// release train. Built-in-only policies keep their version.
    pub fn custom_version(&self) -> u32 {
        if self.holds_release_train() {
            DEVELOPMENT_POLICY_VERSION_TRAIN
        } else {
            DEVELOPMENT_POLICY_VERSION_CUSTOM
        }
    }

    /// A ticket instruction takes precedence over a session instruction and the
    /// committed project default. Neither override can waive a mandatory gate or
    /// select an integration strategy the project has not explicitly authorized.
    pub fn resolve(
        &self,
        integration_policy: &StrategyPolicy,
        session: Option<DevelopmentPreset>,
        ticket: Option<DevelopmentPreset>,
    ) -> PolicyResult<DevelopmentSelection> {
        self.resolve_named(
            integration_policy,
            session.map(DevelopmentPreset::name),
            ticket.map(DevelopmentPreset::name),
        )
    }

    pub fn resolve_named(
        &self,
        integration_policy: &StrategyPolicy,
        session: Option<&str>,
        ticket: Option<&str>,
    ) -> PolicyResult<DevelopmentSelection> {
        self.validate()?;
        let (name, source) = match (ticket, session) {
            (Some(preset), _) => (preset, SelectionSource::Ticket),
            (None, Some(preset)) => (preset, SelectionSource::Session),
            (None, None) if !self.configured => {
                (self.default.name(), SelectionSource::UnconfiguredProject)
            }
            (None, None) => (
                self.default_custom
                    .as_deref()
                    .unwrap_or(self.default.name()),
                SelectionSource::Project,
            ),
        };
        let builtin = DevelopmentPreset::ALL
            .iter()
            .copied()
            .find(|preset| preset.name() == name);
        let custom = if builtin.is_none() {
            Some(self.custom.get(name).ok_or_else(|| {
                StrategyPolicyError::Invalid(format!("unknown development strategy {name}"))
            })?)
        } else {
            None
        };
        if let Some(custom) = custom {
            custom.validate(integration_policy)?;
        }
        let integration = if source == SelectionSource::UnconfiguredProject {
            integration_policy.resolve(None)?
        } else if let Some(custom) = custom {
            custom.integration
        } else {
            integration_policy
                .resolve(Some(builtin.expect("built-in selection").integration()))
                .map_err(|error| {
                    StrategyPolicyError::Conflict(format!(
                        "development preset {} conflicts with project integration policy: {error}",
                        name
                    ))
                })?
        };
        let ci_first = source != SelectionSource::UnconfiguredProject
            && builtin == Some(DevelopmentPreset::CiFirst);
        Ok(DevelopmentSelection {
            preset: name.to_owned(),
            source,
            integration,
            local_gate: if source == SelectionSource::UnconfiguredProject {
                LocalGate::RiskSelected
            } else if let Some(custom) = custom {
                custom.local_gate
            } else {
                builtin.expect("built-in selection").local_gate()
            },
            custom: custom.cloned(),
            require_green_main_sha: !ci_first,
            attribute_red_ci_before_completion: true,
            green_main_goal_minutes: custom
                .and_then(|custom| custom.green_main_goal_minutes)
                .or_else(|| {
                    (builtin == Some(DevelopmentPreset::SteadyMain))
                        .then_some(self.green_main_goal_minutes)
                }),
            local_budget_minutes: ci_first.then(|| {
                self.best_effort_budget_minutes
                    .unwrap_or(DEFAULT_BEST_EFFORT_BUDGET_MINUTES)
            }),
            ci_first_circuit_breaker: self.ci_first_circuit_breaker.filter(|_| ci_first),
            push_without_receipt: ci_first,
        })
    }

    pub fn report(&self, integration_policy: &StrategyPolicy) -> PolicyResult<DevelopmentReport> {
        Ok(DevelopmentReport {
            policy: self.clone(),
            effective: self.resolve(integration_policy, None, None)?,
            presets: DevelopmentPreset::ALL,
        })
    }

    pub fn validate_against(&self, integration_policy: &StrategyPolicy) -> PolicyResult<()> {
        self.resolve(integration_policy, None, None)?;
        for custom in self.custom.values() {
            custom.validate(integration_policy)?;
        }
        Ok(())
    }

    /// The checked-in CI adapter supports only the GitHub `CI` workflow on a
    /// project with an origin. The staging branch is scratch and need not exist.
    pub fn validate_project_capabilities(&self, project: &Path) -> PolicyResult<()> {
        if self.custom.is_empty() {
            return Ok(());
        }
        let workflow = project.join(".github/workflows/ci.yml");
        let source = std::fs::read_to_string(&workflow).map_err(|_| {
            StrategyPolicyError::Invalid(
                "custom development strategy requires a configured .github/workflows/ci.yml CI workflow".into()
            )
        })?;
        if !source.lines().any(|line| line.trim() == "name: CI") {
            return Err(StrategyPolicyError::Invalid(
                "custom development strategy requires a CI workflow named CI".into(),
            ));
        }
        let origin = hotsheet_ticketing::git::launch("git")
            .current_dir(project)
            .args(["remote", "get-url", "origin"])
            .output()?;
        if !origin.status.success() || origin.stdout.is_empty() {
            return Err(StrategyPolicyError::Invalid(
                "custom development strategy requires a configured origin remote for CI".into(),
            ));
        }
        Ok(())
    }

    /// HS2-WK6MY7: the one repository-capability eligibility rule every policy writer applies.
    /// A write that adds or changes a custom definition, or selects a custom project default
    /// other than the stored one, needs the actual CI workflow and origin
    /// ([`Self::validate_project_capabilities`]), whether or not the custom is the default.
    /// A write that only removes customs, returns to a built-in, or keeps pre-existing saved
    /// definitions unchanged stays possible, so a rollback or repair works after the checkout
    /// loses its CI workflow or origin.
    pub fn validate_capabilities_since(&self, previous: &Self, project: &Path) -> PolicyResult<()> {
        let changes_custom = self
            .custom
            .iter()
            .any(|(name, definition)| previous.custom.get(name) != Some(definition));
        let activates_custom =
            self.default_custom.is_some() && self.default_custom != previous.default_custom;
        if changes_custom || activates_custom {
            self.validate_project_capabilities(project)
        } else {
            Ok(())
        }
    }

    /// Replace the whole committed policy (REST and generic shared settings writers), applying
    /// [`Self::validate_capabilities_since`] against the policy stored under the same lock.
    pub fn replace(&self, settings: &Settings, project: &Path) -> PolicyResult<DevelopmentReport> {
        Self::write_shared(settings, |map| {
            let previous = Self::from_shared_map(map)?;
            self.validate_capabilities_since(&previous, project)?;
            Ok(self.clone())
        })
    }

    /// [`Self::update`] for a named writer, applying [`Self::validate_capabilities_since`]
    /// against the policy stored under the same lock.
    pub fn update_checked(
        settings: &Settings,
        project: &Path,
        edit: impl FnOnce(&mut Self) -> PolicyResult<()>,
    ) -> PolicyResult<DevelopmentReport> {
        Self::write_shared(settings, |map| {
            let previous = Self::from_shared_map(map)?;
            let mut policy = previous.clone();
            edit(&mut policy)?;
            policy.validate_capabilities_since(&previous, project)?;
            Ok(policy)
        })
    }

    /// An unset project retains its existing integration policy and risk-tier gate. A value is
    /// shared with all linked clients; machine-local settings never select policy.
    pub fn read(settings: &Settings) -> PolicyResult<Self> {
        let map = settings.map(Scope::Shared)?;
        let policy = Self::from_shared_map(&map)?;
        if policy.configured {
            policy.validate_against(&StrategyPolicy::from_shared_map(&map)?)?;
        }
        Ok(policy)
    }

    /// Observe the development selection and integration rules from one committed file.
    pub fn read_pair(settings: &Settings) -> PolicyResult<(Self, StrategyPolicy)> {
        let map = settings.map(Scope::Shared)?;
        let policy = Self::from_shared_map(&map)?;
        let integration = StrategyPolicy::from_shared_map(&map)?;
        policy.validate_against(&integration)?;
        Ok((policy, integration))
    }

    pub(super) fn from_shared_map(map: &Map<String, Value>) -> PolicyResult<Self> {
        let Some(value) = map.get(DEVELOPMENT_POLICY_SETTING) else {
            return Ok(Self::default());
        };
        let mut policy =
            Self::deserialize(value).map_err(|error| StrategyPolicyError::InvalidSetting {
                key: DEVELOPMENT_POLICY_SETTING,
                error,
            })?;
        policy.configured = true;
        Ok(policy)
    }

    pub fn write(&self, settings: &Settings) -> PolicyResult<()> {
        Self::write_shared(settings, |_| Ok(self.clone())).map(|_| ())
    }

    /// Apply a headless edit and report the policy committed under the shared lock.
    pub fn update(
        settings: &Settings,
        edit: impl FnOnce(&mut Self) -> PolicyResult<()>,
    ) -> PolicyResult<DevelopmentReport> {
        Self::write_shared(settings, |map| {
            let mut policy = Self::from_shared_map(map)?;
            edit(&mut policy)?;
            Ok(policy)
        })
    }

    fn write_shared(
        settings: &Settings,
        select: impl FnOnce(&Map<String, Value>) -> PolicyResult<Self>,
    ) -> PolicyResult<DevelopmentReport> {
        settings.update_shared_value(DEVELOPMENT_POLICY_SETTING, |map| {
            let mut policy = select(map)?;
            let integration = StrategyPolicy::from_shared_map(map)?;
            policy.configured = true;
            policy.validate_against(&integration)?;
            Ok((serde_json::to_value(&policy)?, policy.report(&integration)?))
        })
    }
}
