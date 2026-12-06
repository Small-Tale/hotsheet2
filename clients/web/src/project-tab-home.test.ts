import { describe, expect, it } from 'vitest';

import type { WorkspaceViewMode } from './components/workspace-controls';
import { reselectReturnsHome } from './project-tab-home';

describe('re-selecting the current project tab (HS2-QZZ4JB)', () => {
  it('returns home from sidebar views and keeps switcher views', () => {
    const modes: Record<WorkspaceViewMode, boolean> = {
      settings: true,
      notifications: true,
      milestones: true,
      list: false,
      board: false,
      workers: false,
      orchestration: false,
    };
    for (const [mode, home] of Object.entries(modes))
      expect(reselectReturnsHome(mode as WorkspaceViewMode), mode).toBe(home);
  });
});
