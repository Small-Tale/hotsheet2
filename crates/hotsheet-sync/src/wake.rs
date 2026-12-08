//! HS2-6YGPF9: producer wake notifications for long-lived local waiters.
//!
//! A `hotsheet_jobs::watch::BackgroundWatcher` is proven live once its stream delivers a probe
//! (HS2-HQJTR6), but a backlog in macOS `fseventsd` can begin after that proof and hold a
//! real change past any bound (HS2-GE6B3K). Writers of the state such a waiter follows
//! therefore also signal it directly. The file-event path stays as it is: this channel is
//! an additional, best-effort wake source and never a replacement.
//!
//! A channel is a private directory, `/tmp/hotsheet2-wake-<euid>/<key>/`, where `<key>`
//! names the canonical directory whose writes it announces. `/tmp` keeps socket paths under
//! the Unix `sun_path` limit, which macOS's per-user temporary directory can exceed (as in
//! `hotsheet-terminals`' broker sockets). Both directories must be real directories owned by
//! the effective user with mode 0700; anything else is refused, never repaired. Each waiter
//! binds its own datagram socket there (mode 0600) for as long as it waits.
//!
//! A writer sends every socket in the channel one non-blocking datagram naming the file it
//! wrote, after the write is durable. Nothing it does can fail or block the write: a missing
//! channel has no waiters, a full socket buffer already holds a wake, and a socket whose
//! waiter is gone (`ECONNREFUSED`) is stale and removed. There is no timer and no polling.
//!
//! Windows has no channel: [`WakeChannel::notify`] does nothing and [`WakeChannel::listen`]
//! reports [`std::io::ErrorKind::Unsupported`], so waiters rely on `ReadDirectoryChangesW`,
//! which the kernel delivers per handle without a shared daemon that can fall behind.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The longest message: one file name.
pub const MAX_MESSAGE: usize = 255;

/// Where a writer announces its writes to one directory's waiters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WakeChannel {
    base: PathBuf,
    directory: PathBuf,
}

/// What one [`WakeChannel::notify`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NotifyReport {
    /// Sockets that accepted the datagram (or already held a queued wake).
    pub delivered: usize,
    /// Stale sockets, whose waiter is gone, removed.
    pub pruned: usize,
}

impl WakeChannel {
    /// The channel announcing writes to `identity` (a directory), in the per-user base.
    pub fn for_path(identity: &Path) -> Self {
        Self::in_base(&default_base(), identity)
    }

    /// [`Self::for_path`] in an explicit base directory, so tests never touch the real one.
    pub fn in_base(base: &Path, identity: &Path) -> Self {
        let identity = crate::paths::canonicalize(identity).unwrap_or_else(|_| identity.to_owned());
        let key = format!(
            "{:x}",
            Sha256::digest(identity.to_string_lossy().as_bytes())
        );
        Self {
            base: base.to_owned(),
            directory: base.join(&key[..16]),
        }
    }

    /// The channel's directory, which holds one socket per listening waiter.
    pub fn directory(&self) -> &Path {
        &self.directory
    }
}

/// A file name a message may carry: no separators, never `.` or `..`.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_MESSAGE
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
}

#[cfg(unix)]
fn default_base() -> PathBuf {
    // SAFETY: geteuid takes no pointers and has no preconditions.
    PathBuf::from(format!("/tmp/hotsheet2-wake-{}", unsafe {
        libc::geteuid()
    }))
}

#[cfg(not(unix))]
fn default_base() -> PathBuf {
    std::env::temp_dir().join("hotsheet2-wake")
}

#[cfg(unix)]
pub use unix::WakeListener;

#[cfg(unix)]
mod unix {
    use super::{MAX_MESSAGE, NotifyReport, WakeChannel, valid_name};
    use std::fs;
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
    use std::os::unix::net::UnixDatagram;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;

    fn user_id() -> u32 {
        // SAFETY: geteuid takes no pointers and has no preconditions.
        unsafe { libc::geteuid() }
    }

    /// A real directory, owned by the effective user, that no one else can enter.
    fn private_directory(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok_and(|metadata| private(&metadata))
    }

    fn private(metadata: &fs::Metadata) -> bool {
        metadata.is_dir() && metadata.uid() == user_id() && metadata.mode() & 0o777 == 0o700
    }

    fn ensure_private_directory(path: &Path) -> io::Result<()> {
        match fs::DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        // HS2-PDQFW9: another waiter's prune or departure removes an empty channel, so the
        // directory can vanish right after it was created or found. Report that as
        // `NotFound`, which the caller retries, rather than as an unsafe directory.
        if private(&fs::symlink_metadata(path)?) {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "wake directory {} must be a real directory owned by the current user with mode 0700",
                    path.display()
                ),
            ))
        }
    }

    impl WakeChannel {
        /// Wake every waiter listening on this channel with `name`, the file just written.
        /// Best-effort and non-blocking: it never fails, and an invalid name, a missing or
        /// unsafe channel, or a full socket only means fewer deliveries.
        pub fn notify(&self, name: &str) -> NotifyReport {
            let mut report = NotifyReport::default();
            if !valid_name(name) || !private_directory(&self.base) {
                return report;
            }
            if !private_directory(&self.directory) {
                return report;
            }
            let Ok(entries) = fs::read_dir(&self.directory) else {
                return report;
            };
            let Ok(sender) = UnixDatagram::unbound() else {
                return report;
            };
            if sender.set_nonblocking(true).is_err() {
                return report;
            }
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|kind| kind.is_socket()) {
                    continue;
                }
                let path = entry.path();
                match sender.send_to(name.as_bytes(), &path) {
                    Ok(_) => report.delivered += 1,
                    Err(error) if queued(&error) => report.delivered += 1,
                    // No socket is bound to this path any more: its waiter exited without
                    // removing it (SIGKILL). A bound socket never refuses, so this is stale.
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                        ) =>
                    {
                        if fs::remove_file(&path).is_ok() {
                            report.pruned += 1;
                        }
                    }
                    Err(_) => {}
                }
            }
            report
        }

        /// Listen for this channel's notifications until the listener is dropped. `handler`
        /// runs on the listener's own thread with each valid file name. Bind before the
        /// first read of the state, as a file watcher subscribes first, so no write is
        /// missed between them.
        pub fn listen<F>(&self, handler: F) -> io::Result<WakeListener>
        where
            F: FnMut(&str) + Send + 'static,
        {
            ensure_private_directory(&self.base)?;
            prune_departed(&self.base);
            let mut attempts = 0;
            let (socket, path) = loop {
                // HS2-PDQFW9: until this waiter's socket is in it, the channel is empty, and
                // any other waiter starting up (`prune_departed`) or leaving removes it. That
                // race is retried; failing left the waiter without this channel's wakes.
                let bound = ensure_private_directory(&self.directory).and_then(|()| {
                    let path = self.directory.join(format!(
                        "{}-{}.sock",
                        std::process::id(),
                        ulid::Ulid::new().to_string().to_ascii_lowercase()
                    ));
                    UnixDatagram::bind(&path).map(|socket| (socket, path))
                });
                match bound {
                    Ok(bound) => break bound,
                    Err(error) if channel_vanished(&error) && attempts < CHANNEL_ATTEMPTS => {
                        attempts += 1;
                    }
                    Err(error) => return Err(error),
                }
            };
            let stop = Arc::new(AtomicBool::new(false));
            let started = fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .and_then(|()| socket.try_clone())
                .and_then(|receiver| {
                    let stop = stop.clone();
                    std::thread::Builder::new()
                        .name("hotsheet-wake".into())
                        .spawn(move || receive(&receiver, &stop, handler))
                });
            match started {
                Ok(thread) => Ok(WakeListener {
                    channel: self.directory.clone(),
                    path,
                    socket,
                    stop,
                    thread: Some(thread),
                }),
                Err(error) => {
                    let _ = fs::remove_file(&path); // best-effort cleanup
                    Err(error)
                }
            }
        }
    }

    /// How often [`WakeChannel::listen`] recreates a channel removed while it was binding.
    /// Each retry needs another waiter to empty the channel in that instant, so the bound
    /// is reached only if something keeps removing it.
    const CHANNEL_ATTEMPTS: u32 = 64;

    /// The channel directory was removed while a waiter was binding in it: `ENOENT`, or
    /// `EINVAL` on macOS when the directory goes during the bind itself.
    fn channel_vanished(error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::EINVAL)
    }

    /// Whether a process with this id exists (possibly another user's).
    fn process_exists(pid: u32) -> bool {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        // SAFETY: signal 0 only checks that the process exists; nothing is delivered.
        let signalled = unsafe { libc::kill(pid, 0) } == 0;
        signalled || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    /// Remove every socket in the base whose binding process is gone (killed before it
    /// could clean up), and every channel left empty, so killed waiters do not accumulate
    /// in `/tmp`. Runs once as a waiter starts listening, never on a timer. A socket is
    /// named for the process that bound it, and descriptors are close-on-exec, so a socket
    /// whose process has exited has no receiver. Best-effort: errors leave things as they are.
    pub(super) fn prune_departed(base: &Path) {
        let Ok(channels) = fs::read_dir(base) else {
            return;
        };
        for channel in channels.flatten() {
            let channel = channel.path();
            if !private_directory(&channel) {
                continue;
            }
            let Ok(sockets) = fs::read_dir(&channel) else {
                continue;
            };
            for socket in sockets.flatten() {
                let departed = socket.file_type().is_ok_and(|kind| kind.is_socket())
                    && socket
                        .file_name()
                        .to_str()
                        .and_then(|name| name.split_once('-'))
                        .and_then(|(pid, _)| pid.parse::<u32>().ok())
                        .is_some_and(|pid| !process_exists(pid));
                if departed {
                    let _ = fs::remove_file(socket.path()); // best-effort cleanup
                }
            }
            // Fails while any waiter's socket remains.
            let _ = fs::remove_dir(&channel);
        }
    }

    /// The socket already holds unread datagrams, so its waiter will wake anyway.
    fn queued(error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::WouldBlock || error.raw_os_error() == Some(libc::ENOBUFS)
    }

    fn receive(socket: &UnixDatagram, stop: &AtomicBool, mut handler: impl FnMut(&str)) {
        // One byte more than the longest message, so a longer one is seen as truncated.
        let mut buffer = [0_u8; MAX_MESSAGE + 1];
        loop {
            match socket.recv(&mut buffer) {
                Ok(length) => {
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    if let Some(name) = std::str::from_utf8(&buffer[..length])
                        .ok()
                        .filter(|name| valid_name(name))
                    {
                        handler(name);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return,
            }
        }
    }

    /// One waiter's socket in a [`WakeChannel`]; dropping it stops listening and removes
    /// the socket, and the channel directory once no other waiter uses it.
    pub struct WakeListener {
        channel: PathBuf,
        path: PathBuf,
        socket: UnixDatagram,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl WakeListener {
        /// This listener's socket.
        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl std::fmt::Debug for WakeListener {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter
                .debug_struct("WakeListener")
                .field("path", &self.path)
                .finish_non_exhaustive()
        }
    }

    impl Drop for WakeListener {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            // Wake the receiving thread so it sees the stop. Any datagram does; a NUL byte
            // is never a valid name. A full buffer wakes it as well.
            let woken = UnixDatagram::unbound().is_ok_and(|sender| {
                sender.set_nonblocking(true).is_ok()
                    && match sender.send_to(&[0], &self.path) {
                        Ok(_) => true,
                        Err(error) => queued(&error),
                    }
            });
            if let Some(thread) = self.thread.take() {
                if woken {
                    let _ = thread.join(); // a panicked worker has nothing left to undo
                } else {
                    // Never hang a waiter's exit: end the receive, and leave the thread.
                    // SAFETY: the descriptor is open and owned by `self.socket`.
                    unsafe { libc::shutdown(self.socket.as_raw_fd(), libc::SHUT_RDWR) };
                }
            }
            let _ = fs::remove_file(&self.path); // best-effort cleanup
            // Fails while another waiter's socket is still there, as it should.
            let _ = fs::remove_dir(&self.channel);
        }
    }
}

#[cfg(not(unix))]
impl WakeChannel {
    /// No channel on this platform: waiters rely on file events alone.
    pub fn notify(&self, name: &str) -> NotifyReport {
        let _ = (valid_name(name), &self.base);
        NotifyReport::default()
    }

    /// No channel on this platform: waiters rely on file events alone.
    pub fn listen<F>(&self, handler: F) -> std::io::Result<WakeListener>
    where
        F: FnMut(&str) + Send + 'static,
    {
        drop(handler);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "producer wake notifications are not available on this platform",
        ))
    }
}

/// No channel on this platform: a listener is never created.
#[cfg(not(unix))]
#[derive(Debug)]
pub struct WakeListener {
    _never: (),
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::sync::mpsc;
    use std::time::Duration;

    /// Only a delivery that never comes fails; nothing here waits for a quiet window.
    const BOUND: Duration = Duration::from_secs(30);

    fn base() -> (tempfile::TempDir, PathBuf, PathBuf) {
        // `/tmp`, as in production, keeps socket paths under the `sun_path` limit.
        let root = tempfile::Builder::new()
            .prefix("hs2-wake-")
            .tempdir_in("/tmp")
            .unwrap();
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let identity = root.path().join("coordination");
        std::fs::create_dir(&identity).unwrap();
        let base = root.path().join("wake");
        (root, base, identity)
    }

    fn listening(channel: &WakeChannel) -> (WakeListener, mpsc::Receiver<String>) {
        let (sender, receiver) = mpsc::channel();
        let listener = channel
            .listen(move |name| {
                let _ = sender.send(name.to_owned());
            })
            .unwrap();
        (listener, receiver)
    }

    #[test]
    fn hs2_6ygpf9_notify_wakes_a_listener_with_the_written_file_name() {
        let (_root, base, identity) = base();
        let channel = WakeChannel::in_base(&base, &identity);
        let (_listener, received) = listening(&channel);
        let report = channel.notify("state.json");
        assert_eq!(
            report,
            NotifyReport {
                delivered: 1,
                pruned: 0
            }
        );
        assert_eq!(received.recv_timeout(BOUND).unwrap(), "state.json");
    }

    #[test]
    fn hs2_6ygpf9_the_channel_is_keyed_by_the_canonical_directory() {
        let (root, base, identity) = base();
        let spelled = root.path().join("coordination/../coordination");
        assert_eq!(
            WakeChannel::in_base(&base, &identity),
            WakeChannel::in_base(&base, &spelled)
        );
        let other = root.path().join("other");
        std::fs::create_dir(&other).unwrap();
        assert_ne!(
            WakeChannel::in_base(&base, &identity),
            WakeChannel::in_base(&base, &other)
        );
        assert!(
            WakeChannel::for_path(&identity)
                .directory()
                .to_string_lossy()
                .starts_with("/tmp/hotsheet2-wake-")
        );
    }

    #[test]
    fn hs2_6ygpf9_notify_without_a_listener_is_harmless() {
        let (_root, base, identity) = base();
        let channel = WakeChannel::in_base(&base, &identity);
        // Neither the base nor the channel exists: nothing to wake and nothing created.
        assert_eq!(channel.notify("state.json"), NotifyReport::default());
        assert!(!base.exists());
        // An emptied channel (its last waiter left) is just as quiet.
        drop(listening(&channel));
        assert!(!channel.directory().exists(), "the last waiter removes it");
        assert_eq!(channel.notify("state.json"), NotifyReport::default());
    }

    #[test]
    fn hs2_6ygpf9_a_stale_socket_is_pruned_and_live_ones_still_wake() {
        let (_root, base, identity) = base();
        let channel = WakeChannel::in_base(&base, &identity);
        let (_live, received) = listening(&channel);
        // A waiter killed before it could clean up leaves a socket nobody receives on.
        let stale = channel.directory().join("1-stale.sock");
        drop(std::os::unix::net::UnixDatagram::bind(&stale).unwrap());
        assert!(stale.exists());
        let report = channel.notify("state.json");
        assert_eq!(
            report,
            NotifyReport {
                delivered: 1,
                pruned: 1
            }
        );
        assert!(!stale.exists());
        assert_eq!(received.recv_timeout(BOUND).unwrap(), "state.json");
        // Files that are not sockets are left alone.
        let note = channel.directory().join("note.sock");
        std::fs::write(&note, b"").unwrap();
        assert_eq!(channel.notify("state.json").delivered, 1);
        assert!(note.exists());
    }

    #[test]
    fn hs2_6ygpf9_every_listener_wakes_and_dropping_one_keeps_the_others() {
        let (_root, base, identity) = base();
        let channel = WakeChannel::in_base(&base, &identity);
        let (first, first_received) = listening(&channel);
        let (_second, second_received) = listening(&channel);
        assert_eq!(channel.notify("ledger.json").delivered, 2);
        assert_eq!(first_received.recv_timeout(BOUND).unwrap(), "ledger.json");
        assert_eq!(second_received.recv_timeout(BOUND).unwrap(), "ledger.json");
        let first_path = first.path().to_owned();
        drop(first);
        assert!(
            !first_path.exists(),
            "a dropped listener removes its socket"
        );
        assert!(channel.directory().is_dir(), "another waiter still uses it");
        assert_eq!(channel.notify("state.json").delivered, 1);
        assert_eq!(second_received.recv_timeout(BOUND).unwrap(), "state.json");
        assert!(first_received.recv_timeout(Duration::ZERO).is_err());
    }

    #[test]
    fn hs2_6ygpf9_repeated_writes_each_wake_and_invalid_messages_are_dropped() {
        let (_root, base, identity) = base();
        let channel = WakeChannel::in_base(&base, &identity);
        let (listener, received) = listening(&channel);
        for name in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "x".repeat(MAX_MESSAGE + 1).as_str(),
        ] {
            assert_eq!(channel.notify(name), NotifyReport::default(), "{name:?}");
        }
        // Raw datagrams bypassing `notify` are validated by the listener too.
        let raw = std::os::unix::net::UnixDatagram::unbound().unwrap();
        raw.send_to(b"../escape", listener.path()).unwrap();
        raw.send_to(&[0xff, 0xfe], listener.path()).unwrap();
        for _ in 0..3 {
            channel.notify("state.json");
        }
        for _ in 0..3 {
            assert_eq!(received.recv_timeout(BOUND).unwrap(), "state.json");
        }
        assert!(received.recv_timeout(Duration::ZERO).is_err());
    }

    #[test]
    fn hs2_6ygpf9_listening_prunes_sockets_of_departed_processes() {
        let (root, base, identity) = base();
        let other = root.path().join("other");
        std::fs::create_dir(&other).unwrap();
        let live_channel = WakeChannel::in_base(&base, &identity);
        let (live, received) = listening(&live_channel);
        // Waiters killed before cleaning up: one beside a live waiter, one alone.
        let mut exited = std::process::Command::new("true").spawn().unwrap();
        let departed = exited.id();
        exited.wait().unwrap();
        let beside = live_channel.directory().join(format!("{departed}-a.sock"));
        drop(std::os::unix::net::UnixDatagram::bind(&beside).unwrap());
        let abandoned = base.join("0000000000000000");
        std::fs::create_dir(&abandoned).unwrap();
        std::fs::set_permissions(&abandoned, std::fs::Permissions::from_mode(0o700)).unwrap();
        drop(
            std::os::unix::net::UnixDatagram::bind(abandoned.join(format!("{departed}-b.sock")))
                .unwrap(),
        );
        let _starting = WakeChannel::in_base(&base, &other).listen(|_| {}).unwrap();
        assert!(!beside.exists(), "the departed waiter's socket is removed");
        assert!(!abandoned.exists(), "its emptied channel is removed");
        assert!(live.path().exists(), "a live waiter is kept");
        assert_eq!(live_channel.notify("state.json").delivered, 1);
        assert_eq!(received.recv_timeout(BOUND).unwrap(), "state.json");
    }

    /// HS2-PDQFW9: another waiter starting up prunes empty channels, so a channel this
    /// waiter just created can vanish before it binds. Listening retries instead of failing,
    /// which had left a waiter without its ticket channel (Linux CI, 1 of 2 listeners).
    #[test]
    fn hs2_pdqfw9_listening_survives_a_concurrent_prune_of_its_new_channel() {
        let (_root, base, identity) = base();
        let channel = WakeChannel::in_base(&base, &identity);
        // Create the base so the pruner has something to sweep from the start.
        drop(listening(&channel));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let pruner = {
            let (base, stop) = (base.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    unix::prune_departed(&base);
                }
            })
        };
        let mut failures = Vec::new();
        for _ in 0..2_000 {
            // Each drop removes the emptied channel, so every listen recreates it.
            match channel.listen(|_| {}) {
                Ok(listener) => drop(listener),
                Err(error) => failures.push(error.to_string()),
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        pruner.join().unwrap();
        failures.sort();
        failures.dedup();
        assert!(failures.is_empty(), "failed: {failures:?}");
    }

    #[test]
    fn hs2_6ygpf9_directories_and_sockets_are_owner_only() {
        let (_root, base, identity) = base();
        let channel = WakeChannel::in_base(&base, &identity);
        let (listener, _received) = listening(&channel);
        for directory in [&base, &channel.directory().to_owned()] {
            assert_eq!(
                std::fs::metadata(directory).unwrap().mode() & 0o777,
                0o700,
                "{}",
                directory.display()
            );
        }
        assert_eq!(
            std::fs::symlink_metadata(listener.path()).unwrap().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn hs2_6ygpf9_an_unsafe_directory_is_refused_and_never_notified() {
        let (_root, base, identity) = base();
        let channel = WakeChannel::in_base(&base, &identity);
        let (listener, received) = listening(&channel);
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = channel.listen(|_| {}).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(channel.notify("state.json"), NotifyReport::default());
        assert!(received.recv_timeout(Duration::ZERO).is_err());
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o700)).unwrap();
        // A symlinked channel is refused as well.
        drop(listener);
        let elsewhere = base.join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, channel.directory()).unwrap();
        assert_eq!(
            channel.listen(|_| {}).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    }
}
