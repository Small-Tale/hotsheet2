# Web terminal viewports

From the [developer guide](../../../../src/README.md#trace-a-web-terminal-to-its-pty),
start in [`terminal-viewports.ts`](terminal-viewports.ts). Its controller mounts
viewports for terminal placeholders. A move between visible hosts in the same
render keeps the emulator and its socket. When a viewport goes hidden, parking
retains the emulator and detaches its I/O. Restoring it resumes from the last
applied output position. The controller also evicts warm instances when it
reaches the configured limit.

[`mountTerminalViewport` in `terminal-viewport.ts`](../terminal-viewport.ts)
loads [`terminal-viewport-runtime.ts`](../terminal-viewport-runtime.ts) on demand.
The runtime owns xterm, the viewer's fitted geometry, and the WebSocket lifecycle.
The runtime parks and resumes through events from the viewport controller.

A viewport sends its fitted grid as a size claim. `signalInteraction` in the
runtime reports genuine user interaction once the viewer is ready and visible.
Ordinary heartbeats refresh the lease without changing the last-interacted
viewer. Every viewer receives the applied PTY grid and adapts its presentation
to the space available. To change which events count as interactions, start in
the runtime. To change which viewer gets the PTY grid, follow the
[server and PTY path](../../../../crates/hotsheet-server/src/routes/terminals/README.md).

[`terminal-viewports.test.ts`](terminal-viewports.test.ts) covers viewport
lifecycle. [`terminal-viewport.test.ts`](../terminal-viewport.test.ts) covers
size-claim encoding, and [`terminal-viewport-runtime.test.ts`](../terminal-viewport-runtime.test.ts)
covers runtime geometry, focus and reconnection.
