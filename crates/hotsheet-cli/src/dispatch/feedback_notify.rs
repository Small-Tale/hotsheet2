//! HS2-XG3RP6: headless parity for human-feedback delivery. A person's note written by
//! `hotsheet-cli edit --note` goes straight to the store, so no server sees it being saved.
//! When a Hot Sheet server is running, the CLI asks it to route the saved note with the same
//! rules as a note saved in the app (`POST /checkouts/{id}/tickets/{id}/notes/{note}/notify`
//! with no `connection_id`), then prints where the note went. Without a server or checkout, it
//! says that no session was notified: the AI reads the note at its next ticket read.

use std::path::Path;

use hotsheet_model::{Status, Ticket, Ulid};
use hotsheet_ticketing::actor::{ActorRole, MutationActor};
use serde_json::Value;

/// Whether a just-written note could notify an AI session: a person wrote it on a Started
/// ticket, or on a Not Started or Backlog one (where the server notifies only the AI whose
/// question it answers, HS2-A1M4KN). The server makes the final decision.
pub(crate) fn may_notify(actor: Option<&MutationActor>, ticket: &Ticket) -> bool {
    actor.is_some_and(|actor| actor.role == ActorRole::Human)
        && matches!(
            ticket.status,
            Status::Started | Status::NotStarted | Status::Backlog
        )
}

/// Ask the running server to route `note_id` and describe the outcome. Every failure is a
/// line of output, never an error: the note is already saved.
pub(crate) fn route_saved_note(store: &Path, cwd: &Path, ticket: &Ticket, note_id: Ulid) -> String {
    let home = hotsheet_plugins::hotsheet_home();
    let Some(checkout) = checkout_id(store, cwd, &home) else {
        return format!(
            "No AI session was notified: run this from a registered checkout of the store so a \
             running Hot Sheet server can route the note. The AI reads it when it next reads {}.",
            ticket.slug
        );
    };
    let server = match hotsheet_cli::external_launch::discover_local_host(
        store,
        &home,
        hotsheet_cli::external_launch::HostScope::Project,
    ) {
        Ok(server) => server,
        Err(_) => {
            return format!(
                "No AI session was notified: no Hot Sheet server is running. The AI reads the \
                 note when it next reads {}.",
                ticket.slug
            );
        }
    };
    let route = format!(
        "checkouts/{}/tickets/{}/notes/{note_id}/notify",
        encode(&checkout),
        encode(&ticket.slug)
    );
    match super::server::server_json_with_body(
        &server,
        "POST",
        &route,
        Some(&serde_json::json!({})),
    ) {
        Ok(delivery) => delivery_line(&ticket.slug, &delivery),
        Err(error) => format!(
            "No AI session was notified ({error:#}). The AI reads the note when it next reads {}.",
            ticket.slug
        ),
    }
}

/// The registered checkout whose root holds `cwd` and links `store`.
fn checkout_id(store: &Path, cwd: &Path, home: &Path) -> Option<String> {
    let root = super::groups::checkout_root_for(store, cwd)?;
    let canonical = |path: &Path| {
        hotsheet_sync::paths::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    };
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
        .list()
        .ok()?
        .into_iter()
        .find(|checkout| canonical(Path::new(&checkout.root)) == canonical(&root))
        .map(|checkout| checkout.id)
}

fn encode(segment: &str) -> String {
    segment
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Why the server picked the session, in the words the app uses (HS2-XG3RP6).
fn reason(route: &str) -> &'static str {
    match route {
        "live_claim" => "the session holding the ticket's claim",
        "asker" => "the AI that asked",
        "last_session" => "the ticket's last session",
        "chosen_primary" => "the project's chosen feedback session",
        "primary" => "the project's primary feedback session",
        "only_session" => "the only session in this project",
        "person_chose" => "the session you chose",
        _ => "an AI session",
    }
}

/// One line naming where a routed note went (HS2-XG3RP6), from the server's delivery JSON.
pub(crate) fn delivery_line(slug: &str, delivery: &Value) -> String {
    let text = |key: &str| delivery[key].as_str().unwrap_or_default();
    let fallback = match delivery["fallback_from"].as_str() {
        Some(worker) => format!(" The ticket's last session ({worker}) is not connected."),
        None => String::new(),
    };
    let session = || {
        let worker = match text("worker") {
            "" => String::new(),
            worker => format!(", worker {worker}"),
        };
        format!(
            "{} session {}{worker}",
            match text("tool") {
                "" => "AI",
                tool => tool,
            },
            text("connection_id")
        )
    };
    match text("status") {
        "sent" => format!(
            "Notified {} ({}).{fallback}",
            session(),
            reason(text("route"))
        ),
        "queued" => format!(
            "{} ({}) will be notified after its current turn.{fallback}",
            session(),
            reason(text("route"))
        ),
        "choose" => {
            let ids = delivery["sessions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|session| session["id"].as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "No AI session was notified yet: several sessions could receive it ({ids}); \
                 choose one in the Hot Sheet app.{fallback}"
            )
        }
        "start" => format!(
            "No AI session was notified: none is running in this project. The AI reads the note \
             when it next reads {slug}.{fallback}"
        ),
        _ => format!(
            "No AI session was notified right now. The AI reads the note when it next reads \
             {slug}."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// HS2-XG3RP6: each delivery outcome names where the note went, why, and when the ticket's
    /// last session was not connected.
    #[test]
    fn hs2_xg3rp6_the_cli_names_where_the_note_went() {
        let sent = json!({"status": "sent", "note_id": "N", "connection_id": "term-2",
            "route": "last_session", "tool": "claude", "worker": "claude-w-1"});
        assert_eq!(
            delivery_line("HS-1", &sent),
            "Notified claude session term-2, worker claude-w-1 (the ticket's last session)."
        );
        let fallback = json!({"status": "sent", "note_id": "N", "connection_id": "term-1",
            "route": "primary", "tool": "codex", "fallback_from": "claude-w-1"});
        assert_eq!(
            delivery_line("HS-1", &fallback),
            "Notified codex session term-1 (the project's primary feedback session). The \
             ticket's last session (claude-w-1) is not connected."
        );
        let queued = json!({"status": "queued", "note_id": "N", "connection_id": "drive-1",
            "route": "live_claim", "tool": "claude"});
        assert_eq!(
            delivery_line("HS-1", &queued),
            "claude session drive-1 (the session holding the ticket's claim) will be notified \
             after its current turn."
        );
        let choose = json!({"status": "choose", "note_id": "N",
            "sessions": [{"id": "a", "tool": "claude"}, {"id": "b", "tool": "codex"}]});
        assert!(delivery_line("HS-1", &choose).contains("(a, b)"));
        let start = json!({"status": "start", "note_id": "N", "fallback_from": "claude-w-1"});
        assert_eq!(
            delivery_line("HS-1", &start),
            "No AI session was notified: none is running in this project. The AI reads the \
             note when it next reads HS-1. The ticket's last session (claude-w-1) is not \
             connected."
        );
        assert!(
            delivery_line("HS-1", &json!({"status": "not_shared", "note_id": "N"}))
                .contains("next reads HS-1")
        );
        for (route, words) in [
            ("asker", "the AI that asked"),
            ("chosen_primary", "the project's chosen feedback session"),
            ("only_session", "the only session in this project"),
            ("person_chose", "the session you chose"),
            ("unknown", "an AI session"),
        ] {
            assert_eq!(reason(route), words);
        }
    }

    /// HS2-XG3RP6: only a person's note on an open, notifiable ticket asks the server.
    #[test]
    fn hs2_xg3rp6_only_a_persons_note_asks_the_server() {
        let person = MutationActor {
            role: ActorRole::Human,
            id: None,
        };
        let ai = MutationActor {
            role: ActorRole::Ai,
            id: Some("claude-1".into()),
        };
        for (status, expected) in [
            (Status::Started, true),
            (Status::NotStarted, true),
            (Status::Backlog, true),
            (Status::Completed, false),
            (Status::Verified, false),
            (Status::Archive, false),
        ] {
            let ticket = Ticket {
                status,
                ..Ticket::default()
            };
            assert_eq!(may_notify(Some(&person), &ticket), expected, "{status:?}");
            assert!(!may_notify(Some(&ai), &ticket));
            assert!(!may_notify(None, &ticket));
        }
        assert_eq!(encode("demo-1a2b"), "demo-1a2b");
        assert_eq!(encode("a b/c"), "a%20b%2Fc");
    }
}
