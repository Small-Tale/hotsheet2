//! The `notifier` plugin capability (docs/38 §38.10, docs/32 §32.6.1, HS2-MSZSQ8).
//!
//! A notifier's delivery code runs in a separate, runtime-loaded plugin process.
//! [`NotifierHandler`] is the plugin side: the first-party `hs-notifier` executable serves
//! the built-in notifiers with it. [`PluginNotifier`] is the host side: a [`Notifier`]
//! that the dispatcher uses like any other, so rendering, settings resolution, retries,
//! quiet hours and the delivery log stay in the host and behave the same.
//!
//! Nothing routes through this path yet; the built-ins and legacy external notifiers keep
//! their in-process and one-shot delivery until the packaged route lands (HS2-MSZSQ8
//! follow-ups in docs/32 §32.6.1).
//!
//! [`Notifier`]: crate::Notifier

mod client;
mod serve;
mod wire;

pub use client::{DELIVER_DEADLINE, PluginNotifier, describe};
pub use serve::NotifierHandler;
