//! The machine's single Job monitor slot (HS2-5TC1GQ). One monitor process serves every
//! watch Job under a machine home. The slot is an advisory lock the monitor holds for its
//! whole life, so the OS frees it when the process dies, however it dies.
//!
//! Stopping is cooperative: a stop request is a small file addressed to one monitor's
//! owner id. No PID is ever signalled, so a recycled PID cannot be hit.
//!
//! HS2-P2YB7T: a monitor's publication is bound to its own generation. Each claim holds
//! a second lock on a file whose name no other claim uses, and publishes a record that
//! names that file and the identity of the slot lock file it holds. A reader trusts the
//! record only while that generation lock is still held and the slot lock it probed is
//! the one the record names, so the instant between a successor's lock and its
//! publication reads as unpublished rather than as the monitor that left. A departing
//! claim removes only names no other claim can use, so it cannot take a successor's
//! record or stop request with it.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::lock::{DirLock, file_identity};

const LOCK_FILE: &str = ".monitor.lock";
/// The details an earlier version reads, and the only ones it writes.
const INFO_FILE: &str = ".monitor.json";
/// HS2-P2YB7T: the generation-bound publication.
const RECORD_FILE: &str = ".monitor.current.json";
/// The stop request an earlier version reads and writes; it names one owner.
const STOP_FILE: &str = ".monitor.stop";
/// HS2-P2YB7T: owner-addressed stop requests, one name per owner.
const STOP_PREFIX: &str = ".monitor.stop.";
/// HS2-P2YB7T: a claim's generation file is `.monitor.<random>.live`.
const GENERATION_PREFIX: &str = ".monitor.";
const GENERATION_SUFFIX: &str = ".live";
const GENERATION_RANDOM: usize = 16;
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

/// HS2-P2YB7T: a publication bound to one claim: the name of the generation file the
/// claim keeps locked and the identity of the slot lock file it holds.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Publication {
    generation: String,
    lock: (u64, u64),
    monitor: MonitorInfo,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SlotState {
    /// No monitor is running.
    Free,
    /// A monitor holds the slot. `None` until the monitor holding it has published
    /// itself, however long an earlier monitor's details stay on disk.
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
    generation: String,
    // Field order is drop order: the generation goes before the slot lock it belongs to.
    _generation: DirLock,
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
        let identity = file_identity(lock.file())
            .ok_or_else(|| io::Error::other("cannot identify the Job monitor slot lock file"))?;
        // Nothing can address this monitor before it publishes, so every request left
        // here was for an earlier monitor and must not stop this one, and every
        // generation whose lock is free belongs to a monitor that has gone.
        remove_if_present(&self.dir.join(STOP_FILE))?;
        self.prune_departed()?;
        let (generation, generation_lock) = self.new_generation()?;
        let record = Publication {
            generation: generation.clone(),
            lock: identity,
            monitor: info.clone(),
        };
        // The bound record first, then the copy an earlier version reads, so an earlier
        // version's details are never newer than a record this version left unfinished.
        self.write_atomically(RECORD_FILE, &serde_json::to_vec(&record)?)?;
        self.write_atomically(INFO_FILE, &serde_json::to_vec(info)?)?;
        Ok(Some(MonitorClaim {
            slot: self.clone(),
            owner: info.owner.clone(),
            generation,
            _generation: generation_lock,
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
        let file = self.lock_file()?;
        // Identified before the probe takes the handle, so it names the very file whose
        // exclusive holder the probe finds.
        let identity = file_identity(&file);
        match DirLock::try_acquire_shared(file)? {
            Some(_free) => Ok(SlotState::Free),
            None => Ok(SlotState::Held(self.published(identity))),
        }
    }

    /// HS2-P2YB7T: the monitor holding the slot lock with this identity, once it has
    /// published itself. A monitor of an earlier version publishes only `INFO_FILE`; its
    /// details count only when there is no bound record at all, or when they are newer
    /// than the last record and name another owner, as when such a monitor started after
    /// one of this version. An unknown identity reads as unpublished.
    fn published(&self, identity: Option<(u64, u64)>) -> Option<MonitorInfo> {
        let record = self.read_record();
        if let (Some((record, _)), Some(identity)) = (&record, identity)
            && record.lock == identity
            && self.generation_live(&record.generation)
        {
            return Some(record.monitor.clone());
        }
        let (legacy, legacy_written) = self.read_legacy()?;
        match record {
            // Only a missing record, never an unreadable one, lets the details through.
            None if fs::symlink_metadata(self.dir.join(RECORD_FILE)).is_ok() => None,
            None => Some(legacy),
            Some((record, record_written)) => (record.monitor.owner != legacy.owner
                && matches!((legacy_written, record_written), (Some(l), Some(r)) if l > r))
            .then_some(legacy),
        }
    }

    /// Whether the claim that created this generation still holds it.
    fn generation_live(&self, generation: &str) -> bool {
        if !is_generation_name(generation) {
            return false;
        }
        // Opened read-only and never created: a missing file is a generation that ended.
        let Ok(file) = fs::File::open(self.dir.join(generation)) else {
            return false;
        };
        matches!(DirLock::try_acquire_shared(file), Ok(None))
    }

    /// HS2-P2YB7T: a fresh generation file, created exclusively under a random name and
    /// locked before any record names it.
    fn new_generation(&self) -> io::Result<(String, DirLock)> {
        let (file, path) = tempfile::Builder::new()
            .prefix(GENERATION_PREFIX)
            .suffix(GENERATION_SUFFIX)
            .rand_bytes(GENERATION_RANDOM)
            .tempfile_in(&self.dir)?
            .keep()
            .map_err(|error| error.error)?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| is_generation_name(name))
            .ok_or_else(|| io::Error::other("unexpected Job monitor generation name"))?
            .to_owned();
        let lock = DirLock::try_acquire(file)?
            .ok_or_else(|| io::Error::other("a new Job monitor generation was busy"))?;
        Ok((name, lock))
    }

    /// Remove the generation files and stop requests of monitors that have gone. Runs
    /// under the held slot lock before publication, so no request can name this monitor
    /// yet. A generation whose lock is still held, an earlier monitor whose lock file was
    /// replaced and which is about to notice, is kept.
    fn prune_departed(&self) -> io::Result<()> {
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with(STOP_PREFIX) {
                remove_if_present(&entry.path())?;
            } else if is_generation_name(&name) {
                let Ok(file) = fs::File::open(entry.path()) else {
                    continue;
                };
                // The probe's hold ends here, before the removal, which Windows needs.
                let departed = matches!(DirLock::try_acquire(file), Ok(Some(_)));
                if departed {
                    remove_if_present(&entry.path())?;
                }
            }
        }
        Ok(())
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
    /// HS2-P2YB7T: the request goes to a file only this owner reads, so a late request
    /// for an earlier monitor cannot replace one the current monitor has yet to act on.
    /// The shared request file is written too, for a monitor of an earlier version.
    pub fn request_stop(&self, owner: &str) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        self.write_atomically(&stop_file_name(owner), owner.as_bytes())?;
        self.write_atomically(STOP_FILE, owner.as_bytes())
    }

    fn stop_requested_for(&self, owner: &str) -> bool {
        let names_owner = |name: &str| {
            fs::read_to_string(self.dir.join(name)).is_ok_and(|text| text.trim() == owner)
        };
        names_owner(&stop_file_name(owner)) || names_owner(STOP_FILE)
    }

    fn write_atomically(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        temp.write_all(bytes)?;
        temp.flush()?;
        hotsheet_sync::files::persist(temp, self.dir.join(name))?;
        Ok(())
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

    /// A small file and when it was last written, if it is readable.
    fn read_small<T: serde::de::DeserializeOwned>(
        &self,
        name: &str,
    ) -> Option<(T, Option<SystemTime>)> {
        let file = fs::File::open(self.dir.join(name)).ok()?;
        let metadata = file.metadata().ok()?;
        if metadata.len() > MAX_INFO_BYTES {
            return None;
        }
        let value = serde_json::from_reader(file).ok()?;
        Some((value, metadata.modified().ok()))
    }

    fn read_record(&self) -> Option<(Publication, Option<SystemTime>)> {
        self.read_small(RECORD_FILE)
    }

    fn read_legacy(&self) -> Option<(MonitorInfo, Option<SystemTime>)> {
        self.read_small(INFO_FILE)
    }

    /// The details the last monitor left for an earlier version's readers, live or not.
    fn read_info(&self) -> Option<MonitorInfo> {
        self.read_legacy().map(|(info, _)| info)
    }
}

/// Whether `name` is a generation file name this module creates.
fn is_generation_name(name: &str) -> bool {
    name.strip_prefix(GENERATION_PREFIX)
        .and_then(|rest| rest.strip_suffix(GENERATION_SUFFIX))
        .is_some_and(|random| {
            random.len() == GENERATION_RANDOM && random.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// HS2-P2YB7T: the stop request file of one owner. A digest keeps any owner id a safe,
/// bounded file name.
fn stop_file_name(owner: &str) -> String {
    use std::fmt::Write as _;

    let digest = Sha256::digest(owner.as_bytes());
    let mut name = String::from(STOP_PREFIX);
    for byte in &digest[..16] {
        let _ = write!(name, "{byte:02x}"); // writing to a String cannot fail
    }
    name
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
        let named = match fs::File::open(self.slot.dir.join(LOCK_FILE)) {
            Ok(named) => named,
            Err(error) => return (error.kind() == io::ErrorKind::NotFound).then_some(false),
        };
        let held = file_identity(self._lock.file())?;
        let named = file_identity(&named)?;
        Some(held == named)
    }
}

impl Drop for MonitorClaim {
    fn drop(&mut self) {
        // HS2-P2YB7T: only names no other claim uses are removed, this claim's own
        // generation file and its own stop request. The shared records stay: a successor
        // may own them by the time a removal by name lands (HS2-16SZF4), whatever an
        // ownership check found just before (HS2-J8ZVCY, HS2-H0CK0R), and a reader already
        // ignores a record whose generation has ended.
        let _ = remove_if_present(&self.slot.dir.join(&self.generation));
        let _ = remove_if_present(&self.slot.dir.join(stop_file_name(&self.owner)));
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
    // HS2-P2YB7T: a held slot names a monitor only once that monitor has published
    // itself, so a successor still between its lock and its record is waited for below
    // rather than reported as the monitor that left.
    if let SlotState::Held(Some(info)) = slot.state()? {
        return Ok((info, false));
    }
    // HS2-R49D43: a monitor that was killed leaves its info behind. The new one takes the
    // lock a moment before it replaces that info, and in between the slot read as held
    // by the dead monitor, so the start reported the dead monitor as the one it started.
    // HS2-XQ4G12: the info is read before the slot is seen free, so it can only be a
    // monitor's that has gone. Read after, it could be a monitor another start launched
    // in between, which this start then waited past until it timed out. HS2-P2YB7T keeps
    // this guard for an earlier version's details, which no generation binds.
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
        // HS2-P2YB7T: its own request file goes with it; the shared records stay inert.
        assert!(!slot.dir().join(stop_file_name("monitor:second")).exists());
        assert_eq!(live_generations(&slot), 0);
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
        assert_eq!(live_generations(&slot), 0);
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
        assert!(!slot.dir().join(stop_file_name("monitor-a")).exists());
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
        // HS2-P2YB7T: the bound record is what this version reads.
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor-a")))
        );
        fs::write(
            slot.dir().join(INFO_FILE),
            serde_json::to_vec(&info("monitor-z")).unwrap(),
        )
        .unwrap();
        fs::write(slot.dir().join(RECORD_FILE), b"{").unwrap();
        assert_eq!(slot.state().unwrap(), SlotState::Held(None));
    }

    /// How many generation files are in the slot directory.
    fn live_generations(slot: &MonitorSlot) -> usize {
        fs::read_dir(slot.dir())
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_str()
                    .is_some_and(is_generation_name)
            })
            .count()
    }

    /// What a monitor killed outright leaves: its records and an unlocked generation file.
    /// Dropping the claim frees the locks as the OS does on death; the generation file it
    /// removed is put back, as nothing would have removed it.
    fn kill(claim: MonitorClaim) {
        let generation = claim.slot.dir.join(&claim.generation);
        drop(claim);
        fs::write(generation, b"").unwrap();
    }

    /// A successor that holds the slot lock but has not published itself yet.
    fn latch(slot: &MonitorSlot) -> DirLock {
        DirLock::try_acquire(slot.lock_file().unwrap())
            .unwrap()
            .expect("the slot was free")
    }

    /// HS2-P2YB7T: while a successor holds the slot but has not published, the slot reads
    /// as unpublished, whether the monitor before it stopped in order or was killed and
    /// whatever records it left, and a start waits for the successor rather than
    /// reporting the monitor that left.
    #[test]
    fn hs2_p2yb7t_a_successor_before_publication_is_not_the_departed_monitor() {
        for killed in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let slot = MonitorSlot::at(home.path());
            let departed = slot.try_claim(&info("monitor:departed")).unwrap().unwrap();
            if killed {
                kill(departed);
                assert_eq!(live_generations(&slot), 1);
            } else {
                drop(departed);
            }
            assert_eq!(slot.state().unwrap(), SlotState::Free);

            let successor = latch(&slot);
            assert_eq!(
                slot.state().unwrap(),
                SlotState::Held(None),
                "killed={killed}"
            );
            // The departed monitor's record is still on disk, and is not trusted.
            assert!(slot.read_record().is_some());

            // The start sees a held slot, spawns nothing, and waits for publication.
            let publisher = slot.clone();
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let thread = std::thread::spawn(move || {
                wait.recv().unwrap();
                drop(successor);
                publisher
                    .try_claim(&info("monitor:successor"))
                    .unwrap()
                    .unwrap()
            });
            let (found, started) = std::thread::scope(|scope| {
                let start = scope.spawn(|| {
                    ensure_monitor_running(
                        &slot,
                        || panic!("a held slot needs no new monitor"),
                        std::time::Duration::from_secs(10),
                    )
                });
                std::thread::sleep(std::time::Duration::from_millis(100));
                assert!(
                    !start.is_finished(),
                    "the start reported an unpublished slot"
                );
                go.send(()).unwrap();
                start.join().unwrap().unwrap()
            });
            assert_eq!(found, info("monitor:successor"));
            assert!(!started);
            let successor = thread.join().unwrap();
            // The claim pruned the killed monitor's generation.
            assert_eq!(live_generations(&slot), 1);
            drop(successor);
            assert_eq!(live_generations(&slot), 0);
        }
    }

    /// HS2-P2YB7T, HS2-16SZF4: an old claim whose lock name was replaced under the same
    /// directory, and which is still running, is not reported for the successor's lock,
    /// and its later cleanup leaves the successor's record and accepted stop request.
    #[test]
    fn hs2_p2yb7t_an_old_claim_leaves_a_replaced_slot_to_its_successor() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        let old = slot.try_claim(&info("monitor:old")).unwrap().unwrap();
        fs::remove_file(slot.dir().join(LOCK_FILE)).unwrap();
        assert!(old.slot_lost());

        // The successor holds the new lock file and has not published.
        let successor = latch(&slot);
        assert_eq!(slot.state().unwrap(), SlotState::Held(None));
        drop(successor);

        let current = slot.try_claim(&info("monitor:current")).unwrap().unwrap();
        // The old generation is still held, so the claim kept it.
        assert_eq!(live_generations(&slot), 2);
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor:current")))
        );
        slot.request_stop(current.owner()).unwrap();
        // A late stop for the old monitor replaces only the shared request file.
        slot.request_stop(old.owner()).unwrap();
        assert!(current.stop_requested());

        drop(old);
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor:current")))
        );
        assert!(current.stop_requested());
        assert_eq!(live_generations(&slot), 1);
        drop(current);
        assert_eq!(slot.state().unwrap(), SlotState::Free);

        // The next acquisition starts clean: no stale request stops it.
        let next = slot.try_claim(&info("monitor:next")).unwrap().unwrap();
        assert!(!next.stop_requested());
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor:next")))
        );
    }

    /// HS2-P2YB7T: a request addressed to one monitor stays until that monitor acts on
    /// it, whatever requests for other owners arrive after it.
    #[test]
    fn hs2_p2yb7t_a_late_request_for_another_owner_keeps_the_current_request() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        let claim = slot.try_claim(&info("monitor:current")).unwrap().unwrap();
        slot.request_stop("monitor:current").unwrap();
        slot.request_stop("monitor:departed").unwrap();
        slot.request_stop("monitor:other").unwrap();
        assert!(claim.stop_requested());
        assert!(!slot.stop_requested_for("monitor:never"));
        drop(claim);
        // Requests for owners that never ran are left for the next claim to clear.
        let next = slot.try_claim(&info("monitor:departed")).unwrap().unwrap();
        assert!(!next.stop_requested());
        assert!(!fs::read_dir(slot.dir()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(STOP_PREFIX))
        }));
    }

    /// HS2-P2YB7T: repeated handoffs, orderly and killed, each publish exactly the
    /// current monitor, read as unpublished in between, and leave no generation behind.
    #[test]
    fn hs2_p2yb7t_repeated_handoffs_name_only_the_current_monitor() {
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        let mut previous: Option<String> = None;
        for round in 0..6 {
            let owner = format!("monitor:{round}");
            {
                let successor = latch(&slot);
                assert_eq!(
                    slot.state().unwrap(),
                    SlotState::Held(None),
                    "round {round}"
                );
                drop(successor);
            }
            let claim = slot.try_claim(&info(&owner)).unwrap().unwrap();
            assert_eq!(slot.state().unwrap(), SlotState::Held(Some(info(&owner))));
            assert_eq!(live_generations(&slot), 1, "round {round}");
            if let Some(previous) = &previous {
                slot.request_stop(previous).unwrap();
                assert!(!claim.stop_requested());
            }
            previous = Some(owner);
            if round % 2 == 0 {
                kill(claim);
            } else {
                drop(claim);
            }
            assert_eq!(slot.state().unwrap(), SlotState::Free);
        }
        let last = slot.try_claim(&info("monitor:last")).unwrap().unwrap();
        assert_eq!(live_generations(&slot), 1);
        drop(last);
        assert_eq!(live_generations(&slot), 0);
    }

    /// HS2-P2YB7T: a monitor of an earlier version publishes only `INFO_FILE`. It is
    /// reported when no bound record exists, or when it published after the last bound
    /// record under another owner. A bound record whose monitor died mid-publication
    /// never brings back the details before it.
    #[test]
    fn hs2_p2yb7t_an_earlier_version_monitor_is_still_reported() {
        let set_written = |slot: &MonitorSlot, name: &str, at: SystemTime| {
            fs::OpenOptions::new()
                .write(true)
                .open(slot.dir().join(name))
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        let write_legacy = |slot: &MonitorSlot, owner: &str| {
            fs::write(
                slot.dir().join(INFO_FILE),
                serde_json::to_vec(&info(owner)).unwrap(),
            )
            .unwrap();
        };
        let earlier = SystemTime::now() - std::time::Duration::from_secs(60);

        // No bound record: the earlier version's details are all there is.
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        let lock = latch(&slot);
        write_legacy(&slot, "monitor:legacy");
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor:legacy")))
        );
        drop(lock);

        // An earlier-version monitor that started after one of this version.
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        drop(slot.try_claim(&info("monitor:new")).unwrap().unwrap());
        set_written(&slot, RECORD_FILE, earlier);
        let lock = latch(&slot);
        assert_eq!(slot.state().unwrap(), SlotState::Held(None));
        write_legacy(&slot, "monitor:legacy");
        assert_eq!(
            slot.state().unwrap(),
            SlotState::Held(Some(info("monitor:legacy")))
        );
        drop(lock);

        // A monitor of this version killed between its record and its legacy copy.
        let home = tempfile::tempdir().unwrap();
        let slot = MonitorSlot::at(home.path());
        drop(slot.try_claim(&info("monitor:first")).unwrap().unwrap());
        set_written(&slot, INFO_FILE, earlier);
        kill(slot.try_claim(&info("monitor:second")).unwrap().unwrap());
        write_legacy(&slot, "monitor:first");
        set_written(&slot, INFO_FILE, earlier);
        let lock = latch(&slot);
        assert_eq!(slot.state().unwrap(), SlotState::Held(None));
        drop(lock);
    }

    #[test]
    fn hs2_p2yb7t_only_this_modules_generation_names_are_trusted() {
        assert!(is_generation_name(".monitor.0123456789abcdef.live"));
        assert!(!is_generation_name(".monitor.lock"));
        assert!(!is_generation_name(".monitor.current.json"));
        assert!(!is_generation_name(".monitor.../../x.live"));
        assert!(!is_generation_name(".monitor.0123456789abcde/.live"));
        let name = stop_file_name("monitor:a");
        assert!(name.starts_with(STOP_PREFIX));
        assert_eq!(name.len(), STOP_PREFIX.len() + 32);
        assert_ne!(name, stop_file_name("monitor:b"));
    }
}
