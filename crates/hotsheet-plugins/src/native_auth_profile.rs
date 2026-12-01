//! Built-in providers of machine-local native profile directories (HS2-6HQ3TJ).

use std::path::PathBuf;

use hotsheet_sync::env_path::{default_codex_home, env_path};
use hotsheet_ticketing::provider_auth_profiles::{
    NativeAuthDefaults, NativeAuthProvider, ProfileRegistryError,
};

use crate::builtin_plugins;

/// Resolve the exact CLI tool id among bundled native profile capabilities.
pub fn parse_provider(tool_id: &str) -> Result<NativeAuthProvider, ProfileRegistryError> {
    builtin_declarations()
        .find_map(|(id, provider)| (id == tool_id).then_some(provider))
        .ok_or(ProfileRegistryError::UnsupportedProvider)
}

/// Resolve the same ambient directories the provider integrations use.
pub fn effective_defaults() -> NativeAuthDefaults {
    builtin_declarations()
        .filter_map(|(_, provider)| default_directory(provider).map(|path| (provider, path)))
        .collect()
}

fn builtin_declarations() -> impl Iterator<Item = (String, NativeAuthProvider)> {
    builtin_plugins().into_iter().filter_map(|plugin| {
        let provider = plugin.manifest.native_auth_profile?;
        Some((plugin.manifest.id, provider))
    })
}

fn default_directory(provider: NativeAuthProvider) -> Option<PathBuf> {
    match provider {
        NativeAuthProvider::Codex => Some(default_codex_home()),
        NativeAuthProvider::Claude => env_path("CLAUDE_CONFIG_DIR").or_else(|| {
            let home = if cfg!(windows) {
                env_path("USERPROFILE").or_else(|| env_path("HOME"))
            } else {
                env_path("HOME")
            };
            home.map(|path| path.join(".claude"))
        }),
    }
}
