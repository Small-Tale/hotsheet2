//! `hs-claim-backend` (HS2-DRMG92): the first-party `claim_backend` plugin executable. It
//! serves v1 claim-backend directories (`docs/36` §36.16) over the plugin protocol on stdin
//! and stdout (`docs/38` §38.5, §38.10.1), running each directory's approved command once
//! per operation for the host.
//!
//! HS2-EPAEFN: on Unix it first starts its watchdog (itself with
//! [`run_guard::WATCHDOG_ARG`]), so the v1 runs it starts end when it does, however it
//! ends. A bridge that cannot start its watchdog refuses to serve; the host then runs the
//! operation in process instead.

use std::sync::Arc;

use hotsheet_claim_backends::run_guard;
use hotsheet_claim_backends::runner::BridgeRunner;
use hotsheet_plugin_protocol::serve::{ServeOptions, serve};
use hotsheet_plugin_protocol::{Transport, claim_backend, v1};
use hotsheet_resource_claims::external::LegacyBridge;

fn main() {
    if std::env::args().nth(1).as_deref() == Some(run_guard::WATCHDOG_ARG) {
        #[cfg(unix)]
        run_guard::watch_runs(std::io::stdin());
        return;
    }
    #[cfg(unix)]
    let guard = match std::env::current_exe().and_then(|exe| run_guard::RunGuard::start(&exe)) {
        Ok(guard) => Some(guard),
        Err(error) => {
            eprintln!("hs-claim-backend: could not start the v1 run watchdog: {error}");
            std::process::exit(1);
        }
    };
    #[cfg(not(unix))]
    let guard: Option<Arc<run_guard::RunGuard>> = None;
    let options = ServeOptions {
        version: env!("CARGO_PKG_VERSION").to_string(),
        capabilities: vec![v1::Capability {
            name: claim_backend::CAPABILITY.to_string(),
            features: vec!["legacy_v1".to_string()],
        }],
        transports: vec![Transport::Protobuf, Transport::Json],
    };
    let bridge = LegacyBridge::with_runner(Box::new(BridgeRunner::new(guard.clone())))
        .warning_sink(|line| eprintln!("{line}"));
    let served = serve(
        std::io::stdin(),
        std::io::stdout(),
        &options,
        Arc::new(bridge),
    );
    // The host closed the input (it stopped the bridge, or it is gone): no v1 run outlives
    // this process.
    if let Some(guard) = guard {
        guard.end_all();
    }
    if let Err(error) = served {
        eprintln!("hs-claim-backend: {error}");
        std::process::exit(1);
    }
}
