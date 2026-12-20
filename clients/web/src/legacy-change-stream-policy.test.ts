import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

/**
 * HS2-AD0BXV policy: the legacy change stream (`/ws/sync`, `/ws/poll`) is being removed, so browser
 * specs take their change events from the project's channels (`tests/project-channels-fixture.ts`,
 * or `routeProjectChangeSocket` for a real server). The browser test files below still name the
 * legacy routes. The list only shrinks: a file that stops naming them must leave it, and a new file
 * that names them fails here. `project-channels-fixture.ts` holds the one interim answer to the
 * client's legacy long poll that migrated specs share (HS2-SEZK6F); HS2-S17XGB removes it with the
 * client's legacy stream.
 */
const LEGACY_BROWSER_TEST_FILES: readonly string[] = [
  'bulk-status-sequencing.spec.ts',
  'change-poll-mux.spec.ts',
  'change-stream-project-fixture.ts',
  'change-stream-shared-worker.spec.ts',
  'channel-socket-sharing.spec.ts',
  'client-update-notice.spec.ts',
  'compatibility.spec.ts',
  'contracts.spec.ts',
  'feedback-dismissal-intent.spec.ts',
  'handshake-gap-channel.spec.ts',
  'host-restart-session-recovery.spec.ts',
  'hs1-migration.spec.ts',
  'insecure-origin.ts',
  'legacy-change-poll-idle.ts',
  'milestone-publication.spec.ts',
  'milestone-thresholds.spec.ts',
  'mobile-layout.spec.ts',
  'project-channels-fixture.ts',
  'project-initialization-fixture.ts',
  'project-live-section.spec.ts',
  'project-restore-menu-status.spec.ts',
  'project-sidebar-state.spec.ts',
  'project-startup.spec.ts',
  'project-tab-background-state.spec.ts',
  'project-tab-warm-cache.spec.ts',
  'real-ticket-server.ts',
  'remote-change-cursor.spec.ts',
  'remote-drawer-create.spec.ts',
  'search-edit-focus.spec.ts',
  'setup-refusal-once.spec.ts',
  'stats-host-health.spec.ts',
  'stats-live-state.spec.ts',
  'stream-lifecycle-channel.spec.ts',
  'terminal-connection-attribution.spec.ts',
  'terminal-dashboard-startup.spec.ts',
  'ticket-edit-sequencing.spec.ts',
  'ticket-editor-autosave-transitions.spec.ts',
  'ticket-groups.spec.ts',
  'ticket-selection-refresh.spec.ts',
  'ticket-store-sync-banner.spec.ts',
  'typing-latency-profile.spec.ts',
];

const LEGACY_ROUTE = /ws\\?\/(?:sync|poll)\b/u;
const TESTS = resolve(__dirname, '../tests');

function browserTestFiles(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return browserTestFiles(path);
    return entry.name.endsWith('.ts') ? [relative(TESTS, path).split('\\').join('/')] : [];
  });
}

describe('HS2-AD0BXV legacy change stream in browser tests', () => {
  const naming = browserTestFiles(TESTS)
    .filter((file) => LEGACY_ROUTE.test(readFileSync(join(TESTS, file), 'utf8')))
    .sort();

  it('adds no browser test file that names /ws/sync or /ws/poll', () => {
    expect(naming.filter((file) => !LEGACY_BROWSER_TEST_FILES.includes(file))).toEqual([]);
  });

  it('drops a migrated file from the shrinking list', () => {
    expect(LEGACY_BROWSER_TEST_FILES.filter((file) => !naming.includes(file))).toEqual([]);
    expect([...LEGACY_BROWSER_TEST_FILES].sort()).toEqual(LEGACY_BROWSER_TEST_FILES);
  });
});
