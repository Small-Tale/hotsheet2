//! Account-free conformance for an `ai_drive` plugin (HS2-FDNC72): it must describe the
//! built-in declarations it drives, and a turn whose tool cannot start must end with one
//! typed launch failure, before anything registers, and nothing else. No AI tool runs.

use std::sync::Arc;
use std::time::Duration;

use crate::PluginHost;
use hotsheet_plugin_protocol::ai_drive::method;
use hotsheet_plugin_protocol::v1::{self, ai_drive_run_item::Event};

const RUN_DEADLINE: Duration = Duration::from_secs(10);
const TOOL: &str = "hotsheet-verify";

fn declaration(transport: &str, program: &str) -> v1::AiDriveDeclaration {
    v1::AiDriveDeclaration {
        tool_id: TOOL.to_owned(),
        transport: transport.to_owned(),
        program: program.to_owned(),
        args: Vec::new(),
        content: "arg".to_owned(),
        interrupt: false,
        resume_flag: None,
        error_line: None,
        model_flag: None,
        effort_flag: None,
    }
}

pub(super) fn check(host: &Arc<PluginHost>, plugin: &str) -> Result<(), String> {
    // The declared transport and the drive transport name `Info` reports for it.
    for (transport, described) in [("spawn", "spawn"), ("claude-channel", "claude_channel")] {
        let info = host
            .call::<_, v1::AiDriveInfo>(
                plugin,
                method::INFO.name(),
                &v1::AiDriveInfoRequest {
                    drive: Some(declaration(transport, "hotsheet-verify-tool")),
                },
                None,
            )
            .map_err(|error| format!("ai_drive.Info({transport}): {error}"))?;
        if info.transport != described {
            return Err(format!(
                "ai_drive.Info({transport}) described a {:?} drive",
                info.transport
            ));
        }
    }

    // A tool that does not exist: the turn fails to launch and nothing else happens.
    let work = tempfile::tempdir().map_err(|_| "could not create a verification directory")?;
    let missing = work.path().join("missing-tool");
    let missing = missing.to_string_lossy().into_owned();
    let request = v1::AiDriveRunRequest {
        drive: Some(declaration("claude-channel", &missing)),
        cwd: work.path().to_string_lossy().into_owned(),
        prompt: "hotsheet verify".to_owned(),
        role: "main".to_owned(),
        connection_id: "hotsheet-verify".to_owned(),
        project_id: "hotsheet-verify".to_owned(),
        ..Default::default()
    };
    let mut stream = host
        .stream::<_, v1::AiDriveRunItem, v1::Empty>(
            plugin,
            method::RUN.name(),
            &request,
            Some(RUN_DEADLINE),
        )
        .map_err(|error| format!("ai_drive.Run: {error}"))?;
    let items: Result<Vec<_>, _> = stream.by_ref().collect();
    let items = items.map_err(|error| format!("ai_drive.Run: {error}"))?;
    stream
        .finish()
        .map_err(|error| format!("ai_drive.Run: {error}"))?;
    match items.as_slice() {
        [
            v1::AiDriveRunItem {
                event: Some(Event::Failed(failure)),
            },
        ] if failure.kind == "launch"
            && failure.program == missing
            && failure.io_kind == "NotFound"
            && !failure.registered =>
        {
            Ok(())
        }
        [
            v1::AiDriveRunItem {
                event: Some(Event::Failed(failure)),
            },
        ] => Err(format!(
            "ai_drive.Run reported a missing tool as a {:?} failure ({}, registered {})",
            failure.kind, failure.io_kind, failure.registered
        )),
        other => Err(format!(
            "ai_drive.Run streamed {} items for a tool that cannot start, not one launch failure",
            other.len()
        )),
    }
}
