//! `hs-claim-backend` (HS2-DRMG92): the first-party `claim_backend` plugin executable. It
//! serves v1 claim-backend directories (`docs/36` §36.16) over the plugin protocol on stdin
//! and stdout (`docs/38` §38.5, §38.10.1), running each directory's approved command once
//! per operation for the host.

use std::sync::Arc;

use hotsheet_plugin_protocol::serve::{ServeOptions, serve};
use hotsheet_plugin_protocol::{Transport, claim_backend, v1};
use hotsheet_resource_claims::external::LegacyBridge;

fn main() {
    let options = ServeOptions {
        version: env!("CARGO_PKG_VERSION").to_string(),
        capabilities: vec![v1::Capability {
            name: claim_backend::CAPABILITY.to_string(),
            features: vec!["legacy_v1".to_string()],
        }],
        transports: vec![Transport::Protobuf, Transport::Json],
    };
    if let Err(error) = serve(
        std::io::stdin(),
        std::io::stdout(),
        &options,
        Arc::new(LegacyBridge::new().warning_sink(|line| eprintln!("{line}"))),
    ) {
        eprintln!("hs-claim-backend: {error}");
        std::process::exit(1);
    }
}
