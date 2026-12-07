//! User-initiated provider billing. Billing reads and generic key commands
//! cannot use each other's credential namespaces.

use std::io::IsTerminal;

use anyhow::{Result, anyhow};
use clap::Args as ClapArgs;
use hotsheet_aitools::{anthropic_billing, openai_billing};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::{OsKeychain, SecretStore};

use super::providers::read_key_secret;

#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Local reference registered with key set-openai-admin. Supply a reference, never a key.
    #[arg(
        long,
        required_unless_present = "anthropic_admin_key_ref",
        conflicts_with_all = ["anthropic_admin_key_ref", "workspace_id"]
    )]
    openai_admin_key_ref: Option<String>,
    /// Local reference registered with key set-anthropic-admin (HS2-1JGQBW). Supply a
    /// reference, never a key.
    #[arg(long, conflicts_with = "project_id")]
    anthropic_admin_key_ref: Option<String>,
    /// Opaque local label for this account and its selected scope.
    #[arg(long)]
    binding: String,
    /// Inclusive UTC Unix timestamp in seconds for usage and costs. Anthropic reads use
    /// whole UTC days.
    #[arg(long)]
    start_time: u64,
    /// Exclusive UTC Unix timestamp in seconds, no more than 31 days after the start.
    #[arg(long)]
    end_time: u64,
    /// Restrict the OpenAI read to this project. Omit for organization totals.
    #[arg(long, requires = "openai_admin_key_ref")]
    project_id: Option<String>,
    /// Restrict the Anthropic read to this Claude Console workspace. Omit for
    /// organization totals.
    #[arg(long, requires = "anthropic_admin_key_ref")]
    workspace_id: Option<String>,
}

/// Each provider's Admin billing credential lives in its own versioned namespace.
#[derive(Clone, Copy)]
pub(super) enum AdminProvider {
    OpenAi,
    Anthropic,
}

impl AdminProvider {
    fn label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI Admin billing",
            Self::Anthropic => "Anthropic Admin billing",
        }
    }

    fn namespace(self) -> &'static str {
        match self {
            Self::OpenAi => "openai-admin-billing:v1",
            Self::Anthropic => "anthropic-admin-billing:v1",
        }
    }
}

pub(super) fn run(args: Args) -> Result<()> {
    let output = if let Some(reference) = &args.anthropic_admin_key_ref {
        let query = anthropic_billing::BillingQuery::new(
            args.binding,
            args.workspace_id,
            args.start_time,
            args.end_time,
            anthropic_billing::now_seconds(),
        )?;
        let billing = with_admin_key(&OsKeychain, AdminProvider::Anthropic, reference, |key| {
            anthropic_billing::collect(&query, key)
        })?;
        serde_json::to_string_pretty(&billing)?
    } else {
        let reference = args
            .openai_admin_key_ref
            .ok_or_else(|| anyhow!("select an Admin billing credential reference"))?;
        let query = openai_billing::BillingQuery::new(
            args.binding,
            args.project_id,
            args.start_time,
            args.end_time,
        )?;
        let billing = with_admin_key(&OsKeychain, AdminProvider::OpenAi, &reference, |key| {
            openai_billing::collect(&query, key)
        })?;
        serde_json::to_string_pretty(&billing)?
    };
    println!("{output}");
    Ok(())
}

pub(super) fn store_admin_key(provider: AdminProvider, reference: &str) -> Result<()> {
    let account = admin_key_account(provider, reference)?;
    let label = provider.label();
    let stdin = std::io::stdin();
    let key = read_key_secret(label, stdin.is_terminal(), stdin.lock(), |prompt| {
        rpassword::prompt_password(prompt).map_err(Into::into)
    })?;
    OsKeychain
        .set(&account, &key)
        .map_err(|_| anyhow!("could not store the {label} credential"))?;
    println!("Stored encrypted {label} credential");
    Ok(())
}

pub(super) fn delete_admin_key(provider: AdminProvider, reference: &str) -> Result<()> {
    let account = admin_key_account(provider, reference)?;
    let label = provider.label();
    let removed = OsKeychain
        .delete(&account)
        .map_err(|_| anyhow!("could not remove the {label} credential"))?;
    if removed {
        println!("Removed {label} credential");
    } else {
        println!("No {label} credential was registered");
    }
    Ok(())
}

fn admin_key_account(provider: AdminProvider, reference: &str) -> Result<String> {
    if reference.is_empty()
        || reference.len() > 64
        || !reference
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(anyhow!("invalid {} credential reference", provider.label()));
    }
    // The generic key registry disallows colons in aliases. No environment lookup is used.
    Ok(format!("{}:{reference}", provider.namespace()))
}

fn with_admin_key<T>(
    store: &impl SecretStore,
    provider: AdminProvider,
    reference: &str,
    collect: impl FnOnce(&SecretString) -> T,
) -> Result<T> {
    let account = admin_key_account(provider, reference)?;
    let credential = store.get(&account).ok().flatten().ok_or_else(|| {
        anyhow!(
            "could not resolve the registered {} credential",
            provider.label()
        )
    })?;
    Ok(collect(&SecretString::from(credential)))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use hotsheet_ticketing::SecretError;

    use super::{AdminProvider, Args, SecretStore, admin_key_account, with_admin_key};
    use crate::{Cmd, dispatch::Group};

    #[test]
    fn hs2_gbrc9j_explicit_cli_does_not_depend_on_a_store_or_refresh_worklists() {
        let command = Cmd::ProviderBilling(Args {
            openai_admin_key_ref: Some("synthetic-admin-reference".to_owned()),
            anthropic_admin_key_ref: None,
            binding: "billing-east".to_owned(),
            start_time: 100,
            end_time: 200,
            project_id: None,
            workspace_id: None,
        });
        assert_eq!(command.group(), Group::Server);
        assert!(!command.resolves_store_path());
        assert!(!command.refreshes_worklists());
    }

    #[derive(Default)]
    struct SyntheticStore(RefCell<BTreeMap<String, String>>);

    impl SecretStore for SyntheticStore {
        fn set(&self, account: &str, key: &str) -> Result<(), SecretError> {
            self.0.borrow_mut().insert(account.into(), key.into());
            Ok(())
        }

        fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
            Ok(self.0.borrow().get(account).cloned())
        }

        fn delete(&self, account: &str) -> Result<bool, SecretError> {
            Ok(self.0.borrow_mut().remove(account).is_some())
        }
    }

    #[test]
    fn hs2_gbrc9j_generic_and_other_provider_credentials_never_reach_transport() {
        let store = SyntheticStore::default();
        let reference = "billing-east";
        store.set(reference, "synthetic-github-key").unwrap();
        store
            .set("openai-workload:v1:billing-east", "synthetic-workload-key")
            .unwrap();
        assert!(
            with_admin_key(&store, AdminProvider::OpenAi, reference, |_| panic!(
                "unexpected transport"
            ))
            .is_err()
        );
        assert!(
            with_admin_key(
                &store,
                AdminProvider::OpenAi,
                "openai-workload:v1:billing-east",
                |_| { panic!("unexpected transport") }
            )
            .is_err()
        );

        let account = admin_key_account(AdminProvider::OpenAi, reference).unwrap();
        store.set(&account, "synthetic-admin-key").unwrap();
        with_admin_key(&store, AdminProvider::OpenAi, reference, |key| {
            assert!(key.expose() == "synthetic-admin-key");
        })
        .unwrap();
        assert!(store.delete(&account).unwrap());
        assert!(
            with_admin_key(&store, AdminProvider::OpenAi, reference, |_| panic!(
                "unexpected transport"
            ))
            .is_err()
        );
    }

    #[test]
    fn hs2_1jgqbw_anthropic_and_openai_admin_credentials_never_cross_namespaces() {
        let store = SyntheticStore::default();
        let reference = "billing-east";
        let openai = admin_key_account(AdminProvider::OpenAi, reference).unwrap();
        let anthropic = admin_key_account(AdminProvider::Anthropic, reference).unwrap();
        assert_eq!(anthropic, "anthropic-admin-billing:v1:billing-east");
        store.set(reference, "synthetic-generic-key").unwrap();
        store.set(&openai, "synthetic-openai-admin-key").unwrap();
        assert!(
            with_admin_key(&store, AdminProvider::Anthropic, reference, |_| {
                panic!("unexpected transport")
            })
            .is_err()
        );
        store
            .set(&anthropic, "synthetic-anthropic-admin-key")
            .unwrap();
        with_admin_key(&store, AdminProvider::Anthropic, reference, |key| {
            assert!(key.expose() == "synthetic-anthropic-admin-key");
        })
        .unwrap();
        with_admin_key(&store, AdminProvider::OpenAi, reference, |key| {
            assert!(key.expose() == "synthetic-openai-admin-key");
        })
        .unwrap();
        assert!(admin_key_account(AdminProvider::Anthropic, "a:b").is_err());
    }
}
