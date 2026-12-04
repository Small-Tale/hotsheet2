//! The content digest of a plugin directory (HS2-208RB1, shared with HS2-322ZSZ): the
//! approval of an external notifier or claim-backend plugin covers exactly the code it
//! saw, so any added, removed, renamed or edited file invalidates it.

use std::path::Path;

/// Plugin directories larger than this are refused rather than hashed.
const DIGEST_MAX_FILES: usize = 2000;
/// First-party ticket-source packages ship one statically linked executable; a Linux
/// debug build of the GitLab source exceeds 64 MiB once linked against the full provider
/// stack, so the bound is 256 MiB (HS2-2Y677N). It still refuses pathological trees.
const DIGEST_MAX_BYTES: u64 = 256 * 1024 * 1024;

/// SHA-256 over every file in a plugin directory: sorted relative paths, each with its
/// length and bytes; a symlink contributes its target text. Any added, removed, renamed,
/// or edited file changes it, so a channel's approval covers exactly the code it saw
/// (HS2-208RB1).
pub fn plugin_digest(dir: &Path) -> Result<String, String> {
    digest_within(dir, DIGEST_MAX_BYTES)
}

fn digest_within(dir: &Path, max_bytes: u64) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let mut entries = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        let read =
            std::fs::read_dir(&current).map_err(|e| format!("{}: {e}", current.display()))?;
        for entry in read {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() {
                pending.push(path);
            } else {
                entries.push((path, kind.is_symlink()));
            }
            if entries.len() > DIGEST_MAX_FILES {
                return Err(format!(
                    "{} has more than {DIGEST_MAX_FILES} files",
                    dir.display()
                ));
            }
        }
    }
    entries.sort();
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    for (path, symlink) in entries {
        let relative = path
            .strip_prefix(dir)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let bytes = if symlink {
            std::fs::read_link(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .to_string_lossy()
                .into_owned()
                .into_bytes()
        } else {
            std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?
        };
        total += bytes.len() as u64;
        if total > max_bytes {
            return Err(format!(
                "{} is larger than {max_bytes} bytes",
                dir.display()
            ));
        }
        hasher.update(relative.as_bytes());
        hasher.update([0, u8::from(symlink)]);
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_2y677n_the_byte_bound_admits_its_limit_and_refuses_one_byte_more() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), [1u8; 6]).unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        std::fs::write(dir.path().join("bin").join("b"), [2u8; 4]).unwrap();
        let exact = digest_within(dir.path(), 10).expect("a tree of exactly the bound is hashed");
        assert_eq!(
            exact,
            plugin_digest(dir.path()).unwrap(),
            "the bound never changes the digest"
        );
        let refused = digest_within(dir.path(), 9).unwrap_err();
        assert!(refused.ends_with("is larger than 9 bytes"), "{refused}");
    }
}
