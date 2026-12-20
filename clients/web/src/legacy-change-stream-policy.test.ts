import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

/**
 * HS2-AD0BXV policy: the legacy change stream (`/ws/sync`, `/ws/poll`) is being removed, so browser
 * specs take their change events from the project's channels (`tests/project-channels-fixture.ts`,
 * or `routeProjectChangeSocket` for a real server). The browser test files below still name the
 * legacy routes. The list only shrinks: a file that stops naming them must leave it, and a new file
 * that names them fails here.
 */
const LEGACY_BROWSER_TEST_FILES: readonly string[] = [
  'advanced-search.spec.ts',
  'bulk-status-sequencing.spec.ts',
  'change-poll-mux.spec.ts',
  'change-stream-project-fixture.ts',
  'change-stream-shared-worker.spec.ts',
  'channel-socket-sharing.spec.ts',
  'client-update-notice.spec.ts',
  'command-group-chevron-alignment.spec.ts',
  'compatibility.spec.ts',
  'contracts.spec.ts',
  'drawer-tab-order.spec.ts',
  'drive-default-ai.spec.ts',
  'feedback-choice-groups.spec.ts',
  'feedback-dismissal-intent.spec.ts',
  'gallery-shortcuts.spec.ts',
  'grid-sidebar-pages.spec.ts',
  'grid-sidebar-shared-store.spec.ts',
  'grid-sidebar-surface.spec.ts',
  'handshake-gap-channel.spec.ts',
  'host-permission-replay.spec.ts',
  'host-restart-session-recovery.spec.ts',
  'hs1-migration.spec.ts',
  'insecure-origin.ts',
  'keyboard-shortcuts.spec.ts',
  'layered-projects-fixture.ts',
  'legacy-change-poll-idle.ts',
  'markdown-click-edit.spec.ts',
  'milestone-publication.spec.ts',
  'milestone-thresholds.spec.ts',
  'minimized-readers.spec.ts',
  'mobile-layout.spec.ts',
  'mobile-project-fixture.ts',
  'note-attachment-gallery.spec.ts',
  'note-header-fit.spec.ts',
  'pairing-requests-notice.spec.ts',
  'project-chat-scope.spec.ts',
  'project-initialization-fixture.ts',
  'project-live-section.spec.ts',
  'project-restore-menu-status.spec.ts',
  'project-sidebar-state.spec.ts',
  'project-startup.spec.ts',
  'project-tab-background-state.spec.ts',
  'project-tab-warm-cache.spec.ts',
  'rail-project-switcher-minimized.spec.ts',
  'real-ticket-server.spec.ts',
  'real-ticket-server.ts',
  'remote-change-cursor.spec.ts',
  'remote-drawer-create.spec.ts',
  'remote-follow-up-link.spec.ts',
  'repository-setup.spec.ts',
  'saved-views.spec.ts',
  'search-edit-focus.spec.ts',
  'search-scope.spec.ts',
  'search-typing-coalescing.spec.ts',
  'setup-refusal-once.spec.ts',
  'shell-composition.spec.ts',
  'standby.spec.ts',
  'stats-host-health.spec.ts',
  'stats-live-state.spec.ts',
  'stream-lifecycle-channel.spec.ts',
  'terminal-connection-attribution.spec.ts',
  'terminal-dashboard-startup.spec.ts',
  'terminal-drawer-bounds.spec.ts',
  'terminal-feedback-fixture.ts',
  'terminal-grid-fixture.ts',
  'terminal-instance-move.spec.ts',
  'terminal-liveness.spec.ts',
  'terminal-project-switch.spec.ts',
  'terminal-safari.spec.ts',
  'terminal-size-authority.spec.ts',
  'terminal-zoom-refit.spec.ts',
  'ticket-close.spec.ts',
  'ticket-detail-refresh-race.spec.ts',
  'ticket-edit-sequencing.spec.ts',
  'ticket-editor-autosave-transitions.spec.ts',
  'ticket-group-cross-project-lock.spec.ts',
  'ticket-groups.spec.ts',
  'ticket-link-best-copy.spec.ts',
  'ticket-selection-refresh.spec.ts',
  'ticket-selection-sources.spec.ts',
  'ticket-store-sync-banner.spec.ts',
  'ticket-timeline-usage.spec.ts',
  'tickets-channel-changes.spec.ts',
  'typing-latency-profile.spec.ts',
  'webkit-memory.spec.ts',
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
