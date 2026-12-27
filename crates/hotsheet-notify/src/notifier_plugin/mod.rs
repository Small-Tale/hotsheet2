//! The `notifier` plugin capability (docs/38 §38.10, docs/32 §32.6.1, HS2-MSZSQ8).
//!
//! A notifier's delivery code runs in a separate, runtime-loaded plugin process.
//! [`NotifierHandler`] is the plugin side: the first-party `hs-notifier` executable serves
//! the built-in notifiers with it. [`PluginNotifier`] is the host side: a [`Notifier`]
//! that the dispatcher uses like any other, so rendering, settings resolution, retries,
//! quiet hours and the delivery log stay in the host and behave the same.
//!
//! [`NotifierRoute`] sends the built-ins through the packaged `notifiers` plugin once it is
//! approved (HS2-4JVJEV); without an approved package they deliver in process.
//! [`InstalledNotifiers`] loads approved third-party `notifier` packages from the machine
//! plugin directory (HS2-V9TA0W). Legacy external notifiers keep their one-shot delivery
//! (docs/32 §32.6) for one more release, with a deprecation warning on each load.
//!
//! [`Notifier`]: crate::Notifier

mod client;
mod installed;
mod route;
mod serve;
mod wire;

pub use client::{DELIVER_DEADLINE, PluginNotifier, describe, describe_registered};
pub use installed::InstalledNotifiers;
pub use route::{NotifierRoute, RoutedNotifier};
pub use serve::NotifierHandler;
