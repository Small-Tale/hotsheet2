//! `hotsheet-terminal-broker` (HS2-8HHFHN) — the detached process that owns a project's PTYs
//! so they **survive a server restart**. Usage:
//!
//! ```text
//! hotsheet-terminal-broker <socket-path> <project-id>
//! ```
//!
//! Binds the Unix socket, hosts a `TerminalManager`, and serves the broker protocol until its
//! empty idle grace expires. The server spawns/discovers this per project and routes its
//! `/terminals` ops here.

use hotsheet_terminals::broker::run_broker_entrypoint;

#[tokio::main]
async fn main() {
    // Library crates log through `tracing` (HS2-74JG7Z); without a subscriber this process
    // would drop their warnings. Diagnostics go to stderr; `RUST_LOG` overrides `warn`.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_target(false)
        .log_internal_errors(false)
        .try_init();
    let mut args = std::env::args().skip(1);
    let socket = args.next().unwrap_or_else(|| {
        eprintln!("usage: hotsheet-terminal-broker <socket-path> <project-id>");
        std::process::exit(2);
    });
    let project = args.next().unwrap_or_default();

    eprintln!("hotsheet-terminal-broker: serving project '{project}' on {socket}");
    // Display, not Debug: a labeled startup error names the failing call (HS2-PY4GH2).
    if let Err(error) = run_broker_entrypoint(socket, project).await {
        eprintln!("Error: {error}");
        std::process::exit(1);
    }
}
