<!-- hotsheet:begin section=sandbox-recovery v=2 -->

## Launched-session sandbox recovery

For FSEvents, DNS or Mach-port trouble, run `hotsheet-cli doctor host` in the
affected terminal (HS2-V0WMCD).

If a launched `hotsheet-cli` gets `Operation not permitted (os error 1)` opening
the store, use the configured `hotsheet_*` MCP tools with the same claim, actor,
notes and completion workflow. A sibling `<repo>.hs2` may be outside the sandbox.
Check store health independently of that access error.

For browser launch EPERM or mach-port denial, retry Chromium or WebKit with
approved unsandboxed execution. If approval or a browser is unavailable, record
the gate as blocked (HS2-DVZXSD).

<!-- hotsheet:end section=sandbox-recovery -->
