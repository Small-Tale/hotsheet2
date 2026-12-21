//! Immutable native profile provenance from an explicitly prepared PTY launch.
//! Retained by the PTY owner so reconnecting a machine server cannot relabel a session.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const PROFILE_ALIAS_ENV: &str = "HOTSHEET_NATIVE_PROFILE_ALIAS";
pub const PROFILE_GENERATION_ENV: &str = "HOTSHEET_NATIVE_PROFILE_GENERATION";
pub const PROFILE_TOKEN_ENV: &str = "HOTSHEET_NATIVE_PROFILE_TOKEN";
pub const PROFILE_DIRECTORY_ENV: &str = "HOTSHEET_NATIVE_PROFILE_DIRECTORY";
pub const PROFILE_TOKEN_HEADER: &str = "x-hotsheet-native-profile-token";

/// The local alias and generation chosen by the trusted launcher. The raw proof token
/// is passed only to the child; the PTY owner retains its digest. This object is internal
/// to the terminal owner and its protected broker protocol, never the client HTTP wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeProfileLaunch {
    pub alias: String,
    pub generation: String,
    proof_digest: [u8; 32],
}

impl NativeProfileLaunch {
    pub(crate) fn from_env(env: &[(String, String)]) -> Option<Self> {
        let value = |name: &str| {
            env.iter()
                .rev()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
                .filter(|value| !value.is_empty())
        };
        Some(Self {
            alias: value(PROFILE_ALIAS_ENV)?.to_owned(),
            generation: value(PROFILE_GENERATION_ENV)?.to_owned(),
            proof_digest: Sha256::digest(value(PROFILE_TOKEN_ENV)?.as_bytes()).into(),
        })
    }

    pub fn matches(&self, token: &str) -> bool {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        self.proof_digest == digest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_62m866_native_profile_launch_records_only_explicit_proof_digest() {
        let env = vec![
            (PROFILE_ALIAS_ENV.into(), "work".into()),
            (PROFILE_GENERATION_ENV.into(), "generation".into()),
            (PROFILE_TOKEN_ENV.into(), "synthetic-token".into()),
        ];
        assert!(NativeProfileLaunch::from_env(&env[..2]).is_none());
        let proof = NativeProfileLaunch::from_env(&env).unwrap();
        assert_eq!(proof.alias, "work");
        assert!(proof.matches("synthetic-token"));
        assert!(!proof.matches("other-token"));
        assert!(
            !serde_json::to_string(&proof)
                .unwrap()
                .contains("synthetic-token")
        );
    }
}
