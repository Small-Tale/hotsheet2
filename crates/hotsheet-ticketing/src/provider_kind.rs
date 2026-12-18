//! Typed ticket-provider identity (HS2-ADTBCY).
//!
//! Connection records, checkout links and descriptors keep the provider as the plain string
//! they have always stored and sent (`"git"`, `"github"`, `"gitlab"`, `"jira"`, or a plugin
//! source's own id). Code must not compare that string to literals: a typo compiles and a
//! new provider means hunting through every crate. It asks for a [`ProviderKind`] or a
//! capability on [`ProviderIdentity`] instead. This module is the only production place
//! that spells the built-in provider names; `tests/provider_kind_policy.rs` enforces that.

use crate::accounts::Account;
use crate::checkouts::TicketSource;
use crate::provider::{ProviderConnection, ProviderDescriptor};

/// The built-in ticket providers, parsed from a stored provider string. Anything else (a
/// runtime-plugin source) is [`ProviderKind::Other`] and gets only generic behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    /// Hot Sheet's own Markdown/Git ticket store.
    Git,
    GitHub,
    GitLab,
    Jira,
    /// A provider Hot Sheet core has no built-in knowledge of.
    Other,
}

impl ProviderKind {
    /// The stored string for a built-in kind. [`ProviderKind::Other`] has no single
    /// spelling and returns `None`.
    pub const fn name(self) -> Option<&'static str> {
        match self {
            Self::Git => Some("git"),
            Self::GitHub => Some("github"),
            Self::GitLab => Some("gitlab"),
            Self::Jira => Some("jira"),
            Self::Other => None,
        }
    }

    /// The stored string for a built-in kind; panics for [`ProviderKind::Other`], which
    /// has no spelling. Use it to build a record of a known kind.
    pub const fn as_str(self) -> &'static str {
        match self.name() {
            Some(name) => name,
            None => panic!("ProviderKind::Other has no provider name"),
        }
    }

    /// The short product name shown for a built-in kind.
    pub const fn label(self) -> Option<&'static str> {
        match self {
            Self::Git => Some("Git"),
            Self::GitHub => Some("GitHub"),
            Self::GitLab => Some("GitLab"),
            Self::Jira => Some("Jira"),
            Self::Other => None,
        }
    }

    /// Exact, case-sensitive parse of a stored provider string, as every earlier `==`
    /// comparison was.
    pub fn from_name(name: &str) -> Self {
        match name {
            "git" => Self::Git,
            "github" => Self::GitHub,
            "gitlab" => Self::GitLab,
            "jira" => Self::Jira,
            _ => Self::Other,
        }
    }

    /// Hot Sheet's own ticket store: local files with claims, leases, and full note and
    /// attachment support. Every other kind is an external provider reached through a
    /// connection.
    pub const fn is_native_store(self) -> bool {
        matches!(self, Self::Git)
    }

    /// The connection setting naming the provider endpoint a reused sign-in needs:
    /// `api_base` for GitHub and GitLab, the Jira site `base_url`.
    pub const fn api_base_setting_key(self) -> Option<&'static str> {
        match self {
            Self::GitHub | Self::GitLab => Some("api_base"),
            Self::Jira => Some("base_url"),
            Self::Git | Self::Other => None,
        }
    }

    /// The public host a connection without an endpoint setting signs in to.
    pub const fn default_host(self) -> Option<&'static str> {
        match self {
            Self::GitHub => Some("github.com"),
            Self::GitLab => Some("gitlab.com"),
            Self::Git | Self::Jira | Self::Other => None,
        }
    }
}

impl std::str::FromStr for ProviderKind {
    type Err = std::convert::Infallible;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_name(name))
    }
}

/// Anything that records which provider it belongs to. Ask it for its kind or a capability
/// instead of comparing its provider string.
pub trait ProviderIdentity {
    /// The stored provider string, unchanged.
    fn provider_name(&self) -> &str;

    fn provider_kind(&self) -> ProviderKind {
        ProviderKind::from_name(self.provider_name())
    }

    /// See [`ProviderKind::is_native_store`].
    fn is_native_store(&self) -> bool {
        self.provider_kind().is_native_store()
    }

    /// A provider reached through a connection (GitHub, GitLab, Jira, or a plugin source),
    /// as opposed to Hot Sheet's own store.
    fn is_external_provider(&self) -> bool {
        !self.is_native_store()
    }

    fn is_provider(&self, kind: ProviderKind) -> bool {
        self.provider_kind() == kind
    }
}

impl ProviderIdentity for str {
    fn provider_name(&self) -> &str {
        self
    }
}

impl ProviderIdentity for String {
    fn provider_name(&self) -> &str {
        self
    }
}

macro_rules! provider_identity_field {
    ($($ty:ty),* $(,)?) => {$(
        impl ProviderIdentity for $ty {
            fn provider_name(&self) -> &str {
                &self.provider
            }
        }
    )*};
}

provider_identity_field!(
    TicketSource,
    ProviderConnection,
    ProviderDescriptor,
    Account
);

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [ProviderKind; 4] = [
        ProviderKind::Git,
        ProviderKind::GitHub,
        ProviderKind::GitLab,
        ProviderKind::Jira,
    ];

    #[test]
    fn hs2_adtbcy_built_in_kinds_round_trip_their_stored_names() {
        for kind in KINDS {
            assert_eq!(ProviderKind::from_name(kind.as_str()), kind);
            assert_eq!(kind.name(), Some(kind.as_str()));
        }
        assert_eq!(ProviderKind::Other.name(), None);
    }

    #[test]
    fn hs2_adtbcy_unknown_and_differently_cased_names_are_other() {
        for name in ["", "GitHub", "GIT", "linear", "plugin:tickets", " git"] {
            let kind = ProviderKind::from_name(name);
            assert_eq!(kind, ProviderKind::Other, "{name:?}");
            assert!(!kind.is_native_store());
            assert!(name.is_external_provider());
            assert_eq!(kind.api_base_setting_key(), None);
            assert_eq!(kind.default_host(), None);
        }
    }

    #[test]
    fn hs2_adtbcy_capabilities_match_the_former_literal_branches() {
        assert!(ProviderKind::Git.is_native_store());
        assert!(KINDS[1..].iter().all(|kind| !kind.is_native_store()));
        assert_eq!(ProviderKind::Jira.api_base_setting_key(), Some("base_url"));
        assert_eq!(
            ProviderKind::GitHub.api_base_setting_key(),
            Some("api_base")
        );
        assert_eq!(
            ProviderKind::GitLab.api_base_setting_key(),
            Some("api_base")
        );
        assert_eq!(ProviderKind::Git.api_base_setting_key(), None);
        assert_eq!(ProviderKind::GitHub.default_host(), Some("github.com"));
        assert_eq!(ProviderKind::GitLab.default_host(), Some("gitlab.com"));
        assert_eq!(ProviderKind::Jira.default_host(), None);
    }

    #[test]
    fn hs2_adtbcy_native_store_capability_defaults_false_for_older_descriptors() {
        use crate::provider::ProviderCapabilities;
        assert!(ProviderCapabilities::git().native_store);
        assert!(!ProviderCapabilities::default().native_store);
        let mut older = serde_json::to_value(ProviderCapabilities::git()).unwrap();
        older.as_object_mut().unwrap().remove("native_store");
        let parsed: ProviderCapabilities = serde_json::from_value(older).unwrap();
        assert!(!parsed.native_store);
    }

    #[test]
    fn hs2_adtbcy_records_report_their_kind() {
        let source = TicketSource {
            connection_id: "c1".into(),
            provider: "jira".into(),
            locator: "PROJ".into(),
        };
        assert_eq!(source.provider_kind(), ProviderKind::Jira);
        assert!(source.is_external_provider());
        assert!(source.is_provider(ProviderKind::Jira));
        let git = TicketSource::git("/nonexistent/hs2-adtbcy");
        assert!(git.is_native_store());
        assert_eq!("github".parse::<ProviderKind>(), Ok(ProviderKind::GitHub));
    }
}
