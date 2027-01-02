//! The out-of-process plugin host (docs/38-plugin-protocol.md, HS2-XY0VTN): code-bearing
//! manifests ([`manifest`]), the trust gate ([`trust`]), and the supervisor
//! ([`PluginHost`]) that starts, multiplexes, restarts and stops plugin processes for the
//! CLI and the server alike. Capability adapters (ticket sources, AI drives, notifiers)
//! sit on top of [`PluginHost::call`] and [`PluginHost::stream`].

pub mod code_plugin;
mod connection;
mod host;
pub mod manifest;
pub mod project;
pub mod signature;
mod stderr;
pub mod ticket_source_mapping;
mod ticket_source_provider;
mod ticket_source_scope;
mod ticket_source_session;
pub mod ticket_source_ticket;
mod tree;
pub mod trust;

pub use host::{
    ALLOWED_ENV, CallCanceller, CallStream, HostConfig, NOTIFIER_SESSION_ENV, PLUGIN_DATA_DIR,
    PluginHost, PluginStatus, inherits_host_environment, installed_package_key,
    installed_ticket_source_key, plugin_inherits, project_plugin_key,
};
pub use manifest::CodePluginManifest;
pub use project::{ProjectDiscovery, ProjectPlugin, ProjectTrustStore};
pub use ticket_source_provider::RuntimeTicketProvider;
pub use ticket_source_scope::ScopedTicketSourceRequest;
pub use ticket_source_session::TicketSourceSession;
pub use trust::{TrustError, TrustStore};
