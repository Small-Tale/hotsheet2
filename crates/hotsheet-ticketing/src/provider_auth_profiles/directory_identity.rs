//! Persisted filesystem identity for native profile bindings (HS2-AA5F0F).

use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DirectoryIdentity {
    volume: u64,
    file: [u8; 16],
    created: Duration,
}

impl DirectoryIdentity {
    #[cfg(unix)]
    pub(super) fn read(path: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;

        let metadata = std::fs::symlink_metadata(path).ok()?;
        if !metadata.is_dir() || metadata.ino() == 0 {
            return None;
        }
        // An inode can be recycled after deletion. Require birth time as well.
        Some(Self {
            volume: metadata.dev(),
            file: u128::from(metadata.ino()).to_le_bytes(),
            created: metadata.created().ok()?.duration_since(UNIX_EPOCH).ok()?,
        })
    }

    #[cfg(windows)]
    pub(super) fn read(path: &Path) -> Option<Self> {
        use std::{
            fs::OpenOptions,
            os::windows::fs::{MetadataExt, OpenOptionsExt},
        };
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_READ_ATTRIBUTES,
        };

        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .ok()?;
        let metadata = file.metadata().ok()?;
        if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
        let id = crate::windows_file_identity::file_id(&file).ok()?;
        if id.FileId.Identifier == [0; 16] {
            return None;
        }
        Some(Self {
            volume: id.VolumeSerialNumber,
            file: id.FileId.Identifier,
            created: metadata.created().ok()?.duration_since(UNIX_EPOCH).ok()?,
        })
    }
}
