use super::super::{open_terminal, open_terminal_impl};
use super::*;
use axum::{Extension, Json, extract::State};
use hotsheet_ticketing::{FsStore, StoreMetadata};

#[tokio::test]
async fn hs2_62m866_profile_launch_is_explicit_and_fenced_before_pty_spawn() {
    let directory = tempfile::tempdir().unwrap();
    let store = FsStore::init(directory.path().join("tickets"), &StoreMetadata::new("HS")).unwrap();
    let state = AppState::new(store, "synthetic-secret".into())
        .unwrap()
        .with_machine_home(directory.path().join("machine"));
    let first = directory.path().join("first");
    let second = directory.path().join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    let registry = state.native_auth_profile_registry();
    registry
        .register(NativeAuthProvider::Claude, "team", &first)
        .unwrap();
    registry
        .register(NativeAuthProvider::Codex, "team", &second)
        .unwrap();
    let claude = hotsheet_plugins::find_in("claude", &[]).unwrap();
    let codex = hotsheet_plugins::find_in("codex", &[]).unwrap();
    let verify = |_: &FsPath, profile: &FsPath| {
        profile == hotsheet_sync::paths::canonicalize(&first).unwrap()
    };
    let env = native_profile_env(
        &state,
        &claude,
        "team",
        FsPath::new("synthetic-program"),
        verify,
    )
    .unwrap();
    let fields: std::collections::BTreeMap<_, _> = env.iter().cloned().collect();
    assert_eq!(
        fields["CLAUDE_CONFIG_DIR"],
        hotsheet_sync::paths::canonicalize(&first)
            .unwrap()
            .to_str()
            .unwrap()
    );
    assert_eq!(fields[PROFILE_ALIAS_ENV], "team");
    assert!(!fields[PROFILE_TOKEN_ENV].is_empty());
    let codex_env = native_profile_env(
        &state,
        &codex,
        "team",
        FsPath::new("synthetic-program"),
        |_, _| panic!("Codex launch does not execute Claude's probe"),
    )
    .unwrap();
    assert_eq!(
        codex_env[0],
        (
            "CODEX_HOME".into(),
            hotsheet_sync::paths::canonicalize(&second)
                .unwrap()
                .to_str()
                .unwrap()
                .into()
        )
    );
    assert!(
        native_profile_env(
            &state,
            &claude,
            "missing",
            FsPath::new("synthetic-program"),
            |_, _| panic!("unbound alias must not probe")
        )
        .is_err()
    );
    assert!(
        native_profile_env(
            &state,
            &claude,
            "team",
            FsPath::new("synthetic-program"),
            |_, _| false
        )
        .is_err()
    );
    let req: OpenTerminalReq = serde_json::from_value(
        serde_json::json!({"connect":"claude", "native_auth_profile":"team"}),
    )
    .unwrap();
    assert!(revalidate_native_profile(&state, &req, &env).is_ok());
    let mut changed_env = env.clone();
    changed_env.push(("CLAUDE_CONFIG_DIR".into(), second.to_str().unwrap().into()));
    assert!(revalidate_native_profile(&state, &req, &changed_env).is_err());
    registry
        .register(NativeAuthProvider::Claude, "team", &second)
        .unwrap();
    assert!(revalidate_native_profile(&state, &req, &env).is_err());
    // A remote certificate cannot select a machine-local credential profile.
    assert!(
        open_terminal(
            State(state.clone()),
            Extension(crate::routes::auth::Caller::Certificate),
            Json(req)
        )
        .await
        .is_err()
    );
    let ambiguous: OpenTerminalReq = serde_json::from_value(
        serde_json::json!({"connect":"default", "native_auth_profile":"team"}),
    )
    .unwrap();
    assert!(
        open_terminal_impl(State(state), Json(ambiguous))
            .await
            .is_err()
    );
}
