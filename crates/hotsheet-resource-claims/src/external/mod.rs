//! External claim-backend plugins (HS2-322ZSZ, `docs/36` §36.16): a directory under
//! `<HOTSHEET_HOME>/claim-backends/<id>/` whose command serves each claim operation as
//! one JSON request on stdin and one JSON result line on stdout. The plugin is the
//! backend: it owns atomic acquire, the fencing counter and the backend clock. Hot Sheet
//! owns everything a plugin must never see: renewal tokens (only a digest crosses),
//! metadata keys, and the approval of the plugin's code.
//!
//! HS2-DRMG92: the same operations can also travel through the shared plugin protocol
//! (`docs/38` §38.10.1): [`supervised_backend_with`] sends them as `claim_backend` calls to
//! the first-party bridge `hs-claim-backend` ([`LegacyBridge`]), which runs the directory's
//! command for the host.
//!
//! HS2-EPAEFN: [`backend_for`] selects that path per operation while the packaged
//! `claim-backends` bridge is approved and answering ([`ClaimBackendRoute`]), and the
//! in-process run otherwise. Loading a v1 directory warns that the format is deprecated
//! (docs/38 §38.3).
//!
//! HS2-4B8S1X: this crate starts no claim-backend process. The first-party crate
//! `hotsheet-claim-backends` owns the process runner, the bridge executable and its
//! package, and installs the runner of the in-process fallback
//! ([`install_native_runner`]); `tests/host_boundary.rs` pins that boundary.

pub mod approval;
mod backend;
mod bridge;
mod command;
mod exchange;
pub mod manifest;
mod package;
mod route;
mod supervised;
#[cfg(test)]
mod transport_tests;

pub use approval::{
    Approval, ApprovalState, PLUGIN_ROOT_DIR, approve, approve_if_new, plugin_root, require,
    state as approval_state,
};
pub use backend::{
    ExternalBackend, SharedSecrets, backend_for, backend_with, check_settings,
    configuration_manifest, load_plugin, package_backend_with, resolve_settings,
    routed_backend_with, secret_account, supervised_backend_with,
};
pub use bridge::LegacyBridge;
pub use command::{CommandRunner, ProcessOutput, RunError, install_native_runner, native_runner};
pub use exchange::PROTOCOL_VERSION;
pub use manifest::{
    MANIFEST_FILE, ManifestError, ManifestWait, PluginManifest, RESERVED_IDS, SettingSpec,
    SettingType, load_all, valid_plugin_id,
};
pub use package::{PACKAGE_SETTING, installed_package, package_id};
pub use route::{ClaimBackendRoute, install_lifetime_route, route_for};
pub use supervised::BRIDGE_GRACE;
