//! Opt-in, metadata-only observations of a fresh runtime catalog probe (HS2-YYDTGS).

use std::path::PathBuf;
use std::time::Instant;

use serde::Serialize;

use crate::host::drive_for;
use crate::model_catalog::ai_tool_probes_enabled;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogDiagnosticsStatus {
    Measured,
    ProbesDisabled,
    WorkspaceUnavailable,
    NoSupportedTools,
}

#[derive(Debug, Serialize)]
pub struct CatalogDiagnostics {
    pub status: CatalogDiagnosticsStatus,
    pub tools: Vec<CatalogProbeReport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogProbeStage {
    ExecutableVersion,
    Launch,
    Initialize,
    ModelList,
    Cleanup,
}

const STAGES: [CatalogProbeStage; 5] = [
    CatalogProbeStage::ExecutableVersion,
    CatalogProbeStage::Launch,
    CatalogProbeStage::Initialize,
    CatalogProbeStage::ModelList,
    CatalogProbeStage::Cleanup,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogProbeOutcome {
    Succeeded,
    NotRun,
    ExecutableNotFound,
    PermissionDenied,
    LaunchFailed,
    Stopping,
    WaitFailed,
    TimedOut,
    UnsuccessfulExit,
    EmptyVersion,
    ConnectionUnavailable,
    ProtocolError,
    EmptyCatalog,
    CleanupUnconfirmed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogSource {
    Runtime,
    Manifest,
}

#[derive(Debug, Serialize)]
pub struct CatalogProbeObservation {
    pub stage: CatalogProbeStage,
    pub outcome: CatalogProbeOutcome,
    pub elapsed_ms: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct CatalogProbeReport {
    pub tool: String,
    pub source: CatalogSource,
    pub stages: [CatalogProbeObservation; STAGES.len()],
}

impl CatalogProbeReport {
    pub(crate) fn new(tool: &str) -> Self {
        Self {
            tool: tool.to_owned(),
            source: CatalogSource::Manifest,
            stages: STAGES.map(|stage| CatalogProbeObservation {
                stage,
                outcome: CatalogProbeOutcome::NotRun,
                elapsed_ms: None,
            }),
        }
    }

    pub(crate) fn record(
        &mut self,
        stage: CatalogProbeStage,
        outcome: CatalogProbeOutcome,
        start: Instant,
    ) {
        self.stages[stage as usize] = CatalogProbeObservation {
            stage,
            outcome,
            elapsed_ms: Some(u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)),
        };
    }
}

/// Ask only the detected catalog capabilities that implement diagnostic probes.
/// All probes use a private directory and honor the normal no-probe switch.
pub fn catalog_probe_diagnostics(search_dirs: &[PathBuf]) -> CatalogDiagnostics {
    let unmeasured = |status| CatalogDiagnostics {
        status,
        tools: Vec::new(),
    };
    if !ai_tool_probes_enabled() {
        return unmeasured(CatalogDiagnosticsStatus::ProbesDisabled);
    }
    let Ok(workspace) = crate::probe::probe_workspace() else {
        return unmeasured(CatalogDiagnosticsStatus::WorkspaceUnavailable);
    };
    let tools: Vec<_> = hotsheet_plugins::detected_drivable_plugins(search_dirs)
        .into_iter()
        .filter_map(|plugin| {
            drive_for(&plugin)?
                .model_catalog()?
                .diagnostics(plugin.id(), workspace.path())
        })
        .collect();
    let status = if tools.is_empty() {
        CatalogDiagnosticsStatus::NoSupportedTools
    } else {
        CatalogDiagnosticsStatus::Measured
    };
    CatalogDiagnostics { status, tools }
}
