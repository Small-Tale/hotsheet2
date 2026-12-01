use super::*;

use NativeAuthProvider::{Claude, Codex};

fn directory(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    fs::create_dir(&path).unwrap();
    canonicalize(path).unwrap()
}

#[test]
fn hs2_aa5f0f_aliases_resolve_only_their_own_provider_and_generation() {
    let root = tempfile::tempdir().unwrap();
    let first = directory(root.path(), "first");
    let second = directory(root.path(), "second");
    let registry = NativeAuthProfileRegistry::new(root.path(), NativeAuthDefaults::default());

    assert!(registry.resolve(Codex, "work").unwrap().is_none());
    registry.register(Codex, "work", &first).unwrap();
    registry.register(Claude, "work", &second).unwrap();
    let before = registry.resolve(Codex, "work").unwrap().unwrap();
    assert_eq!(before.directory, first);
    assert_eq!(
        registry.resolve(Claude, "work").unwrap().unwrap().directory,
        second
    );
    registry.register(Codex, "work", &first).unwrap();
    assert_eq!(
        registry.resolve(Codex, "work").unwrap().unwrap().generation,
        before.generation
    );

    registry.register(Codex, "work", &second).unwrap();
    let rebound = registry.resolve(Codex, "work").unwrap().unwrap();
    assert_eq!(rebound.directory, second);
    assert_ne!(rebound.generation, before.generation);
    assert!(registry.unbind(Codex, "work").unwrap());
    assert!(!registry.unbind(Codex, "work").unwrap());
    assert!(registry.resolve(Codex, "work").unwrap().is_none());
    registry.register(Codex, "work", &second).unwrap();
    assert_ne!(
        registry.resolve(Codex, "work").unwrap().unwrap().generation,
        rebound.generation
    );
    assert!(registry.resolve(Claude, "work").unwrap().is_some());
}

#[test]
fn hs2_aa5f0f_same_path_replacement_requires_explicit_rebinding() {
    let root = tempfile::tempdir().unwrap();
    let path = directory(root.path(), "profile");
    let registry = NativeAuthProfileRegistry::new(root.path(), NativeAuthDefaults::default());
    registry.register(Codex, "work", &path).unwrap();
    let previous = registry.resolve(Codex, "work").unwrap().unwrap();

    fs::write(path.join("synthetic"), b"provider file").unwrap();
    assert!(registry.resolve(Codex, "work").unwrap() == Some(previous.clone()));
    // Keep the original directory alive so this covers replacement independently of inode reuse.
    fs::rename(&path, root.path().join("previous-profile")).unwrap();
    fs::create_dir(&path).unwrap();
    let reopened = NativeAuthProfileRegistry::new(root.path(), NativeAuthDefaults::default());
    assert!(!reopened.list().unwrap()[0].directory_available);
    assert!(reopened.resolve(Codex, "work").unwrap().is_none());

    reopened.register(Codex, "work", &path).unwrap();
    let replacement = reopened.resolve(Codex, "work").unwrap().unwrap();
    assert_eq!(replacement.directory, previous.directory);
    assert_ne!(replacement.generation, previous.generation);
    assert!(reopened.list().unwrap()[0].directory_available);
    reopened.register(Codex, "work", &path).unwrap();
    assert!(reopened.resolve(Codex, "work").unwrap() == Some(replacement));
}

#[test]
fn hs2_aa5f0f_invalid_duplicate_and_unavailable_directories_stay_distinct() {
    let root = tempfile::tempdir().unwrap();
    let default = directory(root.path(), "default-native");
    let custom = directory(root.path(), "custom");
    let registry = NativeAuthProfileRegistry::new(
        root.path(),
        NativeAuthDefaults {
            codex: Some(default.clone()),
            claude: None,
        },
    );
    assert!(matches!(
        registry.register(Codex, "work", &default),
        Err(ProfileRegistryError::DefaultDirectory)
    ));
    assert!(matches!(
        registry.register(Codex, "DEFAULT", &custom),
        Err(ProfileRegistryError::InvalidAlias)
    ));
    assert!(matches!(
        registry.register(Codex, "work", Path::new("relative")),
        Err(ProfileRegistryError::InvalidDirectory)
    ));
    registry.register(Codex, "work", &custom).unwrap();
    assert!(matches!(
        registry.register(Codex, "another", &custom),
        Err(ProfileRegistryError::DirectoryInUse)
    ));
    let changed_default = NativeAuthProfileRegistry::new(
        root.path(),
        NativeAuthDefaults {
            codex: Some(custom.clone()),
            claude: None,
        },
    );
    assert!(changed_default.resolve(Codex, "work").unwrap().is_none());
    assert!(!changed_default.list().unwrap()[0].directory_available);
    fs::remove_dir(&custom).unwrap();
    assert!(registry.resolve(Codex, "work").unwrap().is_none());
    assert!(!registry.list().unwrap()[0].directory_available);
}

#[cfg(unix)]
#[test]
fn hs2_aa5f0f_symlink_aliases_resolve_to_a_single_namespace() {
    let root = tempfile::tempdir().unwrap();
    let actual = directory(root.path(), "actual");
    let alternative = directory(root.path(), "alternative");
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&actual, &link).unwrap();
    let registry = NativeAuthProfileRegistry::new(root.path(), NativeAuthDefaults::default());
    registry.register(Claude, "work", &link).unwrap();
    assert_eq!(
        registry.resolve(Claude, "work").unwrap().unwrap().directory,
        actual
    );
    assert!(matches!(
        registry.register(Claude, "other", &actual),
        Err(ProfileRegistryError::DirectoryInUse)
    ));
    fs::remove_dir(&actual).unwrap();
    std::os::unix::fs::symlink(&alternative, &actual).unwrap();
    assert!(registry.resolve(Claude, "work").unwrap().is_none());
}

#[test]
fn hs2_aa5f0f_locked_updates_retain_both_aliases_and_reject_invalid_storage() {
    let root = tempfile::tempdir().unwrap();
    let first = directory(root.path(), "first");
    let second = directory(root.path(), "second");
    let ready = &std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let home = root.path();
        scope.spawn(move || {
            let registry = NativeAuthProfileRegistry::new(home, NativeAuthDefaults::default());
            ready.wait();
            registry.register(Codex, "first", &first).unwrap();
        });
        scope.spawn(move || {
            let registry = NativeAuthProfileRegistry::new(home, NativeAuthDefaults::default());
            ready.wait();
            registry.register(Codex, "second", &second).unwrap();
        });
    });
    let registry = NativeAuthProfileRegistry::new(root.path(), NativeAuthDefaults::default());
    assert_eq!(registry.list().unwrap().len(), 2);
    let invalid = b"{\"version\":2,\"bindings\":[]}";
    fs::write(&registry.path, invalid).unwrap();
    assert!(matches!(
        registry.list(),
        Err(ProfileRegistryError::InvalidRegistry)
    ));
    assert!(matches!(
        registry.unbind(Codex, "first"),
        Err(ProfileRegistryError::InvalidRegistry)
    ));
    assert_eq!(fs::read(&registry.path).unwrap(), invalid);
}
