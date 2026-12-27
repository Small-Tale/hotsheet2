//! Account-free conformance for a `claim_backend` plugin (HS2-EPAEFN): every operation
//! that names no backend configuration must be refused as `invalid_argument` (never a
//! claim, a listing or a wait outcome), and the plugin must still be running afterwards.
//! Nothing is claimed, no v1 command or backend is contacted and no credential is read.
//! The lease, fencing and wait semantics are the §36.16 conformance suite's, which needs a
//! real backend (docs/36 §36.16).

use std::sync::Arc;
use std::time::Duration;

use crate::{PluginHost, PluginStatus};
use hotsheet_plugin_protocol::claim_backend::method;
use hotsheet_plugin_protocol::{PluginError, code, v1};

/// A resource name no configuration serves: the refusal cases of the check.
const TARGET: &str = "hotsheet-verify/unserved";

fn refused<T: std::fmt::Debug>(name: &str, result: Result<T, PluginError>) -> Result<(), String> {
    match result {
        Err(error) if error.code == code::INVALID_ARGUMENT => Ok(()),
        Err(error) => Err(format!(
            "{name} refused a request without a configuration with {}, not invalid_argument: {error}",
            error.code
        )),
        Ok(reply) => Err(format!(
            "{name} answered a request without a configuration: {reply:?}"
        )),
    }
}

/// HS2-SC7B2V: a package that is the backend itself describes a known guarantee and wait
/// mechanism and well-formed typed settings, with no default for a secret. The packaged v1
/// bridge answers `unsupported`: it serves only v1 directories, which carry a manifest.
fn describe(host: &Arc<PluginHost>, plugin: &str) -> Result<(), String> {
    let name = method::DESCRIBE.name();
    let reply =
        match host.call::<_, v1::ClaimBackendDescribeReply>(plugin, name, &v1::Empty {}, None) {
            Err(error) if error.code == code::UNSUPPORTED => return Ok(()),
            Err(error) => return Err(format!("{name}: {error}")),
            Ok(reply) => reply,
        };
    if reply.display_name.trim().is_empty() {
        return Err(format!("{name} gave no display name"));
    }
    if !matches!(
        reply.guarantee.as_str(),
        "exclusive_with_fencing" | "advisory_only"
    ) {
        return Err(format!(
            "{name} gave an unknown guarantee {:?}",
            reply.guarantee
        ));
    }
    if !matches!(reply.wait.as_str(), "none" | "blocking") {
        return Err(format!(
            "{name} gave an unknown wait mechanism {:?}",
            reply.wait
        ));
    }
    for setting in &reply.settings {
        match setting.kind.as_str() {
            "string" => {}
            "secret" if setting.default.is_none() => {}
            "choice" if !setting.choices.is_empty() => {}
            _ => {
                return Err(format!(
                    "{name} gave setting {:?} an invalid type, default or choices",
                    setting.key
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn check(host: &Arc<PluginHost>, plugin: &str) -> Result<(), String> {
    refused(
        method::ACQUIRE.name(),
        host.call::<_, v1::ClaimBackendClaimReply>(
            plugin,
            method::ACQUIRE.name(),
            &v1::ClaimBackendAcquireRequest {
                context: None,
                target: TARGET.to_owned(),
                claim_id: "01HOTSHEETVERIFY".to_owned(),
                token_digest: "0".repeat(64),
                duration_ms: 1_000,
                metadata: Default::default(),
            },
            None,
        ),
    )?;
    refused(
        method::GET.name(),
        host.call::<_, v1::ClaimBackendClaimReply>(
            plugin,
            method::GET.name(),
            &v1::ClaimBackendGetRequest {
                context: None,
                target: TARGET.to_owned(),
            },
            None,
        ),
    )?;
    refused(
        method::NAMESPACES.name(),
        host.call::<_, v1::ClaimBackendNamespacesReply>(
            plugin,
            method::NAMESPACES.name(),
            &v1::ClaimBackendNamespacesRequest { context: None },
            None,
        ),
    )?;
    refused(
        method::VERIFY_FENCING.name(),
        host.call::<_, v1::ClaimBackendVerifyFencingReply>(
            plugin,
            method::VERIFY_FENCING.name(),
            &v1::ClaimBackendVerifyFencingRequest {
                context: None,
                target: TARGET.to_owned(),
                fencing_token: 1,
            },
            None,
        ),
    )?;

    // A wait without a configuration ends with the refusal, never an outcome.
    let mut stream = host
        .stream::<_, v1::ClaimBackendWaitItem, v1::Empty>(
            plugin,
            method::WAIT.name(),
            &v1::ClaimBackendWaitRequest {
                context: None,
                target: TARGET.to_owned(),
                timeout_ms: 1_000,
            },
            Some(Duration::from_secs(10)),
        )
        .map_err(|error| format!("{}: {error}", method::WAIT.name()))?;
    for item in stream.by_ref() {
        if let Ok(v1::ClaimBackendWaitItem {
            event: Some(v1::claim_backend_wait_item::Event::Outcome(outcome)),
        }) = item
        {
            return Err(format!(
                "{} sent an outcome for a request without a configuration: {outcome:?}",
                method::WAIT.name()
            ));
        }
    }
    refused(method::WAIT.name(), stream.finish())?;

    describe(host, plugin)?;

    // Refusing is not crashing.
    match host.status(plugin) {
        Some(PluginStatus::Running { .. }) => Ok(()),
        status => Err(format!(
            "the plugin stopped after refusing requests without a configuration: {status:?}"
        )),
    }
}
