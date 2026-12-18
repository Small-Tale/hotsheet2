//! HS2-VXGJTD: the configuration workflow the CLI and the server share. Every home and
//! project is a temporary directory and every secret store is in memory.

use std::collections::BTreeMap;
use std::sync::Mutex;

use hotsheet_ticketing::secrets::SecretError;

use super::*;

#[derive(Default)]
struct Memory(Mutex<BTreeMap<String, String>>);

impl SecretStore for Memory {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().insert(account.into(), secret.into());
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        Ok(self.0.lock().unwrap().remove(account).is_some())
    }
}

struct Unavailable;

impl SecretStore for Unavailable {
    fn set(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable("no store".into()))
    }
    fn get(&self, _: &str) -> Result<Option<String>, SecretError> {
        Err(SecretError::Unavailable("no store".into()))
    }
    fn delete(&self, _: &str) -> Result<bool, SecretError> {
        Err(SecretError::Unavailable("no store".into()))
    }
}

fn keyed(id: &str) -> BackendConfiguration {
    let mut configuration = BackendConfiguration::new(id, BackendKind::GitRef).unwrap();
    configuration.credential = Some(BackendConfiguration::default_credential(id));
    configuration
}

fn add(id: &str, kind: &str) -> AddConfiguration {
    AddConfiguration {
        id: id.into(),
        kind: kind.into(),
        ..AddConfiguration::default()
    }
}

#[test]
fn hs2_ewgptz_a_created_configuration_gets_its_key_once() {
    let store = Memory::default();
    let configuration = keyed("shared");
    let (key, steps) = created_key(&store, &configuration, Change::Created, false);
    assert_eq!(key["status"], "ready");
    assert!(steps[0].contains("--export"));
    let first = store.get("resource-claims.shared").unwrap().unwrap();
    // The same add again keeps the key rather than replacing it.
    let (key, _) = created_key(&store, &configuration, Change::Unchanged, false);
    assert_eq!(key["status"], "kept");
    assert_eq!(store.get("resource-claims.shared").unwrap().unwrap(), first);
}

#[test]
fn hs2_ewgptz_no_key_leaves_the_store_empty_and_names_the_import() {
    let store = Memory::default();
    let (key, steps) = created_key(&store, &keyed("shared"), Change::Created, true);
    assert_eq!(key["status"], "skipped");
    assert!(steps[0].contains("--import"));
    assert!(store.get("resource-claims.shared").unwrap().is_none());
}

#[test]
fn hs2_ewgptz_an_unavailable_credential_store_does_not_fail_the_add() {
    let (key, steps) = created_key(&Unavailable, &keyed("shared"), Change::Created, false);
    assert_eq!(key["status"], "unavailable");
    assert!(key["error"].as_str().unwrap().contains("no store"));
    assert!(steps[0].contains("--generate"));
}

#[test]
fn hs2_vxgjtd_add_is_idempotent_and_never_returns_the_key() {
    let home = tempfile::tempdir().unwrap();
    let secrets = Memory::default();
    let admin = BackendAdmin::new(home.path(), None, &secrets);
    let mut request = add("box", "local");
    request.credential = true;
    let first = admin.add(WriteScope::Machine, &request).unwrap();
    assert_eq!(first["change"], "created");
    assert_eq!(first["key"]["status"], "ready");
    assert_eq!(first["configuration"]["credential"], "resource-claims.box");
    let stored = secrets.get("resource-claims.box").unwrap().unwrap();
    assert!(!first.to_string().contains(&stored), "the key never leaves");
    let again = admin.add(WriteScope::Machine, &request).unwrap();
    assert_eq!(again["change"], "unchanged");
    assert_eq!(again["key"]["status"], "kept");
    let report = admin.test("box").unwrap();
    assert_eq!(report.key_present, Some(true));
    assert!(!serde_json::to_string(&report).unwrap().contains(&stored));
    // Generating again keeps it; importing it again is unchanged; a bad key is refused.
    assert_eq!(admin.generate_key("box").unwrap()["change"], "unchanged");
    assert_eq!(
        admin.import_key("box", &stored).unwrap()["change"],
        "unchanged"
    );
    assert_eq!(
        admin.import_key("box", "short").unwrap_err().code,
        "invalid"
    );
}

#[test]
fn hs2_vxgjtd_repeated_settings_and_unknown_kinds_are_refused() {
    let home = tempfile::tempdir().unwrap();
    let secrets = Memory::default();
    let admin = BackendAdmin::new(home.path(), None, &secrets);
    let mut request = add("g", "git-ref");
    request.settings = vec![
        ("remote".into(), "origin".into()),
        ("remote".into(), "other".into()),
    ];
    assert_eq!(
        admin.add(WriteScope::Machine, &request).unwrap_err().code,
        "invalid"
    );
    assert_eq!(
        admin
            .add(WriteScope::Machine, &add("g", "mystery"))
            .unwrap_err()
            .code,
        "invalid"
    );
    // A token typed as a setting is refused before it reaches a file.
    let mut token = add("g", "git-ref");
    token.settings = vec![("token".into(), "s3cret".into())];
    assert_eq!(
        admin.add(WriteScope::Machine, &token).unwrap_err().code,
        "invalid"
    );
    assert!(
        !home.path().join("resource-claims").exists() || {
            let text =
                std::fs::read_to_string(home.path().join("resource-claims/configurations.json"))
                    .unwrap_or_default();
            !text.contains("s3cret")
        }
    );
}

#[test]
fn hs2_vxgjtd_bindings_follow_scope_visibility_and_block_removal() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let secrets = Memory::default();
    let admin = BackendAdmin::new(home.path(), Some(project.path()), &secrets);
    admin
        .add(WriteScope::Project, &add("team", "local"))
        .unwrap();
    admin
        .add(WriteScope::Machine, &add("box", "local"))
        .unwrap();
    // A machine binding cannot name a project-only configuration.
    assert_eq!(
        admin
            .bind_namespace(WriteScope::Machine, "builds", "team")
            .unwrap_err()
            .code,
        "not_found"
    );
    // A project binding may name either scope's configuration.
    assert_eq!(
        admin
            .bind_namespace(WriteScope::Project, "builds", "box")
            .unwrap()["change"],
        "created"
    );
    assert_eq!(
        admin
            .bind_namespace(WriteScope::Project, "builds", "box")
            .unwrap()["change"],
        "unchanged"
    );
    assert_eq!(
        admin
            .bind_namespace(WriteScope::Project, "Bad Name", "box")
            .unwrap_err()
            .code,
        "invalid"
    );
    // The machine configuration is bound only from the project, so the machine scope
    // may remove it; the project's own configuration is bound and refuses removal.
    admin
        .bind_source(
            WriteScope::Project,
            "store:abc",
            &SourceTarget::Backend("team".into()),
        )
        .unwrap();
    assert_eq!(
        admin.remove(WriteScope::Project, "team").unwrap_err().code,
        "in_use"
    );
    let like = admin
        .bind_source(
            WriteScope::Project,
            "conn-2",
            &SourceTarget::Like("store:abc".into()),
        )
        .unwrap();
    assert_eq!(like["configuration"], "team");
    assert_eq!(
        admin
            .bind_source(
                WriteScope::Project,
                "conn-3",
                &SourceTarget::Like("nobody".into())
            )
            .unwrap_err()
            .code,
        "not_found"
    );
    let listed = admin.list().unwrap();
    let scopes = listed["scopes"].as_array().unwrap();
    assert_eq!(scopes.len(), 2);
    assert_eq!(scopes[1]["scope"], "project");
    assert_eq!(scopes[1]["sources"].as_array().unwrap().len(), 2);
    assert_eq!(
        admin.show("team").unwrap()["bindings"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // Unbinding everything frees the configuration; a second unbind is absent.
    for source in ["store:abc", "conn-2"] {
        assert_eq!(
            admin.unbind_source(WriteScope::Project, source).unwrap()["change"],
            "removed"
        );
    }
    assert_eq!(
        admin.unbind_source(WriteScope::Project, "conn-2").unwrap()["change"],
        "absent"
    );
    assert_eq!(
        admin.remove(WriteScope::Project, "team").unwrap()["change"],
        "removed"
    );
    assert_eq!(
        admin
            .unbind_namespace(WriteScope::Project, "builds")
            .unwrap()["change"],
        "removed"
    );
}

#[test]
fn hs2_vxgjtd_the_project_scope_needs_a_project() {
    let home = tempfile::tempdir().unwrap();
    let secrets = Memory::default();
    let admin = BackendAdmin::new(home.path(), None, &secrets);
    let error = admin
        .add(WriteScope::Project, &add("box", "local"))
        .unwrap_err();
    assert_eq!(error.code, "invalid");
    assert_eq!(error.http_status(), 400);
    assert_eq!(WriteScope::parse("site").unwrap_err().code, "invalid");
    assert_eq!(admin.show("box").unwrap_err().http_status(), 404);
    assert_eq!(admin.list().unwrap()["scopes"].as_array().unwrap().len(), 1);
}

#[test]
fn hs2_vxgjtd_a_server_request_never_approves_plugin_code() {
    let home = tempfile::tempdir().unwrap();
    let plugin = crate::external::plugin_root(home.path()).join("acme");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(
        plugin.join(crate::external::MANIFEST_FILE),
        "id = \"acme\"\ndisplay_name = \"Acme\"\ncommand = [\"run\"]\n\
         [capabilities]\nguarantee = \"advisory_only\"\n",
    )
    .unwrap();
    let secrets = Memory::default();
    let mut request = add("ext", "external");
    request.settings = vec![("plugin".into(), "acme".into())];
    let served = BackendAdmin::new(home.path(), None, &secrets)
        .with_plugin_trust(PluginTrust::RequireApproved);
    let error = served.add(WriteScope::Machine, &request).unwrap_err();
    assert_eq!(error.code, "plugin_not_approved", "{error}");
    assert_eq!(error.http_status(), 409);
    assert!(error.message.contains("resource plugin trust acme"));
    assert!(matches!(
        approval_state(home.path(), "acme", &plugin).unwrap(),
        ApprovalState::Unapproved { .. }
    ));
    assert!(served.show("ext").is_err(), "nothing was written");
    // Once the person approves it on this machine, the same request succeeds.
    crate::external::approve(home.path(), "acme", &plugin).unwrap();
    let added = served.add(WriteScope::Machine, &request).unwrap();
    assert_eq!(added["change"], "created");
    assert_eq!(added["plugin"]["state"], "approved");
}

#[test]
fn hs2_vxgjtd_secrets_are_write_only_and_kind_checked() {
    let home = tempfile::tempdir().unwrap();
    let secrets = Memory::default();
    let admin = BackendAdmin::new(home.path(), None, &secrets);
    admin
        .add(WriteScope::Machine, &add("box", "local"))
        .unwrap();
    assert_eq!(
        admin
            .set_secret("box", "token", Some("x"))
            .unwrap_err()
            .code,
        "invalid"
    );
    let mut upstash = add("redis", "upstash-redis");
    upstash.settings = vec![("url".into(), "https://example.upstash.io".into())];
    let added = admin.add(WriteScope::Machine, &upstash).unwrap();
    assert!(
        added["next_steps"][0]
            .as_str()
            .unwrap()
            .contains("secret redis token")
    );
    let set = admin.set_secret("redis", "token", Some("tok\n")).unwrap();
    assert_eq!(set["change"], "created");
    assert!(!set.to_string().contains("tok\""));
    assert_eq!(
        admin.set_secret("redis", "token", Some("tok")).unwrap()["change"],
        "unchanged"
    );
    assert_eq!(
        admin.set_secret("redis", "token", None).unwrap()["change"],
        "removed"
    );
    assert_eq!(
        admin
            .set_secret("redis", "token", Some(""))
            .unwrap_err()
            .code,
        "invalid"
    );
}

#[test]
fn hs2_vxgjtd_errors_lead_with_one_code() {
    let error = AdminError::from(RegistryError::Invalid("bad".into()));
    assert_eq!(error.to_string(), "invalid: bad");
    let error = AdminError::from(ClaimError::Unsupported("later".into()));
    assert_eq!(error.to_string(), "unsupported: later");
    assert_eq!(error.http_status(), 501);
    assert_eq!(
        parse_offline("Fail_Closed").unwrap(),
        OfflinePolicy::FailClosed
    );
    assert_eq!(parse_offline("maybe").unwrap_err().code, "invalid");
}
