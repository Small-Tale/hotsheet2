//! `hs-ai-drive` (HS2-8Q4K4S): the first-party `ai_drive` plugin executable. It serves the
//! built-in drive transports (Claude channel, Codex app-server, ACP and spawn) over the
//! plugin protocol on stdin and stdout (docs/38 §38.5, §38.9).

use std::sync::Arc;

use hotsheet_ai_drive::AiDriveHandler;
use hotsheet_aitools::ai_drive_plugin::PLUGIN_ONLY_ENV;
use hotsheet_plugin_protocol::serve::{ServeOptions, serve};
use hotsheet_plugin_protocol::{Transport, ai_drive, v1};

fn main() {
    for name in PLUGIN_ONLY_ENV {
        // SAFETY: no other thread exists yet; the variables are removed before `serve`
        // starts any, so nothing can read the environment concurrently.
        unsafe { std::env::remove_var(name) };
    }
    // HS2-45SNE9: the Claude-channel and app-server transports live in this crate.
    hotsheet_ai_drive::install();
    let options = ServeOptions {
        version: env!("CARGO_PKG_VERSION").to_string(),
        capabilities: vec![v1::Capability {
            name: ai_drive::CAPABILITY.to_string(),
            features: Vec::new(),
        }],
        transports: vec![Transport::Protobuf, Transport::Json],
    };
    if let Err(error) = serve(
        std::io::stdin(),
        std::io::stdout(),
        &options,
        Arc::new(AiDriveHandler::default()),
    ) {
        eprintln!("hs-ai-drive: {error}");
        std::process::exit(1);
    }
}
