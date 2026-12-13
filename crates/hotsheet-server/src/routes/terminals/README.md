# Terminal WebSocket attach

The [web viewport](../../../../../clients/web/src/features/README.md) opens a
same-origin terminal URL. The [`terminal-ws-bridge.ts`](../../../../../clients/web/src/terminal-ws-bridge.ts)
bridge, installed by [`vite.config.ts`](../../../../../clients/web/vite.config.ts),
resolves the authenticated upstream through
[`project-bridge.ts`](../../../../../clients/web/src/project-bridge.ts) and
forwards the negotiated replay options. The server credential stays upstream.

[`attach_terminal` in `attach.rs`](attach.rs) upgrades the authenticated
request. In-process terminals use `terminal_attach_loop` and the server's
terminal instance. Detached terminals use `broker_attach_loop` and a streaming
connection to the [terminal broker](../../../../hotsheet-terminals/src/broker.rs),
which owns the PTY. Both paths attach to an existing terminal. Each connection
owns its viewer claim and releases it on disconnect.

To change when a second viewer can take the grid, follow the
[PTY and size arbiter](../../../../hotsheet-terminals/src/README.md). To change
what a viewer receives on attach, start with the replay writer below.

The writer delivers the initial replay and applied grid before live output.
[`replay.rs`](replay.rs) owns legacy and negotiated replay frame formats. The
[replay requirements](../../../../../docs/06-clients.md#679-attach-replay-negotiation)
explain capped and compressed replay, resume and full-replay fallback.
[`terminal_replay.rs`](../../../tests/terminal_replay.rs) tests the direct and
broker paths. [`terminal_ws.rs`](../../../tests/terminal_ws.rs) tests the applied
grid after replay and later size decisions.
