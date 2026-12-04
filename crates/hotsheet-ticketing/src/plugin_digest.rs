//! The content digest of a plugin directory (HS2-208RB1, shared with HS2-322ZSZ): the
//! approval of an external notifier or claim-backend plugin covers exactly the code it
//! saw, so any added, removed, renamed or edited file invalidates it.

use std::path::Path;

/// Plugin directories larger than this are refused rather than hashed.
const DIGEST_MAX_FILES: usize = 2000;
/// First-party ticket-source packages ship one statically linked executable. A Linux debug
/// build of the GitLab source embeds its DWARF and exceeds 256 MiB once linked against the
/// full provider stack, so the bound is 1 GiB (HS2-2Y677N). Files are streamed into the
/// hash, so the bound limits hashing work, not memory; it still refuses runaway trees.
const DIGEST_MAX_BYTES: u64 = 1024 * 1024 * 1024;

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
        let too_large = || format!("{} is larger than {max_bytes} bytes", dir.display());
        let unreadable = |e: std::io::Error| format!("{}: {e}", path.display());
        hasher.update(relative.as_bytes());
        hasher.update([0, u8::from(symlink)]);
        if symlink {
            let target = std::fs::read_link(&path)
                .map_err(unreadable)?
                .to_string_lossy()
                .into_owned()
                .into_bytes();
            total += target.len() as u64;
            if total > max_bytes {
                return Err(too_large());
            }
            hasher.update((target.len() as u64).to_le_bytes());
            hasher.update(&target);
            continue;
        }
        // Stream the file: the digest is unchanged, but a large executable is never held in
        // memory whole (HS2-2Y677N). The length is checked against the bound before reading
        // and must match the bytes read, so a file that changes mid-hash is refused.
        let mut file = std::fs::File::open(&path).map_err(unreadable)?;
        let length = file.metadata().map_err(unreadable)?.len();
        total += length;
        if total > max_bytes {
            return Err(too_large());
        }
        hasher.update(length.to_le_bytes());
        let read = std::io::copy(&mut std::io::Read::take(&mut file, length), &mut hasher)
            .map_err(unreadable)?;
        if read != length || std::io::Read::read(&mut file, &mut [0u8; 1]).map_err(unreadable)? != 0
        {
            return Err(format!("{} changed while it was hashed", path.display()));
        }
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

    #[test]
    fn hs2_2y677n_streaming_keeps_the_whole_file_digest() {
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        let bytes: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(dir.path().join("exe"), &bytes).unwrap();
        let mut expected = Sha256::new();
        expected.update(b"exe");
        expected.update([0, 0]);
        expected.update((bytes.len() as u64).to_le_bytes());
        expected.update(&bytes);
        let expected: String = expected
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(plugin_digest(dir.path()).unwrap(), expected);
    }
}
