//! Launch/probe temporary-directory ownership and crash cleanup (HS2-N7G94F).
use std::path::{Path, PathBuf};

const PREFIXES: [&str; 2] = ["hs2-shim-", "hotsheet-ai-probe-"];

pub(crate) fn directory(prefix: &str) -> std::io::Result<tempfile::TempDir> {
    let root = std::env::temp_dir();
    sweep(&root, crate::launch_safety::process_alive);
    create_in(&root, prefix)
}

fn create_in(root: &Path, prefix: &str) -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(&format!("{prefix}{}-", std::process::id()))
        .tempdir_in(root)
}

/// Unknown/legacy names and symlinks are never ownership evidence. PID reuse or an
/// unavailable liveness probe conservatively keeps the directory.
fn sweep(root: &Path, alive: impl Fn(u32) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let name = entry.file_name();
        let Some((pid, suffix)) = name
            .to_str()
            .and_then(|name| PREFIXES.iter().find_map(|prefix| name.strip_prefix(prefix)))
            .and_then(|rest| rest.split_once('-'))
        else {
            continue;
        };
        if !pid.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        if pid == 0 || pid == std::process::id() || suffix.is_empty() || alive(pid) {
            continue;
        }
        let path = entry.path();
        if std::fs::remove_dir_all(&path).is_ok() {
            removed.push(path);
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_n7g94f_temp_guards_name_the_owner_and_remove_contents_on_drop() {
        let root = tempfile::tempdir().unwrap();
        for prefix in PREFIXES {
            let guard = create_in(root.path(), prefix).unwrap();
            let path = guard.path().to_path_buf();
            assert!(
                path.file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with(&format!("{prefix}{}-", std::process::id()))
            );
            std::fs::write(path.join("synthetic"), "synthetic").unwrap();
            drop(guard);
            assert!(!path.exists());
        }
    }

    #[test]
    fn hs2_n7g94f_sweep_keeps_live_current_legacy_and_malformed_owners() {
        let root = tempfile::tempdir().unwrap();
        let dead = if std::process::id() == 42 { 43 } else { 42 };
        let mut expected = Vec::new();
        let mut kept = Vec::new();
        for prefix in PREFIXES {
            let path = root.path().join(format!("{prefix}{dead}-synthetic"));
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("synthetic"), "synthetic").unwrap();
            expected.push(path);
            for suffix in [
                "41-live".to_owned(),
                format!("{}-current", std::process::id()),
                "legacy".into(),
                "0-invalid".into(),
                "999999999999-invalid".into(),
                format!("+{dead}-invalid"),
                format!("{dead}-"),
            ] {
                let path = root.path().join(format!("{prefix}{suffix}"));
                std::fs::create_dir(&path).unwrap();
                kept.push(path);
            }
        }
        let unrelated = root.path().join(format!("other-{dead}-synthetic"));
        std::fs::create_dir(&unrelated).unwrap();
        kept.push(unrelated);
        let mut removed = sweep(root.path(), |pid| pid != dead);
        removed.sort();
        expected.sort();
        assert_eq!(removed, expected);
        assert!(kept.iter().all(|path| path.exists()));
        assert!(sweep(root.path(), |pid| pid != dead).is_empty());
        assert!(sweep(&root.path().join("missing"), |_| false).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn hs2_n7g94f_sweep_does_not_follow_directory_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let sentinel = outside.path().join("synthetic");
        std::fs::write(&sentinel, "synthetic").unwrap();
        let link = root.path().join("hs2-shim-42-link");
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        assert!(sweep(root.path(), |_| false).is_empty());
        assert!(sentinel.exists());
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
    }
}
