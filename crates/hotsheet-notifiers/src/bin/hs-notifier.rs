//! `hs-notifier` (HS2-MSZSQ8): the first-party `notifier` plugin executable. It serves the
//! built-in notifiers (speak, ntfy, email, webhook, Slack, Teams and Twilio SMS) over the
//! plugin protocol on stdin and stdout (docs/38 §38.5, §38.10).

use std::sync::Arc;

use hotsheet_notify::Registry;
use hotsheet_notify::notifier_plugin::NotifierHandler;
use hotsheet_plugin_protocol::serve::{ServeOptions, serve};
use hotsheet_plugin_protocol::{Transport, notifier, v1};

fn main() {
    let options = ServeOptions {
        version: env!("CARGO_PKG_VERSION").to_string(),
        capabilities: vec![v1::Capability {
            name: notifier::CAPABILITY.to_string(),
            features: Vec::new(),
        }],
        transports: vec![Transport::Protobuf, Transport::Json],
    };
    // HS2-PT5ZYX: serve exactly the registered first-party notifiers, in process.
    hotsheet_notifiers::install();
    let handler = NotifierHandler::new(Registry::builtin_only());
    if let Err(error) = serve(
        std::io::stdin(),
        std::io::stdout(),
        &options,
        Arc::new(handler),
    ) {
        eprintln!("hs-notifier: {error}");
        std::process::exit(1);
    }
}
