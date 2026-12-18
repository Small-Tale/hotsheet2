//! `hotsheet-cli provider-outbox`: the headless path to the Jira write-behind operation
//! controls the web inspector offers (HS2-FGM2K4, `docs/25-write-behind-sync-plan.md`).
//!
//! The running host owns the outbox's dispatcher, its wake signal and discard's Jira
//! read-back, so this command calls the same `/providers/{connection}/outbox` routes as the
//! inspector rather than opening the outbox file itself. A direct write would leave a
//! sleeping dispatcher unaware of a retried row (HS2-SDDD2A). The routes make retry and
//! discard idempotent, so rerunning either command is safe.

use std::path::Path;

use anyhow::Result;
use clap::Subcommand;
use serde_json::Value;

use crate::urlencoding_component;

#[derive(Subcommand)]
pub(crate) enum ProviderOutboxCmd {
    /// List pending operations and recent results for the connection.
    List,
    /// Requeue an operation that needs attention. An already pending or confirmed
    /// operation is reported unchanged; a discarded one is refused.
    Retry {
        /// Operation id from `list`.
        operation: String,
    },
    /// Withdraw an operation that is not being sent. After an attempted send the host
    /// reads Jira first and marks an already applied edit confirmed instead.
    Discard {
        /// Operation id from `list`.
        operation: String,
    },
}

pub(crate) fn run(
    store: &Path,
    connection: &str,
    json: bool,
    cmd: ProviderOutboxCmd,
) -> Result<()> {
    let (method, route) = request(connection, &cmd);
    let body = super::server::local_server_json_with_body(store, method, &route, None)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&body)?);
    } else {
        for line in summary_lines(&body) {
            println!("{line}");
        }
    }
    Ok(())
}

/// The host route for one subcommand, the same route the web inspector calls.
fn request(connection: &str, cmd: &ProviderOutboxCmd) -> (&'static str, String) {
    let base = format!("providers/{}/outbox", urlencoding_component(connection));
    match cmd {
        ProviderOutboxCmd::List => ("GET", base),
        ProviderOutboxCmd::Retry { operation } => (
            "POST",
            format!("{base}/{}", urlencoding_component(operation)),
        ),
        ProviderOutboxCmd::Discard { operation } => (
            "DELETE",
            format!("{base}/{}", urlencoding_component(operation)),
        ),
    }
}

/// One line per operation: id, ticket, state, attempts and the last error when present.
fn summary_lines(body: &Value) -> Vec<String> {
    let rows: Vec<&Value> = match body {
        Value::Array(rows) => rows.iter().collect(),
        Value::Object(_) => vec![body],
        _ => Vec::new(),
    };
    if rows.is_empty() {
        return vec!["no write-behind operations".to_owned()];
    }
    rows.into_iter()
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap_or("?").to_owned();
            let mut line = format!(
                "{}\t{}\t{}\tattempts={}",
                text("operation_id"),
                text("native_id"),
                text("state"),
                row["attempts"].as_i64().unwrap_or(0)
            );
            if let Some(error) = row["last_error"].as_str() {
                line.push_str("\terror=");
                line.push_str(&error.replace(['\n', '\t'], " "));
            }
            line
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hs2_fgm2k4_subcommands_call_the_inspector_routes_with_encoded_ids() {
        assert_eq!(
            request("jira-eng", &ProviderOutboxCmd::List),
            ("GET", "providers/jira-eng/outbox".to_owned())
        );
        assert_eq!(
            request(
                "jira-eng",
                &ProviderOutboxCmd::Retry {
                    operation: "v2:1:a/b".into()
                }
            ),
            (
                "POST",
                "providers/jira-eng/outbox/v2%3A1%3Aa%2Fb".to_owned()
            )
        );
        assert_eq!(
            request(
                "jira eng",
                &ProviderOutboxCmd::Discard {
                    operation: "op".into()
                }
            ),
            ("DELETE", "providers/jira%20eng/outbox/op".to_owned())
        );
    }

    #[test]
    fn hs2_fgm2k4_summary_names_each_operation_and_flattens_errors() {
        let rows = json!([
            {"operation_id":"op-1","native_id":"ENG-9","state":"needs_attention",
             "attempts":2,"last_error":"Jira refused\tthe edit\nretry later"},
            {"operation_id":"op-2","native_id":"ENG-9","state":"confirmed","attempts":1,
             "last_error":null}
        ]);
        assert_eq!(
            summary_lines(&rows),
            [
                "op-1\tENG-9\tneeds_attention\tattempts=2\terror=Jira refused the edit retry later",
                "op-2\tENG-9\tconfirmed\tattempts=1",
            ]
        );
        let single =
            json!({"operation_id":"op-3","native_id":"ENG-1","state":"queued","attempts":0});
        assert_eq!(summary_lines(&single), ["op-3\tENG-1\tqueued\tattempts=0"]);
        assert_eq!(summary_lines(&json!([])), ["no write-behind operations"]);
    }
}
