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
        vec![LOCK.to_string(), digest(b"cli v1"), REFERENCES.to_string()]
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
        vec![LOCK.to_string(), digest(b"cli v1"), REFERENCES.to_string()]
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
    assert_eq!(listing(&namespace(&f.home)).len(), 3);
}

// HS2-3ZBFXX: retention of old entries.

fn after(base: SystemTime, graces: u32, extra_secs: u64) -> SystemTime {
    base + GRACE * graces + Duration::from_secs(extra_secs)
}

/// Publish `bytes` as the current CLI and return its digest.
fn publish_bytes(f: &Fixture, bytes: &[u8]) -> String {
    fs::write(&f.source, bytes).unwrap();
    publish(&f.home, &f.source).unwrap();
    digest(bytes)
}

/// A hook config at `path` naming `digest`'s entry, recorded and written as setup does.
fn write_config(f: &Fixture, path: &Path, digest: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let command = entry_executable(&f.home, digest);
    let contents = serde_json::to_vec(&serde_json::json!({
        "hooks": { "PermissionRequest": [ { "hooks": [ {
            "type": "command",
            "command": format!("{} permission-hook", command.display()),
        } ] } ] }
    }))
    .unwrap();
    record_configs(&f.home, &[(path.to_path_buf(), digests_named(&contents))]).unwrap();
    fs::write(path, contents).unwrap();
}

fn config_path(f: &Fixture, project: &str) -> PathBuf {
    f.home
        .parent()
        .unwrap()
        .join(project)
        .join(".codex/hooks.json")
}

#[test]
fn hs2_3zbfxx_an_unreferenced_old_entry_is_removed_after_the_grace_period() {
    let f = fixture(b"cli v1");
    let now = SystemTime::now();
    let old = publish_bytes(&f, b"cli v1");
    let current = publish_bytes(&f, b"cli v2");
    // Inside the grace period a session may still hold the old command.
    assert!(prune_at(&f.home, &current, now).unwrap().is_empty());
    assert!(namespace(&f.home).join(&old).is_dir());

    let removed = prune_at(&f.home, &current, after(now, 1, 60)).unwrap();
    assert_eq!(removed, vec![old.clone()]);
    assert!(!namespace(&f.home).join(&old).exists());
    assert_eq!(
        listing(&namespace(&f.home)),
        vec![LOCK.to_string(), current.clone(), REFERENCES.to_string()]
    );
    assert_eq!(
        fs::read(entry_executable(&f.home, &current)).unwrap(),
        b"cli v2"
    );

    // Repeated passes change nothing, the record included.
    let record = fs::read(namespace(&f.home).join(REFERENCES)).unwrap();
    for graces in [2, 5] {
        assert!(
            prune_at(&f.home, &current, after(now, graces, 0))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            fs::read(namespace(&f.home).join(REFERENCES)).unwrap(),
            record
        );
    }
}

#[test]
fn hs2_3zbfxx_the_current_entry_is_always_kept() {
    let f = fixture(b"cli v1");
    let current = publish_bytes(&f, b"cli v1");
    let config = config_path(&f, "gone");
    write_config(&f, &config, &current);
    fs::remove_file(&config).unwrap();
    assert!(
        prune_at(&f.home, &current, after(SystemTime::now(), 10, 0))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        find(&f.home, &f.source),
        Some(entry_executable(&f.home, &current))
    );
}

#[test]
fn hs2_3zbfxx_an_entry_a_hook_config_names_is_kept_until_the_config_moves_on() {
    let f = fixture(b"cli v1");
    let now = SystemTime::now();
    let old = publish_bytes(&f, b"cli v1");
    let config = config_path(&f, "project-b");
    write_config(&f, &config, &old);
    let current = publish_bytes(&f, b"cli v2");

    // Long after the record went stale, the file itself still names the old entry.
    assert!(
        prune_at(&f.home, &current, after(now, 3, 0))
            .unwrap()
            .is_empty()
    );
    assert!(namespace(&f.home).join(&old).is_dir());

    // Setup repoints the config; the old entry then gets its own grace period.
    write_config(&f, &config, &current);
    assert!(
        prune_at(&f.home, &current, after(now, 3, 0))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        prune_at(&f.home, &current, after(now, 4, 60)).unwrap(),
        vec![old]
    );
    // A config that still names an entry stays recorded.
    let references = load_references(&namespace(&f.home));
    assert!(
        references
            .configs
            .contains_key(config.to_string_lossy().as_ref())
    );
}

#[test]
fn hs2_3zbfxx_a_fresh_record_protects_an_entry_before_its_config_is_written() {
    let f = fixture(b"cli v1");
    let now = SystemTime::now();
    let old = publish_bytes(&f, b"cli v1");
    let current = publish_bytes(&f, b"cli v2");
    // The old entry has been unreferenced for longer than the grace period.
    let ns = namespace(&f.home);
    let before = load_references(&ns);
    let mut seeded = before.clone();
    seeded
        .unreferenced_since
        .insert(old.clone(), unix_seconds(now - GRACE * 2));
    save_references(&ns, &before, &seeded).unwrap();

    // Another writer (a server refresh) recorded a config naming it but has not written it.
    let config = config_path(&f, "server-refresh");
    record_configs(&f.home, &[(config, BTreeSet::from([old.clone()]))]).unwrap();
    assert!(
        prune_at(&f.home, &current, now + Duration::from_secs(60))
            .unwrap()
            .is_empty()
    );
    assert!(ns.join(&old).is_dir());

    // The write never happened: once the record is stale it no longer protects the entry,
    // which then waits out a fresh grace period from the pass that last saw it referenced.
    assert!(
        prune_at(&f.home, &current, after(now, 1, 60))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        prune_at(&f.home, &current, after(now, 2, 120)).unwrap(),
        vec![old]
    );
    assert!(load_references(&ns).configs.is_empty());
}

#[test]
fn hs2_3zbfxx_an_unreadable_config_blocks_every_removal() {
    let f = fixture(b"cli v1");
    let now = SystemTime::now();
    let old = publish_bytes(&f, b"cli v1");
    let config = config_path(&f, "unreadable");
    write_config(&f, &config, &old);
    let current = publish_bytes(&f, b"cli v2");
    // Replace the config with something that cannot be read as a file.
    fs::remove_file(&config).unwrap();
    fs::create_dir_all(&config).unwrap();
    let other = publish_bytes(&f, b"cli v3");
    assert!(
        prune_at(&f.home, &other, after(now, 5, 0))
            .unwrap()
            .is_empty()
    );
    for digest in [&old, &current, &other] {
        assert!(namespace(&f.home).join(digest).is_dir());
    }
    // Once it is gone, the long-unreferenced entry goes; the one it named starts its grace.
    fs::remove_dir(&config).unwrap();
    assert_eq!(
        prune_at(&f.home, &other, after(now, 5, 0)).unwrap(),
        vec![current]
    );
    assert_eq!(
        prune_at(&f.home, &other, after(now, 6, 60)).unwrap(),
        vec![old]
    );
}

#[test]
fn hs2_3zbfxx_entries_this_module_did_not_publish_are_kept() {
    let f = fixture(b"cli v1");
    let current = publish_bytes(&f, b"cli v1");
    // An entry from before tracking existed, or from another writer.
    let legacy = namespace(&f.home).join("1".repeat(64));
    fs::create_dir_all(&legacy).unwrap();
    fs::write(legacy.join(executable_name()), b"legacy").unwrap();
    // An unknown file is not ours to remove either.
    fs::write(namespace(&f.home).join("notes.txt"), b"keep").unwrap();
    // A corrupt record tracks nothing, so even published entries are kept.
    let old = publish_bytes(&f, b"cli v0");
    fs::write(namespace(&f.home).join(REFERENCES), b"{not json").unwrap();
    assert!(
        prune_at(&f.home, &current, after(SystemTime::now(), 10, 0))
            .unwrap()
            .is_empty()
    );
    assert!(legacy.join(executable_name()).is_file());
    assert!(namespace(&f.home).join(&old).is_dir());
    assert!(namespace(&f.home).join("notes.txt").is_file());
}

#[test]
fn hs2_3zbfxx_stale_stage_prune_and_old_broken_leftovers_are_removed() {
    let f = fixture(b"cli v1");
    let current = publish_bytes(&f, b"cli v1");
    let ns = namespace(&f.home);
    let nanos = |time: SystemTime| time.duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let now = SystemTime::now();
    let old_broken = format!(".broken-{current}-1-{}", nanos(now - GRACE * 2));
    let new_broken = format!(".broken-{current}-1-{}", nanos(now));
    for name in [".stage-1-2", ".prune-x-1-2", &old_broken, &new_broken] {
        fs::create_dir_all(ns.join(name)).unwrap();
        fs::write(ns.join(name).join(executable_name()), b"leftover").unwrap();
    }
    fs::write(ns.join(".prune-references-1-2"), b"{}").unwrap();
    let mut removed = prune_at(&f.home, &current, now).unwrap();
    removed.sort();
    let mut expected = vec![
        ".prune-references-1-2".to_string(),
        ".prune-x-1-2".to_string(),
        ".stage-1-2".to_string(),
        old_broken,
    ];
    expected.sort();
    assert_eq!(removed, expected);
    // A recent quarantine stays for inspection until its grace period passes.
    assert!(ns.join(&new_broken).is_dir());
    assert_eq!(
        prune_at(&f.home, &current, after(now, 1, 60)).unwrap(),
        vec![new_broken]
    );
    assert!(
        prune_at(&f.home, &current, after(now, 1, 60))
            .unwrap()
            .is_empty()
    );
}

#[cfg(unix)]
#[test]
fn hs2_3zbfxx_pruning_never_follows_or_removes_symlinks() {
    let f = fixture(b"cli v1");
    let now = SystemTime::now();
    let old = publish_bytes(&f, b"cli v1");
    let current = publish_bytes(&f, b"cli v2");
    let elsewhere = f.home.parent().unwrap().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("keep"), b"keep").unwrap();
    let ns = namespace(&f.home);
    let old_nanos = (now - GRACE * 2)
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let links = [
        ".stage-9-9".to_string(),
        format!(".broken-{old}-1-{old_nanos}"),
        "2".repeat(64),
    ];
    for link in &links {
        std::os::unix::fs::symlink(&elsewhere, ns.join(link)).unwrap();
    }
    let removed = prune_at(&f.home, &current, after(now, 3, 0)).unwrap();
    assert_eq!(removed, vec![old]);
    for link in &links {
        assert!(
            fs::symlink_metadata(ns.join(link))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
    assert_eq!(listing(&elsewhere), vec!["keep".to_string()]);
}

#[test]
fn hs2_3zbfxx_concurrent_publishers_of_different_builds_all_keep_their_entries() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let sources: Vec<PathBuf> = (0..4_u8)
        .map(|index| {
            let dir = root.path().join(format!("profile-{index}"));
            fs::create_dir_all(&dir).unwrap();
            let source = dir.join(executable_name());
            fs::write(&source, vec![index; 1 << 20]).unwrap();
            source
        })
        .collect();
    let published: Vec<Published> = std::thread::scope(|scope| {
        let handles: Vec<_> = sources
            .iter()
            .map(|source| scope.spawn(|| publish(&home, source).unwrap()))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (source, published) in sources.iter().zip(&published) {
        assert_eq!(published.outcome, Outcome::Installed);
        assert_eq!(
            fs::read(&published.path).unwrap(),
            fs::read(source).unwrap()
        );
    }
    assert_eq!(load_references(&namespace(&home)).tracked.len(), 4);
    // Four entries, the lock and the record: no staging residue.
    assert_eq!(listing(&namespace(&home)).len(), 6);

    // Later, only the build still in use survives. The last publisher's entry was never seen
    // unreferenced, so its grace period starts with the first of these passes.
    let current = digest(&fs::read(&sources[3]).unwrap());
    let now = SystemTime::now();
    let mut removed = prune_at(&home, &current, after(now, 2, 0)).unwrap();
    removed.extend(prune_at(&home, &current, after(now, 4, 0)).unwrap());
    assert_eq!(removed.len(), 3, "{removed:?}");
    assert_eq!(
        listing(&namespace(&home)),
        vec![LOCK.to_string(), current, REFERENCES.to_string()]
    );
}

#[test]
fn hs2_3zbfxx_recording_without_a_namespace_writes_nothing() {
    let f = fixture(b"cli v1");
    let config = config_path(&f, "project");
    record_configs(&f.home, &[(config, BTreeSet::from(["a".repeat(64)]))]).unwrap();
    assert!(listing(&f.home).is_empty());
}

#[test]
fn hs2_3zbfxx_digests_named_reads_plain_and_escaped_paths() {
    let a = "a".repeat(64);
    let b = "0123456789abcdef".repeat(4);
    let plain = format!("/home/u/.hotsheet/bin/hook-cli-v1/{a}/hotsheet-cli permission-hook");
    let escaped =
        format!(r#"{{"command":"C:\\Users\\u\\bin\\hook-cli-v1\\{b}\\hotsheet-cli.exe"}}"#);
    assert_eq!(digests_named(plain.as_bytes()), BTreeSet::from([a.clone()]));
    assert_eq!(
        digests_named(escaped.as_bytes()),
        BTreeSet::from([b.clone()])
    );
    assert_eq!(
        digests_named(format!("{plain} {escaped}").as_bytes()),
        BTreeSet::from([a, b])
    );
    // A short or uppercase digest, no separator, or a longer hex run: nothing.
    for text in [
        "hook-cli-v1/abc/hotsheet-cli".to_string(),
        format!("hook-cli-v1/{}", "A".repeat(64)),
        format!("hook-cli-v1{}", "a".repeat(64)),
        format!("hook-cli-v1/{}0", "a".repeat(64)),
    ] {
        assert!(digests_named(text.as_bytes()).is_empty(), "{text}");
    }
}
