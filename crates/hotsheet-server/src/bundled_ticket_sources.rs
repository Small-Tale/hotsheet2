//! Discovers manifests staged in desktop and standalone packages (HS2-5P32MR).

use std::path::{Path, PathBuf};

use hotsheet_plugin_host::manifest::CodePluginManifest;
pub use hotsheet_plugin_host::manifest::installed_ticket_source_root as installed_root;
use hotsheet_sync::paths::canonicalize;

pub const DESKTOP_TICKET_SOURCES_ENV: &str = "HOTSHEET_DESKTOP_TICKET_SOURCES";

/// HS2-FDNC72: the desktop bridge names its packaged `ai-drives` tree here.
pub const DESKTOP_AI_DRIVES_ENV: &str = "HOTSHEET_DESKTOP_AI_DRIVES";
pub use hotsheet_plugin_host::manifest::installed_ai_drive_root;

/// HS2-4JVJEV: the desktop bridge names its packaged `notifiers` tree here.
pub const DESKTOP_NOTIFIERS_ENV: &str = "HOTSHEET_DESKTOP_NOTIFIERS";
pub use hotsheet_plugin_host::manifest::installed_notifier_root;

/// HS2-EPAEFN: the desktop bridge names its packaged `claim-backends` tree here.
pub const DESKTOP_CLAIM_BACKENDS_ENV: &str = "HOTSHEET_DESKTOP_CLAIM_BACKENDS";
pub use hotsheet_plugin_host::manifest::installed_claim_backend_root;

const IDS: [&str; 3] = ["github", "gitlab", "jira"];

/// Validate the whole first-party package set before making it available to dispatch.
pub(crate) fn discover(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let root = canonicalize(root).map_err(|_| "bundled ticket-source directory is unavailable")?;
    let mut packages = Vec::new();
    for id in IDS {
        let dir = root.join(id);
        let manifest_path = dir.join("manifest.toml");
        if !dir.is_dir()
            || canonicalize(&dir).ok().as_ref() != Some(&dir)
            || canonicalize(&manifest_path).ok().as_ref() != Some(&manifest_path)
        {
            return Err(format!("invalid bundled {id} manifest location"));
        }
        let manifest =
            CodePluginManifest::load(&dir).map_err(|_| format!("invalid bundled {id} manifest"))?;
        if manifest.capabilities != ["ticket_source"] {
            return Err(format!("unexpected bundled {id} capabilities"));
        }
        let program = manifest
            .resolve_program(&dir)
            .map_err(|_| format!("bundled {id} executable is unavailable"))?;
        if canonicalize(&program).ok().as_ref() != Some(&program) {
            return Err(format!("invalid bundled {id} executable location"));
        }
        packages.push((id.to_owned(), dir));
    }
    Ok(packages)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use hotsheet_plugin_host::{HostConfig, PluginHost, PluginStatus, TrustError};

    use super::*;

    #[test]
    fn hs2_5p32mr_installed_root_follows_the_relocated_executable() {
        let temp = tempfile::tempdir().expect("temporary install folder");
        let install = canonicalize(temp.path())
            .expect("canonical path")
            .join("stage");
        let relative_server = format!("bin/hotsheet-server{}", std::env::consts::EXE_SUFFIX);
        let server = install.join(&relative_server);
        fs::create_dir_all(server.parent().expect("bin")).expect("create bin");
        fs::write(&server, b"synthetic executable").expect("write server");
        assert!(installed_root(&server).is_none());

        let resources = Path::new("share/hotsheet2/ticket-sources");
        fs::create_dir_all(install.join(resources)).expect("create resources");
        assert_eq!(installed_root(&server), Some(install.join(resources)));
        let outside = install.join("hotsheet-server");
        fs::copy(&server, &outside).expect("copy executable outside bin");
        assert!(installed_root(&outside).is_none());

        let moved = install.with_file_name("relocated");
        fs::rename(install, &moved).expect("relocate whole prefix");
        assert!(installed_root(&server).is_none());
        assert_eq!(
            installed_root(&moved.join(relative_server)),
            Some(moved.join(resources))
        );
    }

    #[test]
    fn hs2_5p32mr_discovery_registers_the_package_without_granting_trust() {
        let temp = tempfile::tempdir().expect("temporary app folder");
        let root = temp
            .path()
            .join("App.app/Contents/Resources/ticket-sources");
        let home = temp.path().join("home");
        for (id, manifest) in IDS.into_iter().zip([
            include_str!("../../hotsheet-extsync/bundled/github/manifest.toml"),
            include_str!("../../hotsheet-extsync/bundled/gitlab/manifest.toml"),
            include_str!("../../hotsheet-extsync/bundled/jira/manifest.toml"),
        ]) {
            let dir = root.join(id);
            fs::create_dir_all(dir.join("bin")).expect("create plugin directory");
            fs::write(dir.join("manifest.toml"), manifest).expect("write manifest");
            let program = dir.join(format!(
                "bin/hs-ticket-source-{id}{}",
                std::env::consts::EXE_SUFFIX
            ));
            fs::write(&program, b"synthetic bundle executable").expect("write binary");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(program, fs::Permissions::from_mode(0o700)).expect("chmod");
            }
        }
        fs::create_dir(root.join("unrelated")).expect("unexpected package entry");

        let packages = discover(&root).expect("discover three bundled manifests");
        let host = PluginHost::new(HostConfig::new(home, "test-host", "1"));
        for (_, package) in packages {
            host.register(&package)
                .expect("register discovered package");
        }
        assert!(host.config().trusted_roots.is_empty());
        for id in IDS {
            assert!(host.manifest(id).is_some());
            assert!(matches!(host.status(id), Some(PluginStatus::Stopped)));
            assert!(matches!(
                host.check_trust(id),
                Err(TrustError::NotApproved { .. })
            ));
        }
        assert!(host.manifest("unrelated").is_none());

        fs::remove_file(root.join("jira/manifest.toml")).expect("remove required manifest");
        assert!(discover(&root).is_err());
    }
}
