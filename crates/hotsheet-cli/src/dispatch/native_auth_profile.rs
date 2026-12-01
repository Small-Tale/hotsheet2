use std::path::PathBuf;

use anyhow::Result;
use hotsheet_plugins::native_auth_profile::{effective_defaults, parse_provider};
use hotsheet_ticketing::machine_home::hotsheet_home;
use hotsheet_ticketing::provider_auth_profiles::{NativeAuthProfileRegistry, NativeAuthProvider};

#[derive(clap::Subcommand)]
pub(crate) enum NativeAuthProfileCmd {
    /// Associate an existing profile directory with a local alias.
    Register {
        #[arg(value_parser = parse_provider)]
        provider: NativeAuthProvider,
        alias: String,
        directory: PathBuf,
    },
    /// List alias bindings and whether their directories are available.
    List,
    /// Remove a local alias binding.
    Unbind {
        #[arg(value_parser = parse_provider)]
        provider: NativeAuthProvider,
        alias: String,
    },
}

pub(crate) fn run(cmd: NativeAuthProfileCmd) -> Result<()> {
    let registry = NativeAuthProfileRegistry::new(&hotsheet_home(), effective_defaults());
    let output = match cmd {
        NativeAuthProfileCmd::Register {
            provider,
            alias,
            directory,
        } => serde_json::to_value(registry.register(provider, &alias, &directory)?)?,
        NativeAuthProfileCmd::List => serde_json::to_value(registry.list()?)?,
        NativeAuthProfileCmd::Unbind { provider, alias } => {
            let removed = registry.unbind(provider, &alias)?;
            serde_json::json!({ "provider": provider, "alias": alias, "removed": removed })
        }
    };
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}
