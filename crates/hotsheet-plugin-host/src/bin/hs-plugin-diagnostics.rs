//! A plugin that answers the `diagnostics` capability over stdin/stdout (docs/38 §38.11).
//! Hot Sheet's supervisor tests run it as a real child process; plugin authors can use it
//! to see the protocol in action.
//!
//! Flags (for fault injection in tests):
//! * `--transports json,protobuf` — the transports it speaks (default: both)
//! * `--capability <name>` — report this capability instead of `diagnostics` (repeatable)
//! * `--exit-before-hello` — exit at once, before reading the handshake
//! * `--exit-after-hello` — read the flushed handshake and exit without answering
//! * `--hang-at-hello` — read the handshake and never answer
//! * `--stderr <text>` — write a line to stderr first
//! * `--ticket-source-probe` — answer configured ticket-source test calls
//! * `--echo-stderr` — also write each `diagnostics.Echo` text to stderr (HS2-MSZSQ8)
//! * `--environment-names` — print sorted environment names as JSON and exit

use std::sync::Arc;

use hotsheet_plugin_protocol::diagnostics::{CAPABILITY, DiagnosticsHandler};
use hotsheet_plugin_protocol::serve::{Handler, ServeOptions, serve};
use hotsheet_plugin_protocol::{Transport, v1};

#[path = "hs-plugin-diagnostics/ticket_source_grouped.rs"]
mod ticket_source_grouped;
#[path = "hs-plugin-diagnostics/ticket_source_probe.rs"]
mod ticket_source_probe;

fn main() {
    let mut transports = vec![Transport::Protobuf, Transport::Json];
    let mut capabilities = Vec::new();
    let mut ticket_source_probe = false;
    let mut echo_stderr = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--environment-names" => {
                // HS2-QNVN0V: compare the same native executable after env_clear;
                // values never leave this process through the diagnostic.
                let mut names: Vec<_> = std::env::vars_os()
                    .map(|(name, _)| name.to_string_lossy().into_owned())
                    .collect();
                names.sort();
                serde_json::to_writer(std::io::stdout().lock(), &names)
                    .expect("write environment names");
                return;
            }
            "--transports" => {
                transports = args
                    .next()
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(Transport::parse)
                    .collect();
            }
            "--capability" => capabilities.push(args.next().unwrap_or_default()),
            "--exit-before-hello" => std::process::exit(3),
            "--exit-after-hello" => {
                let mut line = String::new();
                std::io::stdin()
                    .read_line(&mut line)
                    .expect("read test hello");
                assert!(line.ends_with('\n'), "expected a complete test hello");
                std::process::exit(3);
            }
            "--hang-at-hello" => {
                let mut line = String::new();
                // Read the hello so the host is not blocked writing it, then hang.
                let _ = std::io::stdin().read_line(&mut line);
                loop {
                    std::thread::park();
                }
            }
            "--ticket-source-probe" => ticket_source_probe = true,
            "--echo-stderr" => echo_stderr = true,
            "--stderr" => eprintln!("{}", args.next().unwrap_or_default()),
            other => {
                eprintln!("unknown flag {other}");
                std::process::exit(2);
            }
        }
    }
    let handler: Arc<dyn Handler> = if ticket_source_probe {
        if capabilities.is_empty() {
            capabilities.push(hotsheet_plugin_protocol::ticket_source::CAPABILITY.to_string());
        }
        Arc::new(ticket_source_probe::TicketSourceProbe::default())
    } else {
        if capabilities.is_empty() {
            capabilities.push(CAPABILITY.to_string());
        }
        if echo_stderr {
            Arc::new(EchoToStderr)
        } else {
            Arc::new(DiagnosticsHandler)
        }
    };
    let options = ServeOptions {
        version: env!("CARGO_PKG_VERSION").to_string(),
        capabilities: capabilities
            .into_iter()
            .map(|name| v1::Capability {
                name,
                features: Vec::new(),
            })
            .collect(),
        transports,
    };
    if let Err(error) = serve(std::io::stdin(), std::io::stdout(), &options, handler) {
        eprintln!("diagnostics plugin: {error}");
        std::process::exit(1);
    }
}

/// `diagnostics` that also logs each echoed text, so a test can see whether the host
/// redacts a secret the request carried (HS2-MSZSQ8).
struct EchoToStderr;

impl Handler for EchoToStderr {
    fn call(
        &self,
        method: &str,
        request: hotsheet_plugin_protocol::Payload,
        ctx: &hotsheet_plugin_protocol::serve::CallContext,
    ) -> Result<hotsheet_plugin_protocol::Payload, hotsheet_plugin_protocol::PluginError> {
        if method == hotsheet_plugin_protocol::diagnostics::method::ECHO {
            let echo: v1::EchoRequest = request.decode()?;
            eprintln!("echo: {}", echo.text);
            return Ok(ctx.reply(&v1::EchoResponse {
                text: echo.text,
                data: echo.data,
            }));
        }
        DiagnosticsHandler.call(method, request, ctx)
    }
}
