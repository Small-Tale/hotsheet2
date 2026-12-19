//! Agents whose blocked reads another thread can end on every platform (HS2-PA6DKE,
//! HS2-SMPYAD).
//!
//! [`ureq::Agent::shutdown`] shuts the agent's sockets down, which wakes a read blocked in
//! another thread on Linux and macOS. On Windows it sends the peer a FIN but leaves a `recv`
//! that is already waiting blocked until the peer writes or closes, so a long-lived stream
//! (a server-sent-event subscription) could keep its reader thread, socket and everything
//! that thread holds for the stream's whole lifetime after its owner gave it up.
//!
//! An agent from [`build_interruptible`] waits for input in slices of at most
//! [`SLICE`], with its [`Interrupter`]'s flag checked between them, so an interrupted read
//! ends within one slice whatever the operating system does on shutdown. A slice that
//! expires is a local socket timeout only: nothing is sent and no bytes are lost, and the
//! caller's own timeouts keep their meaning and reasons. The slicing sits between TCP and
//! TLS, so TLS records are never cut.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ureq::config::ConfigBuilder;
use ureq::typestate::AgentScope;
use ureq::unversioned::transport::time::Duration as TimeoutDuration;
use ureq::unversioned::transport::{
    Buffers, ConnectProxyConnector, ConnectionDetails, Connector, NextTimeout, RustlsConnector,
    TcpConnector, Transport,
};
use ureq::{Agent, Error};

/// The longest an interrupted read keeps waiting before it notices the interrupt.
pub const SLICE: Duration = Duration::from_millis(250);

/// Ends the reads of one interruptible agent from any thread. Clones share one flag.
#[derive(Clone)]
pub struct Interrupter {
    flag: Arc<AtomicBool>,
    agent: Agent,
}

impl std::fmt::Debug for Interrupter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Interrupter")
            .field("interrupted", &self.is_interrupted())
            .finish_non_exhaustive()
    }
}

impl Interrupter {
    /// End every read and write of the agent now and refuse new requests. Shutting the
    /// agent down closes its sockets at once where the platform allows it; a read the
    /// platform leaves blocked ends at its next slice. Idempotent.
    pub fn interrupt(&self) {
        self.flag.store(true, Ordering::SeqCst);
        self.agent.clone().shutdown();
    }

    /// Whether [`Self::interrupt`] was called.
    pub fn is_interrupted(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

/// An agent for `config`, like [`crate::build`], and the handle that interrupts it.
pub fn build_interruptible(config: ConfigBuilder<AgentScope>) -> (Agent, Interrupter) {
    let flag = Arc::new(AtomicBool::new(false));
    let connector =
        ().chain(ConnectProxyConnector::default())
            .chain(TcpConnector::default())
            .chain(SlicedConnector(flag.clone()))
            .chain(RustlsConnector::default());
    let agent = Agent::with_parts(config.build(), connector, crate::LookupResolver);
    let interrupter = Interrupter {
        flag,
        agent: agent.clone(),
    };
    (agent, interrupter)
}

/// Wraps the connection the chain made so far (TCP, or a proxy tunnel) in [`Sliced`].
#[derive(Debug)]
struct SlicedConnector(Arc<AtomicBool>);

impl<In: Transport> Connector<In> for SlicedConnector {
    type Out = Sliced<In>;

    fn connect(
        &self,
        _details: &ConnectionDetails,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, Error> {
        if self.0.load(Ordering::SeqCst) {
            return Err(interrupted());
        }
        Ok(chained.map(|inner| Sliced {
            inner,
            flag: self.0.clone(),
        }))
    }
}

fn interrupted() -> Error {
    Error::Io(io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "the connection was interrupted",
    ))
}

/// A transport whose waits for input are cut into [`SLICE`]s, ending once its flag is set.
#[derive(Debug)]
pub(crate) struct Sliced<T> {
    pub(crate) inner: T,
    pub(crate) flag: Arc<AtomicBool>,
}

impl<T: Transport> Transport for Sliced<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        if self.flag.load(Ordering::SeqCst) {
            return Err(interrupted());
        }
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        // This layer performs the waiting, so it applies the per-read limit (`for_read`);
        // the inner transport's own `for_read` then finds nothing lower to cap.
        let timeout = timeout.for_read();
        let started = Instant::now();
        loop {
            if self.flag.load(Ordering::SeqCst) {
                return Err(interrupted());
            }
            let remaining = match timeout.after {
                TimeoutDuration::NotHappening => None,
                TimeoutDuration::Exact(after) => Some(after.saturating_sub(started.elapsed())),
            };
            if remaining.is_some_and(|left| left.is_zero()) {
                return Err(Error::Timeout(timeout.reason));
            }
            let mut slice = timeout;
            slice.after = TimeoutDuration::Exact(remaining.map_or(SLICE, |left| left.min(SLICE)));
            match self.inner.await_input(slice) {
                // A slice, or the caller's last stretch, ran out: the top of the loop ends
                // the wait with the caller's own reason once its time is really up, and a
                // socket timer that fired a little early (HS2-QX9QQE) just waits again.
                Err(Error::Timeout(_)) => {}
                Err(Error::Io(error))
                    if matches!(
                        error.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) => {}
                other => return other,
            }
        }
    }

    fn is_open(&mut self) -> bool {
        !self.flag.load(Ordering::SeqCst) && self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

#[cfg(test)]
#[path = "interruptible_tests.rs"]
mod tests;
