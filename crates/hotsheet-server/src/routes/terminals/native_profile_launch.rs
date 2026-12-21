//! Prepare and verify an explicit native profile against the machine registry before spawning a PTY.

use super::OpenTerminalReq;
use crate::{AppState, api_error::ApiError};
use axum::http::StatusCode;
use hotsheet_terminals::native_profile::{
    PROFILE_ALIAS_ENV, PROFILE_DIRECTORY_ENV, PROFILE_GENERATION_ENV, PROFILE_TOKEN_ENV,
};
use hotsheet_ticketing::provider_auth_profiles::NativeAuthProvider;
use std::path::Path as FsPath;

/// Resolve the registry, never the orchestration account label. The explicit provider
/// environment is part of the actual terminal launch. For passive Claude observations
/// also retain an immutable per-launch proof in the PTY owner.
pub(super) fn native_profile_env(
    state: &AppState,
    plugin: &hotsheet_plugins::Plugin,
    alias: &str,
    program: &FsPath,
    verify_claude: impl Fn(&FsPath, &FsPath) -> bool,
) -> Result<Vec<(String, String)>, ApiError> {
    let provider = hotsheet_plugins::native_auth_profile::parse_provider(plugin.id())
        .ok()
        .filter(|provider| plugin.manifest.native_auth_profile == Some(*provider))
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "this tool does not support native authentication profiles",
            )
        })?;
    let registry = state.native_auth_profile_registry();
    let profile = registry
        .resolve(provider, alias)
        .ok()
        .flatten()
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "native authentication profile is unavailable",
            )
        })?;
    let directory = profile.directory.to_str().ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "native profile directory cannot be passed to the tool",
        )
    })?;
    match provider {
        NativeAuthProvider::Codex => Ok(vec![
            ("CODEX_HOME".into(), directory.into()),
            (PROFILE_DIRECTORY_ENV.into(), directory.into()),
            (PROFILE_ALIAS_ENV.into(), alias.into()),
            (
                PROFILE_GENERATION_ENV.into(),
                profile.generation.to_string(),
            ),
        ]),
        NativeAuthProvider::Claude => {
            if !verify_claude(program, &profile.directory)
                || registry.resolve(provider, alias).ok().flatten().as_ref() != Some(&profile)
            {
                return Err(ApiError::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Claude could not verify the bound native profile directory",
                ));
            }
            let mut bytes = [0_u8; 32];
            getrandom::fill(&mut bytes).map_err(|_| {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "generating native profile launch proof failed",
                )
            })?;
            use base64::Engine;
            let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
            Ok(vec![
                ("CLAUDE_CONFIG_DIR".into(), directory.into()),
                (PROFILE_DIRECTORY_ENV.into(), directory.into()),
                (PROFILE_ALIAS_ENV.into(), alias.into()),
                (
                    PROFILE_GENERATION_ENV.into(),
                    profile.generation.to_string(),
                ),
                (PROFILE_TOKEN_ENV.into(), token),
            ])
        }
    }
}

pub(super) fn revalidate_native_profile(
    state: &AppState,
    req: &OpenTerminalReq,
    env: &[(String, String)],
) -> Result<(), ApiError> {
    let Some(alias) = &req.native_auth_profile else {
        return Ok(());
    };
    let provider = req
        .connect
        .as_deref()
        .and_then(|tool| hotsheet_plugins::native_auth_profile::parse_provider(tool).ok())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "native authentication profile is unavailable",
            )
        })?;
    let registry = state.native_auth_profile_registry();
    let value = |name: &str| {
        env.iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let provider_env = match provider {
        NativeAuthProvider::Codex => "CODEX_HOME",
        NativeAuthProvider::Claude => "CLAUDE_CONFIG_DIR",
    };
    let current = registry.resolve(provider, alias).ok().flatten();
    if current.as_ref().is_some_and(|profile| {
        let expected_dir = profile.directory.to_str();
        expected_dir.is_some()
            && value(PROFILE_ALIAS_ENV) == Some(alias.as_str())
            && value(PROFILE_GENERATION_ENV) == Some(profile.generation.to_string().as_str())
            && value(PROFILE_DIRECTORY_ENV) == expected_dir
            && value(provider_env) == expected_dir
    }) {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::CONFLICT,
            "native authentication profile changed during terminal preparation",
        ))
    }
}

#[cfg(test)]
#[path = "native_profile_launch_tests.rs"]
mod tests;
