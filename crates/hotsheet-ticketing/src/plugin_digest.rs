//! The content digest of a plugin directory (HS2-208RB1, shared with HS2-322ZSZ): the
//! approval of an external notifier or claim-backend plugin covers exactly the code it
//! saw, so any added, removed, renamed or edited file invalidates it.

use std::path::{Path, PathBuf};

/// Plugin directories larger than this are refused rather than hashed.
const DIGEST_MAX_FILES: usize = 2000;
/// First-party ticket-source packages ship one statically linked executable. A Linux debug
/// build of the GitLab source embeds its DWARF and exceeds 256 MiB once linked against the
/// full provider stack, so the bound is 1 GiB (HS2-2Y677N). Files are streamed into the
/// hash, so the bound limits hashing work, not memory; it still refuses runaway trees.
const DIGEST_MAX_BYTES: u64 = 1024 * 1024 * 1024;

/// Why a plugin directory could not be digested (HS2-QJ1YFQ). A caller can tell an
/// unreadable path from a refused oversized tree; the display text names the path.
#[derive(Debug, thiserror::Error)]
pub enum PluginDigestError {
    /// A directory, entry, file or link could not be read.
    #[error("{}: {source}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The tree holds more files than a plugin may.
    #[error("{} has more than {DIGEST_MAX_FILES} files", dir.display())]
    TooManyFiles { dir: PathBuf },
    /// The tree's files and link targets exceed the byte bound.
    #[error("{} is larger than {max_bytes} bytes", dir.display())]
    TooLarge { dir: PathBuf, max_bytes: u64 },
    /// A file's length changed while it was hashed.
    #[error("{} changed while it was hashed", path.display())]
    Changed { path: PathBuf },
}

/// SHA-256 over every file in a plugin directory: sorted relative paths, each with its
/// length and bytes; a symlink contributes its target text. Any added, removed, renamed,
/// or edited file changes it, so a channel's approval covers exactly the code it saw
/// (HS2-208RB1).
pub fn plugin_digest(dir: &Path) -> Result<String, PluginDigestError> {
    digest_within(dir, DIGEST_MAX_BYTES)
}

/// One file of a [`PluginSnapshot`]: its `/`-separated path relative to the plugin
/// directory, its length and its own SHA-256 (HS2-A14SKY).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginFile {
    pub path: String,
    pub size: u64,
    pub sha256: [u8; 32],
    /// A symbolic link: `size` and `sha256` describe its target text.
    pub symlink: bool,
}

/// The directory digest together with the per-file digests read in the same pass
/// (HS2-A14SKY). A signature checked against `files` therefore covers exactly the bytes
/// whose `digest` an approval records, with no window for a file to change between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginSnapshot {
    pub digest: String,
    /// Sorted by path bytes.
    pub files: Vec<PluginFile>,
}

/// [`plugin_digest`] plus every file's own SHA-256, from one read of the tree.
pub fn plugin_snapshot(dir: &Path) -> Result<PluginSnapshot, PluginDigestError> {
    let mut files = Vec::new();
    let digest = walk(dir, DIGEST_MAX_BYTES, Some(&mut files))?;
    files.sort_by(|a: &PluginFile, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    Ok(PluginSnapshot { digest, files })
}

fn digest_within(dir: &Path, max_bytes: u64) -> Result<String, PluginDigestError> {
    walk(dir, max_bytes, None)
}

/// A hasher that feeds the directory digest and, when asked, one file's own digest.
struct Tee<'a> {
    all: &'a mut sha2::Sha256,
    one: Option<&'a mut sha2::Sha256>,
}

impl std::io::Write for Tee<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        use sha2::Digest;
        self.all.update(bytes);
        if let Some(one) = self.one.as_deref_mut() {
            one.update(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn walk(
    dir: &Path,
    max_bytes: u64,
    mut files: Option<&mut Vec<PluginFile>>,
) -> Result<String, PluginDigestError> {
    use sha2::{Digest, Sha256};
    let mut entries = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        let unreadable_dir = |source| PluginDigestError::Read {
            path: current.clone(),
            source,
        };
        let read = std::fs::read_dir(&current).map_err(unreadable_dir)?;
        for entry in read {
            let entry = entry.map_err(unreadable_dir)?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|source| PluginDigestError::Read {
                    path: path.clone(),
                    source,
                })?;
            if kind.is_dir() {
                pending.push(path);
            } else {
                entries.push((path, kind.is_symlink()));
            }
            if entries.len() > DIGEST_MAX_FILES {
                return Err(PluginDigestError::TooManyFiles {
                    dir: dir.to_path_buf(),
                });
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
        let too_large = || PluginDigestError::TooLarge {
            dir: dir.to_path_buf(),
            max_bytes,
        };
        let unreadable = |source| PluginDigestError::Read {
            path: path.clone(),
            source,
        };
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
            if let Some(files) = files.as_deref_mut() {
                files.push(PluginFile {
                    path: relative,
                    size: target.len() as u64,
                    sha256: Sha256::digest(&target).into(),
                    symlink: true,
                });
            }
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
        let mut own = files.is_some().then(Sha256::new);
        let mut tee = Tee {
            all: &mut hasher,
            one: own.as_mut(),
        };
        let read = std::io::copy(&mut std::io::Read::take(&mut file, length), &mut tee)
            .map_err(unreadable)?;
        if read != length || std::io::Read::read(&mut file, &mut [0u8; 1]).map_err(unreadable)? != 0
        {
            return Err(PluginDigestError::Changed { path });
        }
        if let (Some(files), Some(own)) = (files.as_deref_mut(), own) {
            files.push(PluginFile {
                path: relative,
                size: length,
                sha256: own.finalize().into(),
                symlink: false,
            });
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
        assert!(
            matches!(refused, PluginDigestError::TooLarge { max_bytes: 9, .. }),
            "{refused}"
        );
        assert!(
            refused.to_string().ends_with("is larger than 9 bytes"),
            "{refused}"
        );
    }

    /// HS2-QJ1YFQ: a missing directory is a typed read error that keeps its I/O kind, so a
    /// caller can tell it from a refused tree.
    #[test]
    fn hs2_qj1yfq_an_unreadable_directory_keeps_its_io_kind() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("absent");
        let error = plugin_digest(&missing).unwrap_err();
        let PluginDigestError::Read { path, source } = &error else {
            panic!("expected a read error, got {error}");
        };
        assert_eq!(path, &missing);
        assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        assert!(
            error
                .to_string()
                .starts_with(&missing.display().to_string())
        );
        assert!(std::error::Error::source(&error).is_some());
    }

    /// HS2-A14SKY: the snapshot's digest is the directory digest, and each file's own
    /// digest is read in the same pass, sorted by path bytes.
    #[test]
    fn hs2_a14sky_snapshot_matches_the_digest_and_lists_every_file() {
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("manifest.toml"), b"id = \"x\"\n").unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        std::fs::write(dir.path().join("bin").join("run"), b"#!").unwrap();
        std::fs::write(dir.path().join("Z"), b"").unwrap();
        let snapshot = plugin_snapshot(dir.path()).unwrap();
        assert_eq!(snapshot.digest, plugin_digest(dir.path()).unwrap());
        let paths: Vec<&str> = snapshot.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["Z", "bin/run", "manifest.toml"]);
        let run = &snapshot.files[1];
        assert_eq!(run.size, 2);
        assert_eq!(run.sha256, <[u8; 32]>::from(Sha256::digest(b"#!")));
        assert!(!run.symlink);
        assert_eq!(snapshot, plugin_snapshot(dir.path()).unwrap(), "repeatable");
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
