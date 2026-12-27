//! Hot Sheet 2's first-party claim-backend plugin crate (docs/36 §36.16, docs/38 §38.10.1).
//!
//! HS2-4B8S1X moved everything that starts a v1 claim-backend process out of the host
//! crate `hotsheet-resource-claims`:
//!
//! - [`runner`]: one v1 run as its own process tree, killed as a tree (HS2-CYDK9Z), with
//!   [`runner::LiveRunner`] for the host and [`runner::BridgeRunner`] for the bridge;
//! - [`run_guard`]: the Unix watchdog that ends the bridge's v1 runs when it dies
//!   (HS2-EPAEFN);
//! - the `hs-claim-backend` executable, which serves the host's `LegacyBridge` over the
//!   plugin protocol, and its packaged manifest `bundled/claim-backends/manifest.toml`.
//!
//! The host keeps every rule (tokens, validation, withdrawal, approval) and the route that
//! admits each operation to the packaged bridge. A host binary calls [`install`] at startup
//! so an operation the bridge does not admit still runs in process, as before (the native
//! fallback of HS2-EPAEFN). `hotsheet-resource-claims` itself never starts a claim-backend
//! process (`crates/hotsheet-resource-claims/tests/host_boundary.rs`).

pub mod run_guard;
pub mod runner;

use std::sync::Arc;

/// Install [`runner::LiveRunner`] as this program's in-process v1 runner. Idempotent.
pub fn install() {
    hotsheet_resource_claims::external::install_native_runner(Arc::new(runner::LiveRunner));
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Duration;

    use hotsheet_resource_claims::external::native_runner;

    /// HS2-4B8S1X: `install` makes the live runner this program's in-process runner, so a
    /// v1 command really runs with the envelope on its stdin; installing again keeps it.
    #[test]
    fn hs2_4b8s1x_install_registers_the_live_runner() {
        super::install();
        super::install();
        let args = vec!["-c".to_owned(), "cat".to_owned()];
        let output = native_runner()
            .run(
                "/bin/sh",
                &args,
                b"{\"op\":\"get\"}",
                Duration::from_secs(10),
            )
            .expect("the installed runner starts the command");
        assert!(output.success, "{output:?}");
        assert_eq!(output.stdout, b"{\"op\":\"get\"}");
    }
}
