use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use hotsheet_ai_drive::session_push::{PushError, PushReceipt};
use sha2::{Digest, Sha256};

const DIRECTORY: &str = "codex-answer-attempts-v1";
const RESERVED: &[u8] = b"reserved\n";
const CONFIRMED: &[u8] = b"confirmed\n";

#[derive(Debug, thiserror::Error)]
pub(crate) enum ReplyAttemptError {
    #[error("the Codex queue home does not match the asking watch")]
    QueueHomeMismatch,
    #[error("a reply was already attempted for this question")]
    AlreadyAttempted,
    #[error("could not persist the reply attempt: {0}")]
    Storage(#[from] io::Error),
    #[error(transparent)]
    Push(#[from] PushError),
}

/// Only one caller can reserve this session's exact question. Keep the marker while its
/// rollout can be replayed, including after the question clears on native input.
pub(crate) fn send_once(
    home: &Path,
    codex_home: Option<&Path>,
    session: &str,
    item: &str,
    at: &str,
    send: impl FnOnce() -> Result<PushReceipt, PushError>,
) -> Result<PushReceipt, ReplyAttemptError> {
    let path = attempt_path(home, codex_home, session, item, at);
    let directory = home.join(DIRECTORY);
    fs::create_dir_all(&directory)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut marker = match options.open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(ReplyAttemptError::AlreadyAttempted);
        }
        Err(error) => return Err(error.into()),
    };
    marker.write_all(RESERVED)?;
    marker.sync_all()?;
    sync_directory(&directory)?;
    sync_directory(home)?;
    drop(marker);

    match send() {
        Ok(receipt) => {
            if receipt.confirmed
                && let Err(error) = mark_confirmed(&path, &directory)
            {
                // The synced reservation still excludes a second send.
                tracing::warn!(kind = ?error.kind(), "could not record Codex reply confirmation");
            }
            Ok(receipt)
        }
        Err(
            error @ (PushError::Invalid(_) | PushError::Unsupported(_) | PushError::NotStarted(_)),
        ) => {
            // These are rejected before the adapter starts the queue command.
            fs::remove_file(&path)?;
            sync_directory(&directory)?;
            Err(error.into())
        }
        Err(error) => Err(error.into()),
    }
}

fn attempt_path(
    home: &Path,
    codex_home: Option<&Path>,
    session: &str,
    item: &str,
    at: &str,
) -> PathBuf {
    let mut hash = Sha256::new();
    let namespace = codex_home.map_or(&[][..], |path| path.as_os_str().as_encoded_bytes());
    for field in [
        namespace,
        session.as_bytes(),
        item.as_bytes(),
        at.as_bytes(),
    ] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field);
    }
    home.join(DIRECTORY)
        .join(format!("{:x}.attempt", hash.finalize()))
}

fn mark_confirmed(path: &Path, directory: &Path) -> io::Result<()> {
    let mut staged = tempfile::NamedTempFile::new_in(directory)?;
    staged.write_all(CONFIRMED)?;
    staged.as_file().sync_all()?;
    hotsheet_sync::files::persist(staged, path)?;
    sync_directory(directory)
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> {
    fs::File::open(path)?.sync_all()
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt(confirmed: bool) -> PushReceipt {
        PushReceipt {
            mechanism: "codex-queue",
            session_id: None,
            confirmed,
        }
    }

    #[test]
    fn hs2_8hdtgs_a_reserved_or_confirmed_reply_cannot_send_twice() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        for (at, confirmed) in [("first", false), ("later", true)] {
            let path = attempt_path(home, None, "thread", "item/one", at);
            send_once(home, None, "thread", "item/one", at, || {
                assert_eq!(fs::read(&path).unwrap(), RESERVED);
                Ok(receipt(confirmed))
            })
            .unwrap();
            let expected = if confirmed { CONFIRMED } else { RESERVED };
            assert_eq!(fs::read(path).unwrap(), expected);
            assert!(matches!(
                send_once(home, None, "thread", "item/one", at, || panic!(
                    "a duplicate must not dispatch"
                )),
                Err(ReplyAttemptError::AlreadyAttempted)
            ));
        }
        assert!(
            send_once(
                home,
                None,
                "replacement-thread",
                "item/one",
                "first",
                || Ok(receipt(true))
            )
            .is_ok()
        );
    }

    #[test]
    fn hs2_8hdtgs_known_pre_send_refusal_releases_but_ambiguous_failure_retains_the_attempt() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        assert!(matches!(
            send_once(home, None, "thread", "item", "time", || Err(
                PushError::Invalid("synthetic refusal".into())
            )),
            Err(ReplyAttemptError::Push(PushError::Invalid(_)))
        ));
        assert!(!attempt_path(home, None, "thread", "item", "time").exists());
        assert!(matches!(
            send_once(home, None, "thread", "item", "time", || Err(
                PushError::Unreachable("synthetic timeout".into())
            )),
            Err(ReplyAttemptError::Push(PushError::Unreachable(_)))
        ));
        assert!(matches!(
            send_once(home, None, "thread", "item", "time", || panic!(
                "an indeterminate outcome must not retry"
            )),
            Err(ReplyAttemptError::AlreadyAttempted)
        ));
    }

    #[test]
    fn hs2_8hdtgs_unwritable_or_partial_reservation_prevents_dispatch() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let directory = home.join(DIRECTORY);
        fs::write(&directory, "blocks directory creation").unwrap();
        assert!(matches!(
            send_once(home, None, "thread", "item", "time", || panic!(
                "storage failure must not dispatch"
            )),
            Err(ReplyAttemptError::Storage(_))
        ));
        fs::remove_file(&directory).unwrap();
        fs::create_dir(&directory).unwrap();
        fs::write(attempt_path(home, None, "thread", "item", "time"), []).unwrap();
        assert!(matches!(
            send_once(home, None, "thread", "item", "time", || panic!(
                "a partial reservation must not dispatch"
            )),
            Err(ReplyAttemptError::AlreadyAttempted)
        ));
    }

    #[test]
    fn hs2_8hdtgs_concurrent_attempts_share_the_reservation() {
        use std::sync::Barrier;

        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let reserved = Barrier::new(2);
        let finish = Barrier::new(2);
        std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                send_once(home, None, "thread", "item", "time", || {
                    reserved.wait();
                    finish.wait();
                    Ok(receipt(true))
                })
            });
            reserved.wait();
            let second = send_once(home, None, "thread", "item", "time", || Ok(receipt(false)));
            finish.wait();
            assert!(matches!(second, Err(ReplyAttemptError::AlreadyAttempted)));
            assert!(first.join().unwrap().unwrap().confirmed);
        });
    }

    #[test]
    fn hs2_8hdtgs_interruption_before_a_receipt_leaves_the_reservation() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let interrupted = std::panic::catch_unwind(|| {
            send_once(home, None, "thread", "item", "time", || {
                panic!("synthetic interruption")
            })
        });
        assert!(interrupted.is_err());
        assert!(matches!(
            send_once(home, None, "thread", "item", "time", || panic!(
                "an interrupted attempt must not retry"
            )),
            Err(ReplyAttemptError::AlreadyAttempted)
        ));
    }
}
