//! The plugin side of `ai_drive` (HS2-8Q4K4S): serve a turn with the same drive code the
//! host runs in process, streaming each event and the outcome over the plugin protocol.

use std::collections::HashMap;
use std::sync::Mutex;

use hotsheet_plugin_protocol::ai_drive::{self, method};
use hotsheet_plugin_protocol::serve::{CallContext, Handler};
use hotsheet_plugin_protocol::{Payload, PluginError, v1};
use hotsheet_sync::LockExt;

use super::wire;
use crate::drive::TurnControl;
use crate::host::drive_for_spec;
use crate::live::{ActivityMapping, run_declared};
use crate::registry::ConnectionRegistry;

/// How long a plugin-local connection counts as busy after its last event. The host keeps
/// the authoritative registry; this one only lets the shared trigger code run unchanged.
const LOCAL_BUSY_WINDOW_MS: u64 = 30_000;

/// Answers `ai_drive.Info`, `ai_drive.Run` and `ai_drive.Interrupt` with the built-in drive
/// transports.
#[derive(Default)]
pub struct AiDriveHandler {
    /// The running turns' interrupt controls, by connection id.
    turns: Mutex<HashMap<String, TurnControl>>,
}

impl AiDriveHandler {
    fn info(&self, request: &Payload, ctx: &CallContext) -> Result<Payload, PluginError> {
        let request: v1::AiDriveInfoRequest = ai_drive::decode(request)?;
        let declaration = request
            .drive
            .ok_or_else(|| PluginError::invalid_argument("missing drive declaration"))?;
        let spec = wire::drive_spec(&declaration).map_err(PluginError::invalid_argument)?;
        let drive = drive_for_spec(&spec)
            .ok_or_else(|| PluginError::unsupported(&declaration.transport))?;
        Ok(ctx.reply(&v1::AiDriveInfo {
            transport: wire::transport_name(drive.info().transport).to_string(),
            supports_interrupt: drive.supports_interrupt(),
        }))
    }

    fn run(&self, request: &Payload, ctx: &CallContext) -> Result<Payload, PluginError> {
        let request: v1::AiDriveRunRequest = ai_drive::decode(request)?;
        let declaration = request
            .drive
            .clone()
            .ok_or_else(|| PluginError::invalid_argument("missing drive declaration"))?;
        let spec = wire::drive_spec(&declaration).map_err(PluginError::invalid_argument)?;
        let trigger = wire::live_trigger(&request).map_err(PluginError::invalid_argument)?;
        let control = TurnControl::default();
        {
            let mut turns = self.turns.lock_or_recover();
            if turns.contains_key(&trigger.conn_id) {
                return Err(PluginError::new(
                    hotsheet_plugin_protocol::code::CONFLICT,
                    "a turn of this connection is already running",
                ));
            }
            turns.insert(trigger.conn_id.clone(), control.clone());
        }
        // A host that abandons the call (its own stop, or its process ending) still stops
        // the tool when the drive can be interrupted.
        let abandoned = control.clone();
        ctx.on_cancel(move || abandoned.request_interrupt());
        let mut registry = ConnectionRegistry::new(LOCAL_BUSY_WINDOW_MS);
        // A send fails only once the host has gone; the cancel above then ends the turn.
        let send = |item: &v1::AiDriveRunItem| {
            let _ = ctx.send_item(item); // the host has gone; the cancel ends the turn
        };
        // The control is always present: a cancel or an Interrupt must reach the turn.
        let outcome = run_declared(
            &declaration.tool_id,
            &spec,
            ActivityMapping::Unmapped,
            &trigger,
            &mut registry,
            Some(&control),
            &mut || {
                send(&v1::AiDriveRunItem {
                    event: Some(v1::ai_drive_run_item::Event::Started(v1::Empty {})),
                });
            },
            &mut |event| {
                if let Some(item) = wire::event_item(event) {
                    send(&item);
                }
            },
        );
        self.turns.lock_or_recover().remove(&trigger.conn_id);
        match outcome {
            Ok(done) => send(&wire::finished_item(&done)),
            Err(error) => send(&wire::failure_item(
                &error,
                registry.get(&trigger.conn_id).is_some(),
            )),
        }
        Ok(ctx.reply(&v1::Empty {}))
    }

    fn interrupt(&self, request: &Payload, ctx: &CallContext) -> Result<Payload, PluginError> {
        let request: v1::AiDriveInterruptRequest = ai_drive::decode(request)?;
        let control = self
            .turns
            .lock_or_recover()
            .get(&request.connection_id)
            .cloned();
        if let Some(control) = &control {
            control.request_interrupt();
        }
        Ok(ctx.reply(&v1::AiDriveInterruptReply {
            found: control.is_some(),
        }))
    }
}

impl Handler for AiDriveHandler {
    fn call(
        &self,
        name: &str,
        request: Payload,
        ctx: &CallContext,
    ) -> Result<Payload, PluginError> {
        if name == method::INFO.name() {
            self.info(&request, ctx)
        } else if name == method::RUN.name() {
            self.run(&request, ctx)
        } else if name == method::INTERRUPT.name() {
            self.interrupt(&request, ctx)
        } else {
            Err(PluginError::unsupported(name))
        }
    }
}
