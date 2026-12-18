//! HS2-0VVX4W: durable hook CLI publication controls with synthetic executables.

use super::*;

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
    source: PathBuf,
}

fn fixture(bytes: &[u8]) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let profile = root.path().join("profile");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&profile).unwrap();
    let source = profile.join(executable_name());
    fs::write(&source, bytes).unwrap();
    Fixture {
        _root: root,
        home,
        source,
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn hs2_0vvx4w_first_publication_then_unchanged_reuse_writes_nothing() {
    let f = fixture(b"cli v1");
    assert_eq!(find(&f.home, &f.source), None);
    let first = publish(&f.home, &f.source).unwrap();
    assert_eq!(first.outcome, Outcome::Installed);
    assert_eq!(first.path, entry_executable(&f.home, &digest(b"cli v1")));
    assert_eq!(fs::read(&first.path).unwrap(), b"cli v1");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&first.path).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }
    let receipt = fs::read(first.path.parent().unwrap().join(RECEIPT)).unwrap();
    let before = fs::metadata(&first.path).unwrap();

    let second = publish(&f.home, &f.source).unwrap();
    assert_eq!(second.outcome, Outcome::Reused);
    assert_eq!(second.path, first.path);
    let after = fs::metadata(&second.path).unwrap();
    assert_eq!(before.modified().unwrap(), after.modified().unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(before.ino(), after.ino());
    }
    assert_eq!(
        fs::read(second.path.parent().unwrap().join(RECEIPT)).unwrap(),
        receipt
    );
    assert_eq!(find(&f.home, &f.source), Some(first.path));
    // No staging or quarantine residue.
    assert_eq!(
        listing(&namespace(&f.home)),
        vec![LOCK.to_string(), digest(b"cli v1")]
    );
}

#[test]
fn hs2_0vvx4w_upgrade_selects_only_the_new_entry_and_keeps_the_old() {
    let f = fixture(b"cli v1");
    let old = publish(&f.home, &f.source).unwrap().path;
    fs::write(&f.source, b"cli v2 longer").unwrap();
    let new = publish(&f.home, &f.source).unwrap();
    assert_eq!(new.outcome, Outcome::Installed);
    assert_ne!(new.path, old);
    assert_eq!(fs::read(&new.path).unwrap(), b"cli v2 longer");
    // A session that still names the old command keeps a working binary.
    assert_eq!(fs::read(&old).unwrap(), b"cli v1");
    assert_eq!(find(&f.home, &f.source), Some(new.path));
}

#[test]
fn hs2_0vvx4w_broken_entries_are_moved_aside_and_republished() {
    let f = fixture(b"cli v1");
    let path = publish(&f.home, &f.source).unwrap().path;
    let dir = path.parent().unwrap().to_path_buf();

    // Same-size corruption, then truncation, then a missing executable, then a bad receipt.
    let breakers: Vec<Box<dyn Fn()>> = vec![
        Box::new(|| fs::write(&path, b"CLI V1").unwrap()),
        Box::new(|| fs::write(&path, b"cli").unwrap()),
        Box::new(|| fs::remove_file(&path).unwrap()),
        Box::new(|| fs::write(dir.join(RECEIPT), b"{not json").unwrap()),
    ];
    for (index, breaker) in breakers.iter().enumerate() {
        breaker();
        assert_eq!(find(&f.home, &f.source), None, "arm {index}");
        let recovered = publish(&f.home, &f.source).unwrap();
        let Outcome::Recovered { quarantined } = &recovered.outcome else {
            panic!("arm {index}: {:?}", recovered.outcome);
        };
        assert!(
            quarantined.is_dir(),
            "arm {index}: moved aside, not deleted"
        );
        assert_eq!(recovered.path, path);
        assert_eq!(fs::read(&path).unwrap(), b"cli v1");
        assert_eq!(
            publish(&f.home, &f.source).unwrap().outcome,
            Outcome::Reused
        );
    }
}

#[test]
fn hs2_0vvx4w_a_failed_stage_preserves_the_previous_entry_and_names_recovery() {
    let f = fixture(b"cli v1");
    let old = publish(&f.home, &f.source).unwrap().path;
    fs::write(&f.source, b"cli v2").unwrap();
    let error = publish_with(&f.home, &f.source, |_| {
        Err(io::Error::other("injected stage failure"))
    })
    .unwrap_err();
    let message = error.to_string();
    assert!(message.contains("injected stage failure"), "{message}");
    assert!(
        message.contains("hotsheet-cli setup --refresh"),
        "{message}"
    );
    assert_eq!(fs::read(&old).unwrap(), b"cli v1");
    assert_eq!(find(&f.home, &f.source), None);
    // The stage was cleaned and a retry publishes the new entry.
    assert_eq!(
        listing(&namespace(&f.home)),
        vec![LOCK.to_string(), digest(b"cli v1")]
    );
    assert_eq!(
        publish(&f.home, &f.source).unwrap().outcome,
        Outcome::Installed
    );
}

#[test]
fn hs2_0vvx4w_a_missing_source_is_reported_without_creating_anything() {
    let f = fixture(b"cli v1");
    fs::remove_file(&f.source).unwrap();
    assert!(matches!(
        publish(&f.home, &f.source),
        Err(PublishError::Source { .. })
    ));
    assert!(!f.home.join("bin").exists());
    assert_eq!(find(&f.home, &f.source), None);
}

#[test]
fn hs2_0vvx4w_find_is_read_only() {
    let f = fixture(b"cli v1");
    assert_eq!(find(&f.home, &f.source), None);
    assert!(listing(&f.home).is_empty());
}

#[cfg(unix)]
#[test]
fn hs2_0vvx4w_symlinked_namespace_and_entries_are_refused() {
    let f = fixture(b"cli v1");
    let elsewhere = f.home.parent().unwrap().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(f.home.join("bin")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, namespace(&f.home)).unwrap();
    assert!(matches!(
        publish(&f.home, &f.source),
        Err(PublishError::Symlink(_))
    ));
    assert!(listing(&elsewhere).is_empty());
    fs::remove_file(namespace(&f.home)).unwrap();

    fs::create_dir_all(namespace(&f.home)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, namespace(&f.home).join(digest(b"cli v1"))).unwrap();
    assert!(matches!(
        publish(&f.home, &f.source),
        Err(PublishError::Symlink(_))
    ));
    assert_eq!(find(&f.home, &f.source), None);
    assert!(listing(&elsewhere).is_empty());
}

#[test]
fn hs2_0vvx4w_concurrent_publishers_install_once() {
    let f = fixture(&vec![7_u8; 4 << 20]);
    let outcomes: Vec<Published> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| publish(&f.home, &f.source).unwrap()))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let installed = outcomes
        .iter()
        .filter(|p| p.outcome == Outcome::Installed)
        .count();
    assert_eq!(installed, 1, "{outcomes:?}");
    assert!(outcomes.iter().all(|p| p.path == outcomes[0].path));
    assert_eq!(listing(&namespace(&f.home)).len(), 2);
}
