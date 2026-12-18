// HS2-3PX1E4: the Vitest files that launch the real debug hotsheet-cli, hotsheet-server,
// or hotsheet-migrate binaries. They form the `binaries` Vitest project, the only one whose
// globalSetup runs the cargo build (HS2-A0M8CM), so runs that select none of them skip it.
// `scripts/vitest-binary-suites.test.mjs` fails when a test file launches a binary but is not
// listed here.
export const BINARY_SUITES = [
  'scripts/browser-slots.e2e.test.mjs',
  'scripts/feedback-journal-restart.e2e.test.mjs',
  'scripts/local-host.e2e.test.mjs',
  'scripts/migration-live-owner.e2e.test.mjs',
  'scripts/orchestration-policy.e2e.test.mjs',
  'scripts/project-reopen-trace.e2e.test.mjs',
  'scripts/real-ticket-server-owner.e2e.test.mjs',
  'scripts/resource-claims-git-ref.e2e.test.mjs',
  'scripts/shared-host-permission-hook.e2e.test.mjs',
  'scripts/stable-dev.e2e.test.mjs',
  'src/checkouts-server-integration.test.ts',
  'src/hs1-backup.test.ts',
  'src/change-stream-server-integration.test.ts',
  'src/migration-server-integration.test.ts',
  'src/remote-auth-lifecycle-integration.test.ts',
  'src/remote-auth-server-integration.test.ts',
  'src/remote-auth-transports.test.ts',
  'src/remote-project-parity.test.ts',
  'src/remote-discovery-integration.test.ts',
];

/**
 * The `expect.poll` bound for the binary suites (HS2-H438BK). They poll state a real server
 * writes after a background pass that runs git subprocesses, and on a busy host such a pass
 * took up to about 3 s after its kick, past Vitest's 1 s default. A poll still returns as soon
 * as the state matches; the bound only limits how long a broken expectation waits.
 */
export const BINARY_SUITE_POLL_TIMEOUT_MS = 20_000;

/** Files the detector flags that never launch a real binary, with the reason. */
export const NOT_BINARY_SUITES = {
  'src/migration-lock.test.ts': 'points HOTSHEET_MIGRATE_BIN at a missing path to assert the not-built error',
  'scripts/vitest-build-binaries.test.mjs': 'holds detector fixtures; its nested Vitest runs use a fake cargo',
  'scripts/test-ai-tool-isolation.test.mjs':
    'holds the HS2-VDQTJ8 server-launch detector patterns; it only reads sources',
};

/** A binary reference: a debug binary path, the real ticket-server harness, or the live-server gate. */
const BINARY_REFERENCE =
  /target\/debug\/hotsheet-|'target', 'debug'|cargoDebugBinary\(|migrateBinary\(|realTicketServer|HOTSHEET_LIVE_SERVER|HOTSHEET_LIVE_REMOTE/;
/** A process launch; pure tests that only compute binary paths do not need the binaries. */
const PROCESS_LAUNCH = /\b(spawn|spawnSync|execFile|execFileAsync|execFileSync|runGitCommand)\b/;

/** Whether a test file's source both names a real binary and launches a process. */
export function launchesTestBinaries(source) {
  return BINARY_REFERENCE.test(source) && PROCESS_LAUNCH.test(source);
}
