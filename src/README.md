# Developer guide

Start with the build root for the part of Hot Sheet you want to change.

| Area                                | Build root                                                                | Where to go next                                                                                       |
| ----------------------------------- | ------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| Rust server, CLI, and shared crates | [`Cargo.toml`](../Cargo.toml)                                             | The [server](../crates/hotsheet-server), [CLI](../crates/hotsheet-cli), and [shared crates](../crates) |
| Browser client                      | [`clients/web/package.json`](../clients/web/package.json)                 | The [web source](../clients/web/src) and [Playwright specs](../clients/web/tests)                      |
| Tauri desktop host                  | [`clients/web/src-tauri/Cargo.toml`](../clients/web/src-tauri/Cargo.toml) | The [desktop source](../clients/web/src-tauri/src) around the web client                               |
| Hot Sheet 1 migrator                | [`migrator/package.json`](../migrator/package.json)                       | The [migrator README](../migrator/README.md)                                                           |

The browser and desktop client use the Rust server API. The CLI shares Rust
workflows with that server. A ticket provider owns its records, and the index
serves queries over them. See the [architecture](../docs/01-architecture.md) and
[codebase map](../docs/CODEBASE-MAP.md) for the broader system. For a Rust ticket
lifecycle example, [trace startup chat claim recovery](../crates/hotsheet-ticketing/src/README.md#trace-startup-chat-claim-recovery).

## Trace a web terminal to its PTY

1. [Web viewport source](../clients/web/src/features/README.md) explains what
   mounts, what stays warm when parked, and when xterm opens a socket.
2. [Server attach source](../crates/hotsheet-server/src/routes/terminals/README.md)
   follows the bridge, replay and live frames to the owning process.
3. [PTY and size arbitration source](../crates/hotsheet-terminals/src/README.md)
   traces a second viewer taking the grid and names the tests that verify it.

The [multi-viewer terminal requirements](../docs/06-clients.md#67-terminal-display--multi-viewer-pty-sizing)
cover size policy, rendering, and replay compatibility. The sequence follows one
existing terminal and the interaction that gives a second viewer control of its
size. It uses the [project's Mermaid convention](../docs/diagrams/README.md#1-mermaid--for-flowcharts--sequences--simple-graphs).

```mermaid
sequenceDiagram
    participant A as First viewer
    participant B as Second viewer
    participant W as WebSocket bridge
    participant S as Server attach route
    participant P as PTY owner
    A->>W: Attach after xterm loads
    W->>S: Open authenticated upstream
    alt In-process terminal
        S->>P: Attach to server-owned PTY
    else Detached terminal
        S->>P: Attach through broker socket
    end
    P-->>S: Replay and applied grid
    S-->>W: Ordered attach frames
    W-->>A: Replay, grid, then live output
    B->>W: Attach to the same terminal
    W->>S: Open a second upstream
    S->>P: Attach a second viewer
    P-->>B: Replay and current grid through the bridge
    B->>W: Send an eligible interacting size claim
    W->>S: Forward size claim
    S->>P: Pass claim to the size arbiter
    P->>P: Queue grid, size driver and query answerer
    P->>P: Resize the PTY if the grid changes
    P-->>A: Deliver the queued grid through the bridge
    P-->>B: Deliver the queued grid through the bridge
```

## Trace a remote Jobs action and refresh

[Web client source](../clients/web/src/README.md#remote-jobs) follows Cancel from
its inspector control to the hosting server. It also shows where to diagnose a
stale Jobs list after the remote host updates a Job.
