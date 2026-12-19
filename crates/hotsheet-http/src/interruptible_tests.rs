//! HS2-PA6DKE / HS2-SMPYAD: interrupting a read the operating system never wakes.
//!
//! [`Deaf`] stands in for a Windows socket whose blocked `recv` ignores a shutdown from
//! another thread: each wait lasts its whole timeout unless data is scheduled, and nothing
//! outside can cut it short. These tests run on every platform.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::sync::mpsc;

use ureq::Timeout;
use ureq::unversioned::transport::LazyBuffers;

use super::*;

/// The bound for "promptly" on a loaded machine: well under any wait below, well over a slice.
const PROMPT: Duration = Duration::from_secs(3);

#[derive(Debug)]
struct Deaf {
    buffers: LazyBuffers,
    /// Each wait's `after`, as asked of this transport.
    waits: Arc<Mutex<Vec<TimeoutDuration>>>,
    /// Bytes become readable at this instant.
    data_at: Option<Instant>,
    /// Report each wait's timeout after this fraction of it (a socket timer firing early).
    early: bool,
    /// Sleep this much longer than each wait asks (a loaded scheduler waking the thread
    /// late, HS2-CFGJTC).
    late: Duration,
}

impl Deaf {
    fn new() -> (Self, Arc<Mutex<Vec<TimeoutDuration>>>) {
        let waits = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                buffers: LazyBuffers::new(64, 64),
                waits: waits.clone(),
                data_at: None,
                early: false,
                late: Duration::ZERO,
            },
            waits,
        )
    }
}

impl Transport for Deaf {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, _amount: usize, _timeout: NextTimeout) -> Result<(), Error> {
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        let timeout = timeout.for_read();
        self.waits.lock().unwrap().push(timeout.after);
        let mut wait = *timeout.after;
        if self.early {
            wait /= 2;
        }
        if let Some(at) = self.data_at {
            let until = at.saturating_duration_since(Instant::now());
            if until <= wait {
                std::thread::sleep(until);
                let input = self.buffers.input_append_buf();
                input[..2].copy_from_slice(b"ok");
                self.buffers.input_appended(2);
                return Ok(true);
            }
        }
        std::thread::sleep(wait + self.late);
        Err(Error::Timeout(timeout.reason))
    }

    fn is_open(&mut self) -> bool {
        true
    }
}

fn next(after: TimeoutDuration, reason: Timeout) -> NextTimeout {
    NextTimeout {
        after,
        reason,
        per_read: None,
        per_write: None,
    }
}

fn sliced(inner: Deaf) -> (Sliced<Deaf>, Arc<AtomicBool>) {
    let flag = Arc::new(AtomicBool::new(false));
    (
        Sliced {
            inner,
            flag: flag.clone(),
        },
        flag,
    )
}

fn assert_all_within_a_slice(waits: &Mutex<Vec<TimeoutDuration>>) {
    let waits = waits.lock().unwrap();
    assert!(!waits.is_empty());
    for wait in waits.iter() {
        assert!(!wait.is_not_happening() && **wait <= SLICE, "{waits:?}");
    }
}

#[test]
fn hs2_pa6dke_an_interrupt_ends_a_wait_the_socket_never_wakes() {
    let (deaf, waits) = Deaf::new();
    let (mut transport, flag) = sliced(deaf);
    let (done, result) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let outcome = transport.await_input(NextTimeout::default());
        let _ = done.send(outcome.map_err(|e| e.to_string()));
        transport
    });
    // Parked well past a slice, with no deadline of its own.
    std::thread::sleep(SLICE * 2);
    assert!(result.try_recv().is_err(), "still waiting");
    let began = Instant::now();
    flag.store(true, Ordering::SeqCst);
    let outcome = result.recv_timeout(PROMPT).expect("the wait ended");
    assert!(
        began.elapsed() <= SLICE + PROMPT / 2,
        "{:?}",
        began.elapsed()
    );
    let error = outcome.expect_err("an interrupt is an error");
    assert!(error.contains("interrupted"), "{error}");
    assert_all_within_a_slice(&waits);

    // Interrupted for good: no more I/O, and the pool must not keep the connection.
    let mut transport = reader.join().unwrap();
    assert!(transport.await_input(NextTimeout::default()).is_err());
    assert!(
        transport
            .transmit_output(0, NextTimeout::default())
            .is_err()
    );
    assert!(!transport.is_open());
}

/// The slicing of one caller's timeout of `length`, whatever the scheduler does
/// (HS2-CFGJTC). The fake socket never wakes early, so the time passed is at least the sum
/// of the waits already made; that makes each check exact rather than a wall-clock bound.
fn assert_slices_fit(waits: &Mutex<Vec<TimeoutDuration>>, length: Duration) {
    assert_all_within_a_slice(waits);
    let waits = waits.lock().unwrap();
    // No extra slices: a late wake-up only spends the caller's time sooner.
    let most = length.as_nanos().div_ceil(SLICE.as_nanos());
    assert!(waits.len() as u128 <= most, "{waits:?}");
    // Each wait is clamped to what is left, so the waits never add up to more than the
    // caller's length (a whole last slice would).
    let mut spent = Duration::ZERO;
    for wait in waits.iter() {
        assert!(**wait <= length.saturating_sub(spent), "{waits:?}");
        spent += **wait;
    }
}

/// Wait out a caller's timeout of two and a half slices on a socket that wakes `late`.
fn wait_out_a_callers_timeout(late: Duration) {
    let (mut deaf, waits) = Deaf::new();
    deaf.late = late;
    let (mut transport, _flag) = sliced(deaf);
    let began = Instant::now();
    let length = SLICE * 2 + SLICE / 2;
    let outcome = transport.await_input(next(TimeoutDuration::Exact(length), Timeout::RecvBody));
    assert!(began.elapsed() >= length, "{:?}", began.elapsed());
    assert!(
        matches!(outcome, Err(Error::Timeout(Timeout::RecvBody))),
        "{outcome:?}"
    );
    assert_slices_fit(&waits, length);
}

#[test]
fn hs2_pa6dke_the_callers_timeout_keeps_its_length_and_reason() {
    wait_out_a_callers_timeout(Duration::ZERO);

    // A per-read limit is applied here and reported as such.
    let (deaf, _) = Deaf::new();
    let (mut transport, _flag) = sliced(deaf);
    let mut timeout = next(TimeoutDuration::NotHappening, Timeout::Global);
    timeout.per_read = Some(TimeoutDuration::Exact(SLICE + SLICE / 2));
    let outcome = transport.await_input(timeout);
    assert!(
        matches!(outcome, Err(Error::Timeout(Timeout::PerRead))),
        "{outcome:?}"
    );

    // A timeout shorter than a slice is one wait of exactly that length.
    let (deaf, waits) = Deaf::new();
    let (mut transport, _flag) = sliced(deaf);
    let short = Duration::from_millis(40);
    let outcome = transport.await_input(next(TimeoutDuration::Exact(short), Timeout::Global));
    assert!(
        matches!(outcome, Err(Error::Timeout(Timeout::Global))),
        "{outcome:?}"
    );
    let first = waits.lock().unwrap()[0];
    assert!(*first <= short, "{first:?}");
}

#[test]
fn hs2_cfgjtc_a_late_wake_up_neither_stretches_nor_adds_slices() {
    // A loaded runner (macOS CI) wakes each wait late, so the caller's time can run out
    // after two whole slices; the slicing must still fit the caller's length.
    wait_out_a_callers_timeout(SLICE / 4);
    wait_out_a_callers_timeout(SLICE / 2);
}

#[test]
fn hs2_pa6dke_a_socket_timer_that_fires_early_does_not_shorten_the_wait() {
    let (mut deaf, _) = Deaf::new();
    deaf.early = true;
    let (mut transport, _flag) = sliced(deaf);
    let began = Instant::now();
    let length = SLICE + SLICE / 2;
    let outcome = transport.await_input(next(TimeoutDuration::Exact(length), Timeout::Global));
    assert!(
        matches!(outcome, Err(Error::Timeout(Timeout::Global))),
        "{outcome:?}"
    );
    assert!(began.elapsed() >= length, "{:?}", began.elapsed());
}

#[test]
fn hs2_pa6dke_data_that_arrives_after_some_slices_is_delivered_whole() {
    let (mut deaf, _) = Deaf::new();
    deaf.data_at = Some(Instant::now() + SLICE * 2 + SLICE / 4);
    let (mut transport, _flag) = sliced(deaf);
    assert!(transport.await_input(NextTimeout::default()).unwrap());
    assert_eq!(transport.buffers().input(), b"ok");
}

/// A loopback server that answers one request with `first\n` and then holds the body open,
/// never writing again; it reports when the client closes the connection.
fn endless_body_server() -> (String, mpsc::Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let (closed, client_closed) = mpsc::channel();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 2 {
            line.clear();
        }
        let mut out = stream;
        out.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nfirst\n")
            .unwrap();
        out.flush().unwrap();
        // Hold the connection open until the client closes it.
        let mut buffer = [0u8; 64];
        while matches!(reader.read(&mut buffer), Ok(read) if read > 0) {}
        let _ = closed.send(());
    });
    (url, client_closed)
}

/// Read the first line of the endless body, then park a read of the next on its own thread.
fn parked_body_read(agent: &Agent, url: &str) -> mpsc::Receiver<Result<usize, io::ErrorKind>> {
    let response = agent.get(url).call().unwrap();
    let mut body = BufReader::new(response.into_body().into_reader());
    let mut line = String::new();
    body.read_line(&mut line).unwrap();
    assert_eq!(line, "first\n");
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || {
        let mut rest = String::new();
        let _ = done.send(body.read_line(&mut rest).map_err(|e| e.kind()));
    });
    std::thread::sleep(SLICE * 2);
    assert!(ended.try_recv().is_err(), "the body read is parked");
    ended
}

#[test]
fn hs2_pa6dke_an_interrupted_agent_ends_a_blocked_body_read_and_refuses_new_requests() {
    let (url, client_closed) = endless_body_server();
    let (agent, interrupter) = build_interruptible(crate::config());
    let ended = parked_body_read(&agent, &url);
    assert!(!interrupter.is_interrupted());
    let began = Instant::now();
    interrupter.interrupt();
    let outcome = ended.recv_timeout(PROMPT).expect("the blocked read ended");
    assert!(began.elapsed() < PROMPT, "{:?}", began.elapsed());
    assert!(matches!(outcome, Ok(0) | Err(_)), "{outcome:?}");
    client_closed
        .recv_timeout(PROMPT)
        .expect("the server saw the client close");
    assert!(interrupter.is_interrupted());
    // Interrupting again is harmless; the agent makes no new connections.
    interrupter.interrupt();
    assert!(agent.get(&url).call().is_err());
}

#[test]
fn hs2_smpyad_the_flag_alone_ends_a_real_blocked_body_read() {
    // What a Windows socket leaves us: the shutdown does not wake the parked `recv`. Set only
    // the flag, with no shutdown at all; the real ureq body read still ends at its next
    // slice, and dropping it closes the connection.
    let (url, client_closed) = endless_body_server();
    let (agent, interrupter) = build_interruptible(crate::config());
    let ended = parked_body_read(&agent, &url);
    let began = Instant::now();
    interrupter.flag.store(true, Ordering::SeqCst);
    let outcome = ended.recv_timeout(PROMPT).expect("the blocked read ended");
    assert!(began.elapsed() < PROMPT, "{:?}", began.elapsed());
    // ureq ends a close-delimited body at an I/O error, so the reader may see its end.
    assert!(matches!(outcome, Ok(0) | Err(_)), "{outcome:?}");
    client_closed
        .recv_timeout(PROMPT)
        .expect("the reader dropped the connection");
}
