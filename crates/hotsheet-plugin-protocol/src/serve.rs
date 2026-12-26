//! The plugin side of the protocol (docs/38 §38.5–§38.6): answer `$/hello`, then run each
//! request on its own thread so slow calls never block cancels or other calls. Streaming
//! calls send items through [`CallContext::send_item`] before returning. `$/shutdown`
//! is answered after in-flight calls finish; end of input ends the loop the same way.
//!
//! HS2-0M14YS's SDK wraps this loop with typed per-capability traits.

use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::handshake::{self, HandshakeError};
use crate::wire::{Message, MessageReader, Payload, Transport, write_message};
use crate::{PROTOCOL_VERSION, PluginError, SHUTDOWN_METHOD, v1};

/// What a plugin tells the host in its handshake answer.
#[derive(Clone, Debug)]
pub struct ServeOptions {
    /// The plugin's own version.
    pub version: String,
    /// The capabilities it implements; must match its manifest.
    pub capabilities: Vec<v1::Capability>,
    /// Transports it speaks. The host's preference order decides among them.
    pub transports: Vec<Transport>,
}

/// A plugin's request handler.
pub trait Handler: Send + Sync + 'static {
    /// Handles one call. Unknown methods should return [`PluginError::unsupported`].
    fn call(
        &self,
        method: &str,
        request: Payload,
        ctx: &CallContext,
    ) -> Result<Payload, PluginError>;
}

type SharedWriter = Arc<Mutex<Box<dyn Write + Send>>>;

#[derive(Default)]
struct CancelState {
    cancelled: Mutex<bool>,
    changed: Condvar,
    /// HS2-8Q4K4S: callbacks run once when the host cancels the call.
    on_cancel: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
}

impl CancelState {
    fn cancel(&self) {
        *lock(&self.cancelled) = true;
        self.changed.notify_all();
        let callbacks = std::mem::take(&mut *lock(&self.on_cancel));
        for callback in callbacks {
            callback();
        }
    }
}

/// Sends stream items for one call from any thread (HS2-MP8ZRQ). Items sent after the
/// call has returned reach no one: the host has already settled the stream.
#[derive(Clone)]
pub struct ItemSender {
    id: u64,
    transport: Transport,
    out: SharedWriter,
}

impl ItemSender {
    /// Sends one stream item for the call.
    pub fn send_item<T: prost::Message + Serialize>(&self, item: &T) -> io::Result<()> {
        send(
            &self.out,
            self.transport,
            &Message::StreamItem {
                id: self.id,
                payload: Payload::encode(self.transport, item),
            },
        )
    }
}

/// The context of one call: its transport, stream output, cancellation and deadline.
pub struct CallContext {
    id: u64,
    transport: Transport,
    out: SharedWriter,
    cancel: Arc<CancelState>,
    deadline: Option<Instant>,
}

impl CallContext {
    /// The request id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The negotiated transport.
    pub fn transport(&self) -> Transport {
        self.transport
    }

    /// Encodes a reply for this call's transport.
    pub fn reply<T: prost::Message + Serialize>(&self, message: &T) -> Payload {
        Payload::encode(self.transport, message)
    }

    /// Sends one stream item for this call.
    pub fn send_item<T: prost::Message + Serialize>(&self, item: &T) -> io::Result<()> {
        self.item_sender().send_item(item)
    }

    /// A handle that sends this call's stream items from any thread, such as a tool's
    /// reader thread that raises a permission request mid-turn (HS2-MP8ZRQ).
    pub fn item_sender(&self) -> ItemSender {
        ItemSender {
            id: self.id,
            transport: self.transport,
            out: self.out.clone(),
        }
    }

    /// Sends a log line to the host.
    pub fn log(&self, level: &str, message: impl Into<String>) -> io::Result<()> {
        send(
            &self.out,
            self.transport,
            &Message::Log {
                level: level.to_string(),
                message: message.into(),
            },
        )
    }

    /// Whether the host cancelled this call.
    pub fn is_cancelled(&self) -> bool {
        *lock(&self.cancel.cancelled)
    }

    /// Waits up to `timeout` for a cancel, without polling. Returns whether one came.
    pub fn wait_cancelled(&self, timeout: Duration) -> bool {
        let guard = lock(&self.cancel.cancelled);
        let (guard, _) = self
            .cancel
            .changed
            .wait_timeout_while(guard, timeout, |cancelled| !*cancelled)
            .unwrap_or_else(PoisonError::into_inner);
        *guard
    }

    /// Runs `callback` once when the host cancels this call, at once if it already has
    /// (HS2-8Q4K4S). A call blocked in other work, such as a running AI turn, learns of the
    /// cancel without polling. The callback runs on the plugin's input thread, so it must
    /// only signal, never block.
    pub fn on_cancel(&self, callback: impl FnOnce() + Send + 'static) {
        let mut callbacks = lock(&self.cancel.on_cancel);
        if *lock(&self.cancel.cancelled) {
            drop(callbacks);
            callback();
        } else {
            callbacks.push(Box::new(callback));
        }
    }

    /// When the host stops waiting, if it set a deadline.
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn send(out: &SharedWriter, transport: Transport, message: &Message) -> io::Result<()> {
    let mut out = lock(out);
    write_message(&mut *out, transport, message)?;
    out.flush()
}

/// Runs the plugin side until `$/shutdown` or end of input.
pub fn serve(
    input: impl Read,
    output: impl Write + Send + 'static,
    options: &ServeOptions,
    handler: Arc<dyn Handler>,
) -> Result<(), HandshakeError> {
    let mut reader = MessageReader::new(BufReader::new(input), Transport::Json);
    let out: SharedWriter = Arc::new(Mutex::new(Box::new(io::BufWriter::new(output))));
    let hello = handshake::read_hello(&mut reader)?;
    let transport = match handshake::choose(&hello, &options.transports) {
        Ok(transport) => transport,
        Err(error) => {
            handshake::write_hello_ack(&mut *lock(&out), Err(&error))?;
            return Err(HandshakeError::Refused(error));
        }
    };
    let ack = v1::HelloAck {
        protocol_version: PROTOCOL_VERSION,
        transport: transport.name().to_string(),
        plugin: Some(v1::PluginInfo {
            version: options.version.clone(),
        }),
        capabilities: options.capabilities.clone(),
    };
    handshake::write_hello_ack(&mut *lock(&out), Ok(&ack))?;
    reader.set_transport(transport);

    let calls: Arc<Mutex<HashMap<u64, Arc<CancelState>>>> = Arc::default();
    let mut running: Vec<JoinHandle<()>> = Vec::new();
    loop {
        running.retain(|handle| !handle.is_finished());
        let Some(message) = reader.read()? else {
            break;
        };
        match message {
            Message::Request { id, method, .. } if method == SHUTDOWN_METHOD => {
                for handle in running.drain(..) {
                    let _ = handle.join(); // a panicking call already answered `internal`
                }
                send(
                    &out,
                    transport,
                    &Message::Response {
                        id,
                        outcome: Ok(Payload::empty(transport)),
                    },
                )?;
                return Ok(());
            }
            Message::Request {
                id,
                method,
                payload,
                deadline_ms,
            } => {
                let cancel = Arc::new(CancelState::default());
                lock(&calls).insert(id, cancel.clone());
                let ctx = CallContext {
                    id,
                    transport,
                    out: out.clone(),
                    cancel,
                    deadline: (deadline_ms > 0)
                        .then(|| Instant::now() + Duration::from_millis(deadline_ms)),
                };
                let handler = handler.clone();
                let calls = calls.clone();
                running.push(std::thread::spawn(move || {
                    let outcome =
                        catch_unwind(AssertUnwindSafe(|| handler.call(&method, payload, &ctx)))
                            .unwrap_or_else(|_| {
                                Err(PluginError::internal(format!("{method} panicked")))
                            });
                    lock(&calls).remove(&id);
                    // The host may already have gone; nothing else can be done with the error.
                    let _ = send(&ctx.out, transport, &Message::Response { id, outcome });
                }));
            }
            Message::Cancel { id } => {
                let state = lock(&calls).get(&id).cloned();
                if let Some(state) = state {
                    state.cancel();
                }
            }
            // Host-to-plugin answers and logs have no plugin-side consumer in v1.
            Message::Response { .. } | Message::StreamItem { .. } | Message::Log { .. } => {}
        }
    }
    for handle in running {
        let _ = handle.join(); // see above
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn context() -> CallContext {
        CallContext {
            id: 1,
            transport: Transport::Json,
            out: Arc::new(Mutex::new(Box::new(io::sink()))),
            cancel: Arc::default(),
            deadline: None,
        }
    }

    #[test]
    fn hs2_8q4k4s_cancel_callbacks_run_once_and_late_ones_run_at_once() {
        let ctx = context();
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        ctx.on_cancel(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(
            runs.load(Ordering::SeqCst),
            0,
            "nothing runs before a cancel"
        );
        ctx.cancel.cancel();
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        assert!(ctx.is_cancelled());
        // A repeated cancel does not run a callback again.
        ctx.cancel.cancel();
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        // A callback registered after the cancel runs at once.
        let late = runs.clone();
        ctx.on_cancel(move || {
            late.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }
}
