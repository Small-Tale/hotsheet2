//! Regenerates the checked-in contract code in `src/gen/` (HS2-XY0VTN). Builds never run
//! protoc: `cargo run -p hotsheet-plugin-protocol --features regen --bin
//! hotsheet-plugin-protocol-regen` rewrites `src/gen/`, and `tests/regen.rs` fails when the
//! checked-in files differ from a fresh generation.

use std::fmt::Write as _;
use std::io;
use std::path::Path;

/// The contract files, relative to the crate directory.
pub const PROTO_FILES: &[&str] = &[
    "proto/hotsheet/plugin/v1/envelope.proto",
    "proto/hotsheet/plugin/v1/diagnostics.proto",
    "proto/hotsheet/plugin/v1/ticket_source.proto",
    "proto/hotsheet/plugin/v1/host.proto",
    "proto/hotsheet/plugin/v1/ai_drive.proto",
    "proto/hotsheet/plugin/v1/notifier.proto",
    "proto/hotsheet/plugin/v1/claim_backend.proto",
];

/// The generated files `generate` writes into `out_dir`.
pub const GENERATED_FILES: &[&str] = &["hotsheet.plugin.v1.rs", SERDE_BINDINGS];
const SERDE_BINDINGS: &str = "hotsheet.plugin.v1.serde.rs";

/// Generates prost message types and pbjson canonical-JSON serde impls into `out_dir`.
pub fn generate(crate_dir: &Path, out_dir: &Path) -> io::Result<()> {
    let protoc = protoc_bin_vendored::protoc_bin_path().map_err(io::Error::other)?;
    let scratch = tempfile_dir(out_dir)?;
    let descriptor = scratch.join("descriptor.bin");
    let files: Vec<_> = PROTO_FILES.iter().map(|f| crate_dir.join(f)).collect();
    let mut config = prost_build::Config::new();
    config
        .protoc_executable(protoc)
        .skip_debug([
            ".hotsheet.plugin.v1.TicketSourceConfigureRequest",
            ".hotsheet.plugin.v1.TicketSourceWebhookRequest",
            ".hotsheet.plugin.v1.TicketSourceAuthPrompt",
            ".hotsheet.plugin.v1.TicketSourceCompleteAuthRequest",
            ".hotsheet.plugin.v1.TicketSourceAuthCredentials",
            ".hotsheet.plugin.v1.HostStoreCredentialRequest",
            // HS2-8Q4K4S: the launch environment can carry credentials.
            ".hotsheet.plugin.v1.AiDriveRunRequest",
            ".hotsheet.plugin.v1.AiDriveEnv",
            // HS2-K6GW4E: the status-line input names the session's workspace and model.
            ".hotsheet.plugin.v1.AiDriveStatusLine",
            // HS2-MSZSQ8: delivery settings carry resolved credentials, and the message
            // carries ticket titles and bodies.
            ".hotsheet.plugin.v1.NotifierDeliverRequest",
            ".hotsheet.plugin.v1.NotifierMessage",
            // HS2-DRMG92: every claim-backend request carries resolved credentials.
            ".hotsheet.plugin.v1.ClaimBackendContext",
        ])
        .out_dir(out_dir)
        .service_generator(Box::new(StdioMethods))
        .file_descriptor_set_path(&descriptor);
    config.compile_protos(&files, &[crate_dir.join("proto")])?;
    let bytes = std::fs::read(&descriptor)?;
    std::fs::remove_dir_all(&scratch)?;
    pbjson_build::Builder::new()
        .register_descriptors(&bytes)?
        // HS2-AMJPAW: docs/38 §38.4 ignores unknown fields, as prost does on protobuf.
        .ignore_unknown_fields()
        .out_dir(out_dir)
        .build(&[".hotsheet.plugin.v1"])?;
    // HS2-JPZF33: pbjson emits per-method allowances that this contract does not need.
    // Normalize those directives and trailing spaces before checking the bindings in.
    for file in GENERATED_FILES {
        let path = out_dir.join(file);
        let text = std::fs::read_to_string(&path)?;
        let mut cleaned: String = text
            .lines()
            .filter(|line| *file != SERDE_BINDINGS || !redundant_pbjson_allowance(line))
            .map(|line| {
                let line = line.trim_end();
                if *file == SERDE_BINDINGS {
                    line.replace(
                        "pbjson::private::base64::encode(",
                        concat!(
                            "pbjson::private::base64::Engine::encode(",
                            "&pbjson::private::base64::engine::general_purpose::STANDARD, "
                        ),
                    ) + "\n"
                } else {
                    format!("{line}\n")
                }
            })
            .collect();
        if *file == SERDE_BINDINGS {
            cleaned = rename_unused_field_names(&cleaned);
        }
        if cleaned.is_empty() {
            cleaned.push('\n');
        }
        std::fs::write(&path, cleaned)?;
    }
    Ok(())
}

fn redundant_pbjson_allowance(line: &str) -> bool {
    let attribute = line
        .trim()
        .strip_prefix("#[")
        .and_then(|body| body.strip_suffix(']'));
    matches!(
        attribute,
        Some(
            "allow(clippy::enum_variant_names)"
                | "allow(clippy::needless_borrow)"
                | "allow(clippy::needless_borrows_for_generic_args)"
                | "allow(deprecated)"
                | "allow(unused_variables)"
        )
    )
}

/// HS2-AMJPAW: with unknown fields ignored, an empty message's field visitor never reads
/// the name. Rename that parameter `_value` instead of keeping pbjson's blanket
/// `allow(unused_variables)`.
fn rename_unused_field_names(text: &str) -> String {
    const SIGNATURE: &str = "fn visit_str<E>(self, value: &str)";
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for start in 0..lines.len() {
        if !lines[start].trim_start().starts_with(SIGNATURE) {
            continue;
        }
        let indent = lines[start].len() - lines[start].trim_start().len();
        let Some(end) = (start + 1..lines.len()).find(|&index| {
            let line = &lines[index];
            line.trim() == "}" && line.len() - line.trim_start().len() == indent
        }) else {
            continue;
        };
        if !lines[start + 1..end]
            .iter()
            .any(|line| line.contains("value"))
        {
            lines[start] = lines[start].replacen("value: &str", "_value: &str", 1);
        }
    }
    let mut renamed = lines.join("\n");
    if text.ends_with('\n') {
        renamed.push('\n');
    }
    renamed
}

fn tempfile_dir(near: &Path) -> io::Result<std::path::PathBuf> {
    let dir = near.join(".regen-scratch");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Emits the same name and types for the host, plugin SDK and conformance checks.
struct StdioMethods;

impl prost_build::ServiceGenerator for StdioMethods {
    fn generate(&mut self, service: prost_build::Service, buf: &mut String) {
        let (module, capability) = match service.proto_name.as_str() {
            "TicketSource" => ("ticket_source_methods", "ticket_source"),
            "Host" => ("host_methods", "host"),
            "AiDrive" => ("ai_drive_methods", "ai_drive"),
            "Notifier" => ("notifier_methods", "notifier"),
            "ClaimBackend" => ("claim_backend_methods", "claim_backend"),
            _ => return,
        };
        writeln!(buf, "pub mod {module} {{").expect("writing to a String cannot fail");
        if service.methods.iter().any(|method| method.server_streaming) {
            buf.push_str("use crate::ticket_source::StreamMethod;\n");
        }
        buf.push_str("use crate::ticket_source::UnaryMethod;\n");
        for method in service.methods {
            assert!(
                !method.client_streaming,
                "stdio does not support client streams"
            );
            let method_type = if method.server_streaming {
                "StreamMethod"
            } else {
                "UnaryMethod"
            };
            let constant = method.name.to_ascii_uppercase();
            writeln!(
                buf,
                "pub const {constant}: {method_type}<super::{}, super::{}> = {method_type}::new(\"{capability}.{}\");",
                method.input_type, method.output_type, method.proto_name,
            ).expect("writing to a String cannot fail");
        }
        buf.push_str("}\n");
    }
}
