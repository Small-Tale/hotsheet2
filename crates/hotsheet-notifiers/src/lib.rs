//! Hot Sheet 2's first-party notifier plugin crate (docs/32 §32.6.1, docs/38 §38.10).
//!
//! The provider-specific notifier clients that HS2-PT5ZYX moved out of the host crate
//! `hotsheet-notify`. Each one is a descriptor plus a delivery implementation over an
//! injectable transport:
//!
//! - [`speak`]: the computer's voice;
//! - [`ntfy`]: ntfy push notifications;
//! - [`email`]: SMTP email;
//! - [`webhook`]: a signed generic webhook;
//! - [`slack`] and [`teams`]: incoming webhooks;
//! - [`twilio`]: Twilio SMS.
//!
//! The `hs-notifier` plugin executable serves them over the `notifier` capability, and
//! the host binaries link this crate for the native fallback of docs/32 §32.6.1. A host
//! binary calls [`install`] at startup. That registers the seven with the host's generic
//! built-in registry, so `Registry::live` lists them and wraps each in a `RoutedNotifier`
//! that delivers through the approved `notifiers` package, and in process otherwise.
//! `hotsheet-notify` itself never names a provider (HS2-WXBD02).

pub mod email;
pub mod ntfy;
pub mod slack;
pub mod speak;
pub mod teams;
pub mod testing;
pub mod twilio;
pub mod webhook;

use std::sync::Arc;

use hotsheet_notify::Notifier;
use hotsheet_notify::registry::register_builtin;

/// Register the first-party notifiers with the host's built-in registry, in listing order.
/// Idempotent.
pub fn install() {
    register_builtin("speak", || Arc::new(speak::Speak::live()));
    register_builtin("ntfy", || Arc::new(ntfy::Ntfy::live()));
    register_builtin("email", || Arc::new(email::EmailNotifier::live()));
    register_builtin("webhook", || Arc::new(webhook::Webhook::live()));
    register_builtin("slack", || Arc::new(slack::Slack::live()));
    register_builtin("teams", || Arc::new(teams::Teams::live()));
    register_builtin("twilio", || Arc::new(twilio::Twilio::live()));
}

/// Every first-party notifier over its live transport, in listing order, without the
/// packaged route: what `hs-notifier` serves.
pub fn live() -> Vec<Arc<dyn Notifier>> {
    vec![
        Arc::new(speak::Speak::live()),
        Arc::new(ntfy::Ntfy::live()),
        Arc::new(email::EmailNotifier::live()),
        Arc::new(webhook::Webhook::live()),
        Arc::new(slack::Slack::live()),
        Arc::new(teams::Teams::live()),
        Arc::new(twilio::Twilio::live()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_notify::Registry;
    use hotsheet_notify::registry::registered_builtins;

    const IDS: [&str; 7] = [
        "speak", "ntfy", "email", "webhook", "slack", "teams", "twilio",
    ];

    /// HS2-PT5ZYX: `install` registers each first-party notifier under its own id, in the
    /// listing order every registry had before the move, and installing again changes
    /// nothing.
    #[test]
    fn hs2_pt5zyx_install_registers_the_seven_in_listing_order() {
        let ids: Vec<_> = live().iter().map(|n| n.descriptor().id.clone()).collect();
        assert_eq!(ids, IDS);
        install();
        install();
        assert_eq!(registered_builtins(), IDS);
        let home = tempfile::tempdir().unwrap();
        for registry in [
            Registry::live(home.path()),
            Registry::live_routed(home.path(), None),
            Registry::builtin_only(),
        ] {
            let listed: Vec<_> = registry.descriptors().into_iter().map(|d| d.id).collect();
            assert_eq!(listed, IDS);
        }
        let descriptors: Vec<_> = live().iter().map(|n| n.descriptor().clone()).collect();
        assert_eq!(Registry::builtin_only().descriptors(), descriptors);
    }
}
