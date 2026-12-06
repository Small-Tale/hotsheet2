#[path = "../hotsheet-server/src/source_revision.rs"]
#[allow(
    dead_code,
    reason = "HS2-VT3VGW: shared source_revision module; build scripts use a subset"
)]
mod source_revision;

#[path = "../hotsheet-launch/src/workspace_build.rs"]
mod workspace_build;

fn main() {
    workspace_build::emit_workspace_revision();
}
