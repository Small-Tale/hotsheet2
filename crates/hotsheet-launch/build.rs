#[path = "../hotsheet-server/src/source_revision.rs"]
#[allow(
    dead_code,
    reason = "HS2-JK8Z75: shared source_revision module; build scripts use a subset"
)]
mod source_revision;

#[path = "src/workspace_build.rs"]
mod workspace_build;

fn main() {
    workspace_build::emit_workspace_revision();
}
