//! The checkout-scoped mode of the `tickets` channel (HS2-BR4TFX, docs/40 §40.15).
//!
//! A native client asks for it explicitly with `scope=checkout`, exactly one `checkout` (a plain id
//! registered under exactly that id) and exactly one `client` (its bounded tab id). Anything else
//! that names `scope` fails closed before the upgrade or reply; a connection without `scope` keeps
//! the unscoped protocol.
//!
//! A scoped connection:
//!
//! - receives the mirrored change events of the checkout's own store id (`store:<checkout>`), of
//!   each linked Git store whose recorded identity verifies, and of the machine-wide `store:`
//!   topic. Every other store's events are withheld, even under `store:*`, while the cursor still
//!   advances past them. A remote caller also loses the gated kinds (pairing requests, code-plugin status).
//! - rereads that membership before it delivers or replays any store event, so a relink takes
//!   effect at once and a checkout that is no longer registered ends the connection.
//! - holds the checkout's presence lease under its checkout and client key, so its stores stay
//!   hosted and its repository monitor runs while the project is open.

use std::collections::HashSet;

use hotsheet_ticketing::ProviderIdentity as _;
use hotsheet_ticketing::orchestration::valid_identifier;

use super::{ChannelName, Delta, MustEvent, mirror};
use crate::AppState;

/// The query value that selects the mode.
const MODE: &str = "checkout";
/// The longest tab client id a scope accepts.
pub(crate) const MAX_CLIENT_LEN: usize = 128;

/// A verified checkout scope: the registered checkout and the tab client it serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CheckoutScope {
    pub(crate) checkout: String,
    pub(crate) client: String,
}

/// Why a requested scope was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Malformed, repeated or on another channel (400).
    Invalid(&'static str),
    /// The checkout is not registered under exactly that id (404).
    Unknown,
}

/// The scope a request names, unverified: `Ok(None)` when it names no `scope`.
pub(crate) fn requested(
    channel: ChannelName,
    params: &[(String, String)],
) -> Result<Option<(String, String)>, Refusal> {
    let mut modes = values(params, "scope");
    let Some(mode) = modes.next() else {
        return Ok(None);
    };
    if modes.next().is_some() {
        return Err(Refusal::Invalid("scope is repeated"));
    }
    if mode != MODE {
        return Err(Refusal::Invalid("unknown scope"));
    }
    if channel != ChannelName::Tickets {
        return Err(Refusal::Invalid(
            "a checkout scope is only for the tickets channel",
        ));
    }
    let checkout = single(params, "checkout")?;
    if hotsheet_jobs::validate_checkout_identity(checkout).is_err() {
        return Err(Refusal::Invalid("invalid checkout"));
    }
    let client = single(params, "client")?;
    if client.len() > MAX_CLIENT_LEN || valid_identifier(client).is_err() {
        return Err(Refusal::Invalid("invalid client"));
    }
    Ok(Some((checkout.to_owned(), client.to_owned())))
}

fn values<'a>(params: &'a [(String, String)], key: &'a str) -> impl Iterator<Item = &'a str> {
    params
        .iter()
        .filter(move |(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn single<'a>(params: &'a [(String, String)], key: &'static str) -> Result<&'a str, Refusal> {
    let mut found = values(params, key);
    match (found.next(), found.next()) {
        (Some(value), None) => Ok(value),
        (None, _) => Err(Refusal::Invalid(match key {
            "checkout" => "a checkout scope needs one checkout",
            _ => "a checkout scope needs one client",
        })),
        (Some(_), Some(_)) => Err(Refusal::Invalid(match key {
            "checkout" => "checkout is repeated",
            _ => "client is repeated",
        })),
    }
}

/// The verified scope of a request, `Ok(None)` without one.
pub(crate) async fn scope(
    state: &AppState,
    channel: ChannelName,
    params: &[(String, String)],
) -> Result<Option<CheckoutScope>, Refusal> {
    let Some((checkout, client)) = requested(channel, params)? else {
        return Ok(None);
    };
    if membership(state, &checkout).await.is_none() {
        return Err(Refusal::Unknown);
    }
    Ok(Some(CheckoutScope { checkout, client }))
}

/// The store ids a scoped connection may follow now: the checkout's own id, the machine-wide empty
/// id, and each linked Git store whose recorded identity verifies. `None` when the checkout is no
/// longer registered under exactly that id.
pub(crate) async fn membership(state: &AppState, checkout: &str) -> Option<HashSet<String>> {
    let registry = state.checkout_registry.clone();
    let checkout = checkout.to_owned();
    tokio::task::spawn_blocking(move || {
        let registered = registry.describe(&checkout).ok()?;
        if registered.id != checkout {
            return None;
        }
        let mut stores: HashSet<String> = [String::new(), registered.id.clone()].into();
        for source in registered
            .sources
            .iter()
            .filter(|source| source.is_native_store())
        {
            if registered
                .verified_git_source(&source.connection_id)
                .is_ok()
            {
                stores.insert(source.connection_id.clone());
            }
        }
        Some(stores)
    })
    .await
    .ok()
    .flatten()
}

/// The store a mirrored must-deliver topic names, if it is one.
fn store_of(topic: &str) -> Option<&str> {
    topic.strip_prefix(mirror::STORE_TOPIC_PREFIX)
}

/// Whether `delta` holds any mirrored store event, which needs the membership reread.
pub(crate) fn has_store_events(delta: &Delta) -> bool {
    delta
        .events
        .iter()
        .any(|event| store_of(&event.topic).is_some())
}

/// Keep only the store events `stores` admits and `visible` allows; other events pass unchanged.
pub(crate) fn retain(
    delta: &mut Delta,
    stores: &HashSet<String>,
    mut visible: impl FnMut(&MustEvent) -> bool,
) {
    delta.events.retain(|event| match store_of(&event.topic) {
        Some(store) => stores.contains(store) && visible(event),
        None => true,
    });
}

/// The change kind a mirrored event carries.
pub(crate) fn kind(event: &MustEvent) -> &str {
    event
        .data
        .get("kind")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "checkout_scope_tests.rs"]
mod presence_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn hs2_br4tfx_no_scope_keeps_the_unscoped_protocol() {
        assert_eq!(
            requested(ChannelName::Tickets, &params(&[("checkout", "app")])),
            Ok(None)
        );
        assert_eq!(
            requested(
                ChannelName::Tickets,
                &params(&[("checkout", "app"), ("client", "tab")])
            ),
            Ok(None),
            "a client id alone never opts in"
        );
    }

    #[test]
    fn hs2_br4tfx_a_scope_names_exactly_one_checkout_and_client() {
        assert_eq!(
            requested(
                ChannelName::Tickets,
                &params(&[
                    ("scope", "checkout"),
                    ("checkout", "app-1a2b"),
                    ("client", "tab-9")
                ])
            ),
            Ok(Some(("app-1a2b".to_owned(), "tab-9".to_owned())))
        );
    }

    #[test]
    fn hs2_br4tfx_invalid_or_ambiguous_scopes_fail_closed() {
        let long = "c".repeat(MAX_CLIENT_LEN + 1);
        for (channel, pairs) in [
            (
                ChannelName::Host,
                vec![("scope", "checkout"), ("checkout", "a"), ("client", "t")],
            ),
            (
                ChannelName::Terminal,
                vec![("scope", "checkout"), ("checkout", "a"), ("client", "t")],
            ),
            (
                ChannelName::Tickets,
                vec![("scope", "store"), ("checkout", "a"), ("client", "t")],
            ),
            (
                ChannelName::Tickets,
                vec![("scope", ""), ("checkout", "a"), ("client", "t")],
            ),
            (
                ChannelName::Tickets,
                vec![
                    ("scope", "checkout"),
                    ("scope", "checkout"),
                    ("checkout", "a"),
                    ("client", "t"),
                ],
            ),
            (
                ChannelName::Tickets,
                vec![("scope", "checkout"), ("client", "t")],
            ),
            (
                ChannelName::Tickets,
                vec![("scope", "checkout"), ("checkout", "a")],
            ),
            (
                ChannelName::Tickets,
                vec![
                    ("scope", "checkout"),
                    ("checkout", "a"),
                    ("checkout", "b"),
                    ("client", "t"),
                ],
            ),
            (
                ChannelName::Tickets,
                vec![
                    ("scope", "checkout"),
                    ("checkout", "a"),
                    ("client", "t"),
                    ("client", "u"),
                ],
            ),
            (
                ChannelName::Tickets,
                vec![("scope", "checkout"), ("checkout", "../a"), ("client", "t")],
            ),
            (
                ChannelName::Tickets,
                vec![("scope", "checkout"), ("checkout", ""), ("client", "t")],
            ),
            (
                ChannelName::Tickets,
                vec![("scope", "checkout"), ("checkout", "a"), ("client", "t b")],
            ),
            (
                ChannelName::Tickets,
                vec![("scope", "checkout"), ("checkout", "a"), ("client", "")],
            ),
            (
                ChannelName::Tickets,
                vec![("scope", "checkout"), ("checkout", "a"), ("client", &long)],
            ),
        ] {
            assert!(
                matches!(
                    requested(channel, &params(&pairs)),
                    Err(Refusal::Invalid(_))
                ),
                "{channel:?} {pairs:?}"
            );
        }
    }

    fn event(seq: u64, topic: &str, kind: &str) -> MustEvent {
        MustEvent {
            seq,
            topic: topic.to_owned(),
            data: serde_json::json!({ "kind": kind }),
        }
    }

    #[test]
    fn hs2_br4tfx_only_member_stores_pass_and_private_topics_are_untouched() {
        let mut delta = Delta {
            seq: 6,
            reset: false,
            events: vec![
                event(1, "store:mine", "changed"),
                event(2, "store:other", "changed"),
                event(3, "store:", "drive_updated"),
                event(4, "\0orchestration_run_events:app", "run"),
                event(5, "store:app", "jobs_changed"),
                event(6, "store:", "code_plugins_changed"),
            ],
            latest: Vec::new(),
        };
        assert!(has_store_events(&delta));
        let stores: HashSet<String> = [String::new(), "app".into(), "mine".into()].into();
        retain(&mut delta, &stores, |event| {
            kind(event) != "code_plugins_changed"
        });
        let seqs: Vec<u64> = delta.events.iter().map(|event| event.seq).collect();
        assert_eq!(seqs, [1, 3, 4, 5]);
        assert_eq!(delta.seq, 6, "the cursor still passes withheld events");
        let private = Delta {
            seq: 4,
            reset: false,
            events: vec![event(4, "\0orchestration_run_events:app", "run")],
            latest: Vec::new(),
        };
        assert!(!has_store_events(&private));
    }
}
