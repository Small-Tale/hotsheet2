# PTY and size arbitration

From [terminal WebSocket attach](../../hotsheet-server/src/routes/terminals/README.md),
both the in-process server and the detached [broker](broker.rs) reach
`Terminal::claim_size_owned` in [`terminal.rs`](terminal.rs). The terminal
owns the PTY. Its [`SizeArbiter` in `sizing.rs`](sizing.rs) owns the rule that
lets an eligible second viewer change the shared grid.

For the default policy, start with `SizeArbiter::upsert`, which records genuine
interaction, and `SizeArbiter::decide`, which applies the current policy and
resize guards. The last-interacted eligible viewer takes control after the
focus hold. The minimum delta and resize interval govern whether and when the
PTY's dimensions change. A driver change can keep the existing grid. The
terminal queues the new grid and the IDs of the size driver and terminal query
answerer before resizing, so the new answerer is established before the PTY
can emit queries in response to a resize. The
[requirements](../../../docs/06-clients.md#67-terminal-display--multi-viewer-pty-sizing)
describe all policies and how the client renders a differing grid.

Use these existing checks when changing the takeover rule, through the
[repository test paths](../../../docs/CODEBASE-MAP.md).

- **Rust unit** in [`sizing.rs`](sizing.rs). `a_genuine_interaction_takes_over_after_the_hold`
  and `passive_claims_never_take_the_size_from_the_last_interacted_viewport`
  isolate the policy and timing inputs.
- **Real WebSocket** in [`terminal_ws.rs`](../../hotsheet-server/tests/terminal_ws.rs).
  `a_passive_viewer_never_resizes_the_pty_until_its_user_interacts` checks when a
  second connection can change the PTY. The direct and broker
  `receives_the_applied_size_without_claiming` cases check the initial grid for
  a newly attached viewer.
- **Browser** in [`terminal-size-authority.spec.ts`](../../../clients/web/tests/terminal-size-authority.spec.ts).
  The case for HS2-1YX5VS and HS2-0GZZHV uses two viewers, leaves both idle across
  heartbeats, and verifies that the size follows real user input.

[Return to the developer guide](../../../src/README.md#trace-a-web-terminal-to-its-pty).
