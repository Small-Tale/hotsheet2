//! A third-party `notifier` plugin sample (HS2-V9TA0W, docs/32 §32.6.2).
//!
//! It serves one notifier, `example-log`, that appends each delivered message as one JSON
//! line to `deliveries.jsonl` in its data directory (`HOTSHEET_PLUGIN_DATA_DIR`), so a person
//! or a test can see exactly what Hot Sheet delivered. It records whether a token was set,
//! never the token itself.
//!
//! Two settings exist only to show host behavior: `fail` returns a typed retryable or
//! permanent failure, and `redaction_probe` writes the resolved token to the plugin log,
//! which the host redacts (docs/38 §38.7). A real notifier never logs a credential.

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hotsheet_plugin_protocol::notifier::{self, method};
use hotsheet_plugin_protocol::serve::{CallContext, Handler, ServeOptions, serve};
use hotsheet_plugin_protocol::{Payload, PluginError, Transport, code, v1};

const NOTIFIER_ID: &str = "example-log";

#[derive(Default)]
struct ExampleNotifier {
    delivered: AtomicU64,
}

fn setting(key: &str, label: &str, kind: &str) -> v1::NotifierSettingField {
    v1::NotifierSettingField {
        key: key.to_owned(),
        label: label.to_owned(),
        kind: kind.to_owned(),
        ..Default::default()
    }
}

/// A JSON-encoded setting value as a string, or `None` when absent or not a string.
fn string_setting(request: &v1::NotifierDeliverRequest, key: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(request.settings.get(key)?).ok()?;
    value.as_str().map(str::to_owned)
}

impl ExampleNotifier {
    fn describe(&self) -> v1::NotifierDescribeReply {
        let mut fail = setting("fail", "Simulated failure", "choice");
        fail.choices = vec!["none".into(), "retryable".into(), "permanent".into()];
        fail.default_json = Some("\"none\"".into());
        let mut probe = setting("redaction_probe", "Log the token (redaction demo)", "bool");
        probe.default_json = Some("false".into());
        v1::NotifierDescribeReply {
            notifiers: vec![v1::NotifierDescription {
                id: NOTIFIER_ID.to_owned(),
                display_name: "Example log".to_owned(),
                description: "Appends each message to a file in the plugin's data directory."
                    .to_owned(),
                capabilities: Some(v1::NotifierCapabilities {
                    formats: vec!["markdown".into(), "plain".into()],
                    max_title_bytes: 200,
                    max_body_bytes: 4000,
                    attachments: None,
                    priority: false,
                    click_url: true,
                    audio: false,
                }),
                settings: vec![setting("token", "Token", "secret"), fail, probe],
            }],
        }
    }

    fn deliver(
        &self,
        request: &v1::NotifierDeliverRequest,
        ctx: &CallContext,
    ) -> Result<v1::NotifierDeliverReply, PluginError> {
        if request.notifier_id != NOTIFIER_ID {
            return Err(PluginError::new(
                code::NOT_FOUND,
                format!("this plugin serves no notifier {:?}", request.notifier_id),
            ));
        }
        let message = request
            .message
            .as_ref()
            .ok_or_else(|| PluginError::invalid_argument("missing message"))?;
        let token = string_setting(request, "token");
        if request.settings.get("redaction_probe").map(String::as_str) == Some("true") {
            let shown = token.as_deref().unwrap_or("");
            let _ = ctx.log("warn", format!("redaction probe token={shown}")); // host log is best-effort
            eprintln!("redaction probe token={shown}");
        }
        match string_setting(request, "fail").as_deref() {
            Some("retryable") => return Ok(failure("simulated outage", true)),
            Some("permanent") => return Ok(failure("simulated refusal", false)),
            _ => {}
        }
        let record = serde_json::json!({
            "notifier": request.notifier_id,
            "channel": request.channel_id,
            "event": message.event,
            "severity": message.severity,
            "title": message.title,
            "body": message.body,
            "format": message.format,
            "url": message.url,
            "token_set": token.is_some_and(|token| !token.is_empty()),
            "transport": ctx.transport().name(),
        });
        let dir = std::env::var_os("HOTSHEET_PLUGIN_DATA_DIR")
            .ok_or_else(|| PluginError::internal("no plugin data directory"))?;
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::path::Path::new(&dir).join("deliveries.jsonl"))
            .and_then(|mut file| writeln!(file, "{record}"));
        if written.is_err() {
            return Ok(failure("could not append to deliveries.jsonl", true));
        }
        let n = self.delivered.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = ctx.log(
            "info",
            format!("delivered to channel {}", request.channel_id),
        ); // host log is best-effort; the delivery already succeeded
        Ok(v1::NotifierDeliverReply {
            message_id: Some(format!("example-{n}")),
            failure: None,
        })
    }
}

fn failure(message: &str, retryable: bool) -> v1::NotifierDeliverReply {
    v1::NotifierDeliverReply {
        message_id: None,
        failure: Some(v1::NotifierDeliveryFailure {
            message: message.to_owned(),
            retryable,
        }),
    }
}

impl Handler for ExampleNotifier {
    fn call(
        &self,
        name: &str,
        request: Payload,
        ctx: &CallContext,
    ) -> Result<Payload, PluginError> {
        if name == method::DESCRIBE.name() {
            let _: v1::Empty = notifier::decode(&request)?;
            Ok(ctx.reply(&self.describe()))
        } else if name == method::DELIVER.name() {
            let request: v1::NotifierDeliverRequest = notifier::decode(&request)?;
            Ok(ctx.reply(&self.deliver(&request, ctx)?))
        } else {
            Err(PluginError::unsupported(name))
        }
    }
}

fn main() {
    let options = ServeOptions {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        capabilities: vec![v1::Capability {
            name: notifier::CAPABILITY.to_owned(),
            features: Vec::new(),
        }],
        transports: vec![Transport::Protobuf, Transport::Json],
    };
    if let Err(error) = serve(
        std::io::stdin(),
        std::io::stdout(),
        &options,
        Arc::new(ExampleNotifier::default()),
    ) {
        eprintln!("hs-example-notifier: {error}");
        std::process::exit(1);
    }
}
