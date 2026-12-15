//! The machine's single Job monitor slot (HS2-5TC1GQ). One monitor process serves every
//! watch Job under a machine home. The slot is an advisory lock the monitor holds for its
//! whole life, so the OS frees it when the process dies, however it dies.
//!
//! Stopping is cooperative: a stop request is a small file addressed to one monitor's
//! owner id. No PID is ever signalled, so a recycled PID cannot be hit.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::lock::DirLock;

const LOCK_FILE: &str = ".monitor.lock";
const INFO_FILE: &str = ".monitor.json";
const STOP_FILE: &str = ".monitor.stop";
const MAX_INFO_BYTES: u64 = 4096;
/// HS2-XQ4G12: how long a claim keeps retrying while only status reads hold the lock.
/// A status read holds it for microseconds, so only a steady stream of them reaches this.
const CLAIM_PAST_READS: std::time::Duration = std::time::Duration::from_secs(5);

/// What a running monitor publishes about itself. The PID is diagnostic only.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MonitorInfo {
    /// The lease owner id this monitor uses on every Job, unique per process.
    pub owner: String,
    pub pid: u32,
    pub started_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SlotState {
    /// No monitor is running.
    Free,
    /// A monitor holds the slot. `None` only in the instant before it published itself.
    Held(Option<MonitorInfo>),
}

/// The monitor slot of one machine home.
#[derive(Clone, Debug)]
pub struct MonitorSlot {
    dir: PathBuf,
}

/// Held by the running monitor. Dropping it frees the slot.
#[derive(Debug)]
pub struct MonitorClaim {
    slot: MonitorSlot,
    owner: String,
    _lock: DirLock,
}

impl MonitorSlot {
    pub fn at(machine_home: impl AsRef<Path>) -> Self {
        Self {
            dir: machine_home.as_ref().join("jobs"),
        }
    }

    /// The directory a monitor watches for new Jobs and requests.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Become the machine's monitor. `Ok(None)` means another monitor already is.
    pub fn try_claim(&self, info: &MonitorInfo) -> io::Result<Option<MonitorClaim>> {
        let Some(lock) = self.try_lock_past_reads()? else {
            return Ok(None);
        };
        // A request left for an earlier monitor must not stop this one.
        remove_if_present(&self.dir.join(STOP_FILE))?;
        let bytes = serde_json::to_vec(info)?;
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        temp.write_all(&bytes)?;
        temp.flush()?;
        hotsheet_sync::files::persist(temp, self.dir.join(INFO_FILE))?;
        Ok(Some(MonitorClaim {
            slot: self.clone(),
            owner: info.owner.clone(),
            _lock: lock,
        }))
    }

    /// Whether a monitor is running. Never blocks and never disturbs a running monitor.
    /// HS2-XQ4G12: it reads with a shared hold, which only the monitor's exclusive one
    /// refuses. Under the exclusive hold it took before, a status read racing a start was
    /// itself mistaken for a monitor: by another status read, which then started none,
    /// and by the starting monitor, which then exited, so no monitor ran at all.
    pub fn state(&self) -> io::Result<SlotState> {
        if !self.dir.is_dir() {
            return Ok(SlotState::Free);
        }
        match DirLock::try_acquire_shared(self.lock_file()?)? {
            Some(_free) => Ok(SlotState::Free),
            None => Ok(SlotState::Held(self.read_info())),
        }
    }

    /// HS2-XQ4G12: the exclusive lock, unless a monitor holds it. A lock that is busy
    /// but grants a shared hold is held only by status reads, which let go at once, so
    /// the claim tries again rather than leave the machine without a monitor.
    fn try_lock_past_reads(&self) -> io::Result<Option<DirLock>> {
        let deadline = std::time::Instant::now() + CLAIM_PAST_READS;
        loop {
            if let Some(lock) = DirLock::try_acquire(self.lock_file()?)? {
                return Ok(Some(lock));
            }
            if DirLock::try_acquire_shared(self.lock_file()?)?.is_none() {
                return Ok(None);
            }
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "status reads kept the Job monitor slot busy",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Ask the monitor with this owner id to stop. Another monitor ignores the request.
    pub fn request_stop(&self, owner: &str) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        temp.write_all(owner.as_bytes())?;
        temp.flush()?;
        hotsheet_sync::files::persist(temp, self.dir.join(STOP_FILE))?;
        Ok(())
    }

    fn stop_requested_for(&self, owner: &str) -> bool {
        fs::read_to_string(self.dir.join(STOP_FILE)).is_ok_and(|text| text.trim() == owner)
    }

    fn lock_file(&self) -> io::Result<fs::File> {
        if !self.dir.is_dir() {
            fs::create_dir_all(&self.dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;
            }
        }
        crate::lock::open_lock_file(&self.dir.join(LOCK_FILE))
    }

    fn read_info(&self) -> Option<MonitorInfo> {
        let file = fs::File::open(self.dir.join(INFO_FILE)).ok()?;
        if file.metadata().ok()?.len() > MAX_INFO_BYTES {
            return None;
        }
        serde_json::from_reader(file).ok()
    }
}

impl MonitorClaim {
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// Whether a stop request addressed to this monitor is waiting.
    pub fn stop_requested(&self) -> bool {
        self.slot.stop_requested_for(&self.owner)
    }

    /// Whether this claim no longer holds the machine's slot (HS2-J8ZVCY): the lock file
    /// it locks was removed, as when the machine home is deleted under the monitor, or
    /// replaced by another. Another monitor can then claim the new lock file, so this one
    /// must stop. An unreadable path is not proof of loss.
    pub fn slot_lost(&self) -> bool {
        #[cfg(windows)]
        {
            self.named_lock_matches() == Some(false)
        }
        #[cfg(not(windows))]
        {
            let path = self.slot.dir.join(LOCK_FILE);
            match fs::metadata(&path) {
                Err(error) => error.kind() == io::ErrorKind::NotFound,
                #[cfg(unix)]
                Ok(named) => {
                    use std::os::unix::fs::MetadataExt;
                    self._lock
                        .file()
                        .metadata()
                        .is_ok_and(|held| (held.dev(), held.ino()) != (named.dev(), named.ino()))
                }
                #[cfg(not(unix))]
                Ok(_) => false,
            }
        }
    }

    /// HS2-H0CK0R: Windows can remove the name while the old lock handle is still live.
    /// A missing name proves loss; an unreadable name or identity leaves ownership unknown.
    #[cfg(windows)]
    fn named_lock_matches(&self) -> Option<bool> {
        use std::os::windows::io::AsRawHandle;

        use crate::root_watch_windows::handle_identity;

        let named = match fs::File::open(self.slot.dir.join(LOCK_FILE)) {
            Ok(named) => named,
            Err(error) => return (error.kind() == io::ErrorKind::NotFound).then_some(false),
        };
        let held = handle_identity(self._lock.file().as_raw_handle())?;
        let named = handle_identity(named.as_raw_handle())?;
        Some(held == named)
    }
}

impl Drop for MonitorClaim {
    fn drop(&mut self) {
        // HS2-J8ZVCY: a lost slot's files may belong to a newer monitor; leave them.
        // HS2-H0CK0R: Windows cleanup needs a proven match even when a read is refused.
        #[cfg(windows)]
        let owns_slot = self.named_lock_matches() == Some(true);
        #[cfg(not(windows))]
        let owns_slot = !self.slot_lost();
        if !owns_slot {
            return;
        }
        // Clean up under the held lock. HS2-16SZF4 tracks concurrent name replacement.
        let _ = remove_if_present(&self.slot.dir.join(INFO_FILE));
        let _ = remove_if_present(&self.slot.dir.join(STOP_FILE));
    }
}

/// Make sure the machine's monitor runs: report the running one, or call `spawn` (which
/// starts a detached `hotsheet-cli job monitor`) and wait until it has published itself.
/// The flag says whether this call started it. Safe to race: every caller ends up naming
/// the one monitor that holds the slot.
pub fn ensure_monitor_running(
    slot: &MonitorSlot,
    spawn: impl FnOnce() -> io::Result<()>,
    timeout: std::time::Duration,
) -> io::Result<(MonitorInfo, bool)> {
    if let SlotState::Held(Some(info)) = slot.state()? {
        return Ok((info, false));
    }
    // HS2-R49D43: a monitor that was killed leaves its info behind. The new one takes the
    // lock a moment before it replaces that info, and in between the slot read as held
    // by the dead monitor, so the start reported the dead monitor as the one it started.
    // HS2-XQ4G12: the info is read before the slot is seen free, so it can only be a
    // monitor's that has gone. Read after, it could be a monitor another start launched
    // in between, which this start then waited past until it timed out.
    let previous = slot.read_info();
    let started = slot.state()? == SlotState::Free;
    let stale = if started { previous } else { None };
    if started {
        spawn()?;
    }
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if let SlotState::Held(Some(info)) = slot.state()?
            && stale.as_ref() != Some(&info)
        {
            return Ok((info, started));
        }
        if std::time::Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the Job monitor did not start",
            ));
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_j8zvcy_a_claim_knows_when_its_slot_is_removed_or_replaced() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        let first = slot.try_claim(&info("monitor:first")).unwrap().unwrap();
        assert!(!first.slot_lost());

        // The machine home goes under the running monitor.
        fs::remove_dir_all(slot.dir()).unwrap();
        assert!(first.slot_lost());

        // A new monitor claims the recreated slot; the old claim still sees the loss, and
        // giving it up leaves the new monitor's published info and slot alone.
        let second = slot.try_claim(&info("monitor:second")).unwrap().unwrap();
        assert!(first.slot_lost());
        assert!(!second.slot_lost());
        slot.request_stop(second.owner()).unwrap();
        drop(first);
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor:second")))
        );
        assert!(second.stop_requested());
        drop(second);
        assert_eq!(slot.state().unwrap(), SlotState::Free);
        assert!(slot.read_info().is_none());
        assert!(!slot.stop_requested_for("monitor:second"));
    }

    #[cfg(windows)]
    #[test]
    fn hs2_h0ck0r_an_unknown_named_lock_does_not_authorize_cleanup() {
        use std::os::windows::fs::OpenOptionsExt;

        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        let claim = slot.try_claim(&info("monitor:first")).unwrap().unwrap();
        fs::remove_dir_all(slot.dir()).unwrap();
        fs::create_dir(slot.dir()).unwrap();

        let lock_path = slot.dir().join(LOCK_FILE);
        let replacement = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&lock_path)
            .unwrap();
        let error = fs::File::open(&lock_path).unwrap_err();
        assert_ne!(error.kind(), io::ErrorKind::NotFound);
        fs::write(
            slot.dir().join(INFO_FILE),
            serde_json::to_vec(&info("monitor:second")).unwrap(),
        )
        .unwrap();
        slot.request_stop("monitor:second").unwrap();

        assert_eq!(claim.named_lock_matches(), None);
        assert!(!claim.slot_lost());
        drop(claim);
        assert_eq!(slot.read_info(), Some(info("monitor:second")));
        assert!(slot.stop_requested_for("monitor:second"));
        drop(replacement);
    }

    fn info(owner: &str) -> MonitorInfo {
        MonitorInfo {
            owner: owner.into(),
            pid: 7,
            started_ms: 1,
        }
    }

    #[test]
    fn only_one_claim_is_held_and_dropping_it_frees_the_slot() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        assert_eq!(slot.state().unwrap(), SlotState::Free);
        assert!(
            !home.path().join("jobs").exists(),
            "a status read creates nothing"
        );

        let first = slot.try_claim(&info("monitor-a")).unwrap().unwrap();
        assert!(slot.try_claim(&info("monitor-b")).unwrap().is_none());
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor-a")))
        );
        assert_eq!(first.owner(), "monitor-a");

        drop(first);
        assert_eq!(slot.state().unwrap(), SlotState::Free);
        assert!(!slot.dir().join(INFO_FILE).exists());
        let second = slot.try_claim(&info("monitor-b")).unwrap().unwrap();
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor-b")))
        );
        drop(second);
    }

    #[test]
    fn a_stop_request_reaches_only_the_monitor_it_names() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        let claim = slot.try_claim(&info("monitor-a")).unwrap().unwrap();
        assert!(!claim.stop_requested());
        slot.request_stop("monitor-z").unwrap();
        assert!(!claim.stop_requested());
        slot.request_stop("monitor-a").unwrap();
        assert!(claim.stop_requested());
        // Repeating the request changes nothing.
        slot.request_stop("monitor-a").unwrap();
        assert!(claim.stop_requested());
        drop(claim);
        assert!(!slot.dir().join(STOP_FILE).exists());
    }

    #[test]
    fn a_stale_stop_request_does_not_stop_the_next_monitor() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        // Left behind by a stop that raced a monitor which had already exited.
        slot.request_stop("monitor-b").unwrap();
        let claim = slot.try_claim(&info("monitor-b")).unwrap().unwrap();
        assert!(!claim.stop_requested());
    }

    /// HS2-R49D43: a killed monitor's info is still on disk when the next one takes the
    /// lock; the start waits for the new monitor's own info rather than reporting the dead
    /// one as started.
    #[test]
    fn a_start_after_a_killed_monitor_reports_the_new_monitor() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        // What `kill -9` leaves: the info file, and no lock holder.
        let claim = slot.try_claim(&info("monitor-dead")).unwrap().unwrap();
        let left = fs::read(slot.dir().join(INFO_FILE)).unwrap();
        drop(claim);
        fs::write(slot.dir().join(INFO_FILE), left).unwrap();
        assert_eq!(slot.state().unwrap(), SlotState::Free);

        let (release, released) = std::sync::mpsc::channel::<()>();
        let (locked, is_locked) = std::sync::mpsc::channel::<()>();
        let spawned = slot.clone();
        let monitor = std::sync::Mutex::new(None);
        let (found, started) = ensure_monitor_running(
            &slot,
            || {
                // The new monitor takes the lock first and writes its info a moment later.
                *monitor.lock().unwrap() = Some(std::thread::spawn(move || {
                    let lock = DirLock::try_acquire(spawned.lock_file().unwrap())
                        .unwrap()
                        .unwrap();
                    locked.send(()).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    let bytes = serde_json::to_vec(&info("monitor-new")).unwrap();
                    fs::write(spawned.dir().join(INFO_FILE), bytes).unwrap();
                    let _ = released.recv();
                    drop(lock);
                }));
                is_locked.recv().unwrap();
                Ok(())
            },
            std::time::Duration::from_secs(10),
        )
        .unwrap();
        assert!(started);
        assert_eq!(found, info("monitor-new"));
        drop(release);
        monitor.lock().unwrap().take().unwrap().join().unwrap();
    }

    /// HS2-XQ4G12: a status read in progress is no monitor. Another status read still
    /// finds the slot free, and a starting monitor waits it out and claims the slot,
    /// rather than leaving as though another monitor served the machine.
    #[test]
    fn hs2_xq4g12_a_status_read_in_progress_is_not_a_monitor() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        assert_eq!(slot.state().unwrap(), SlotState::Free);
        // What `state()` holds while it reads.
        let reading = DirLock::try_acquire_shared(slot.lock_file().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(slot.state().unwrap(), SlotState::Free);

        let claiming = slot.clone();
        let (claimed, is_claimed) = std::sync::mpsc::channel();
        let monitor = std::thread::spawn(move || {
            let claim = claiming.try_claim(&info("monitor-a")).unwrap();
            claimed.send(claim.is_some()).unwrap();
            claim
        });
        // The claim waits while the read holds the lock, and succeeds once it lets go.
        assert!(
            is_claimed
                .recv_timeout(std::time::Duration::from_millis(100))
                .is_err(),
            "the claim gave up or took the lock under a status read"
        );
        drop(reading);
        assert!(is_claimed.recv().unwrap(), "the claim was turned away");
        let claim = monitor.join().unwrap().unwrap();
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor-a")))
        );
        // A real monitor still turns the next claim away at once.
        assert!(slot.try_claim(&info("monitor-b")).unwrap().is_none());
        drop(claim);
        assert_eq!(slot.state().unwrap(), SlotState::Free);
    }

    #[test]
    fn an_unreadable_info_file_still_reports_the_slot_as_held() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        let _claim = slot.try_claim(&info("monitor-a")).unwrap().unwrap();
        fs::write(slot.dir().join(INFO_FILE), b"{").unwrap();
        assert_eq!(slot.state().unwrap(), SlotState::Held(None));
    }
}
