//! User-initiated provider billing. Billing reads and generic key commands
//! cannot use each other's credential namespaces.

use std::io::IsTerminal;

use anyhow::{Result, anyhow};
use clap::Args as ClapArgs;
use hotsheet_aitools::openai_billing::{self, BillingQuery};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::{OsKeychain, SecretStore};

use super::providers::read_key_secret;

#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Local reference registered with key set-openai-admin. Supply a reference, never a key.
    #[arg(long)]
    openai_admin_key_ref: String,
    /// Opaque local label for this account and its selected scope.
    #[arg(long)]
    binding: String,
    /// Inclusive UTC Unix timestamp in seconds for usage and costs.
    #[arg(long)]
    start_time: u64,
    /// Exclusive UTC Unix timestamp in seconds, no more than 31 days after the start.
    #[arg(long)]
    end_time: u64,
    /// Restrict the read to this OpenAI project. Omit for organization totals.
    #[arg(long)]
    project_id: Option<String>,
}

pub(super) fn run(args: Args) -> Result<()> {
    let query = BillingQuery::new(
        args.binding,
        args.project_id,
        args.start_time,
        args.end_time,
    )?;
    let billing = with_admin_key(&OsKeychain, &args.openai_admin_key_ref, |key| {
        openai_billing::collect(&query, key)
    })?;
    println!("{}", serde_json::to_string_pretty(&billing)?);
    Ok(())
}

pub(super) fn store_admin_key(reference: &str) -> Result<()> {
    let account = admin_key_account(reference)?;
    let stdin = std::io::stdin();
    let key = read_key_secret(
        "OpenAI Admin billing",
        stdin.is_terminal(),
        stdin.lock(),
        |prompt| rpassword::prompt_password(prompt).map_err(Into::into),
    )?;
    OsKeychain
        .set(&account, &key)
        .map_err(|_| anyhow!("could not store the OpenAI Admin billing credential"))?;
    println!("Stored encrypted OpenAI Admin billing credential");
    Ok(())
}

pub(super) fn delete_admin_key(reference: &str) -> Result<()> {
    let account = admin_key_account(reference)?;
    let removed = OsKeychain
        .delete(&account)
        .map_err(|_| anyhow!("could not remove the OpenAI Admin billing credential"))?;
    if removed {
        println!("Removed OpenAI Admin billing credential");
    } else {
        println!("No OpenAI Admin billing credential was registered");
    }
    Ok(())
}

fn admin_key_account(reference: &str) -> Result<String> {
    if reference.is_empty()
        || reference.len() > 64
        || !reference
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(anyhow!("invalid OpenAI Admin billing credential reference"));
    }
    // The generic key registry disallows colons in aliases. No environment lookup is used.
    Ok(format!("openai-admin-billing:v1:{reference}"))
}

fn with_admin_key<T>(
    store: &impl SecretStore,
    reference: &str,
    collect: impl FnOnce(&SecretString) -> T,
) -> Result<T> {
    let account = admin_key_account(reference)?;
    let credential = store.get(&account).ok().flatten().ok_or_else(|| {
        anyhow!("could not resolve the registered OpenAI Admin billing credential")
    })?;
    Ok(collect(&SecretString::from(credential)))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use hotsheet_ticketing::SecretError;

    use super::{Args, SecretStore, admin_key_account, with_admin_key};
    use crate::{Cmd, dispatch::Group};

    #[test]
    fn hs2_gbrc9j_explicit_cli_does_not_depend_on_a_store_or_refresh_worklists() {
        let command = Cmd::ProviderBilling(Args {
            openai_admin_key_ref: "synthetic-admin-reference".to_owned(),
            binding: "billing-east".to_owned(),
            start_time: 100,
            end_time: 200,
            project_id: None,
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
        assert!(with_admin_key(&store, reference, |_| panic!("unexpected transport")).is_err());
        assert!(
            with_admin_key(&store, "openai-workload:v1:billing-east", |_| {
                panic!("unexpected transport")
            })
            .is_err()
        );

        let account = admin_key_account(reference).unwrap();
        store.set(&account, "synthetic-admin-key").unwrap();
        with_admin_key(&store, reference, |key| {
            assert!(key.expose() == "synthetic-admin-key");
        })
        .unwrap();
        assert!(store.delete(&account).unwrap());
        assert!(with_admin_key(&store, reference, |_| panic!("unexpected transport")).is_err());
    }
}
