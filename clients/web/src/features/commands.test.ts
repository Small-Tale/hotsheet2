import { signal } from 'kerfjs';
import { expect, it } from 'vitest';

import type { CommandRun } from '../api';
import type { Project } from '../interactions/types';
import { createCommandsController } from './commands';

it('HS2-HVTA1T projects the latest run for the selected command as it settles', () => {
  const commands = createCommandsController({
    projects: signal<Project[]>([]),
    selectedProjectId: signal('synthetic-checkout'),
    storedWorkspacePreferences: { commandGroupExpanded: true, commandGroupsCollapsed: {} },
  });
  commands.commandDefinitions.value = [
    { id: 'check', title: 'Run checks', kind: 'program' },
    { id: 'lint', title: 'Run lint', kind: 'program' },
  ];
  const other: CommandRun = { id: 'other', command_id: 'lint', state: 'failed', output: [] },
    recent: CommandRun = { id: 'recent', command_id: 'check', state: 'running', output: [] },
    earlier: CommandRun = {
      id: 'earlier',
      command_id: 'check',
      state: 'completed',
      exit_code: 0,
      output: [{ seq: 1, stream: 'stdout', text: 'Previous synthetic output' }],
    };
  commands.commandRuns.value = [other, recent, earlier];
  commands.commandDialogId.value = 'check';
  expect(commands.commandRunFor('check')).toEqual(recent);
  expect(String(commands.commandDialogSurface())).toContain('<strong>running</strong>');
  expect(String(commands.commandDialogSurface())).not.toContain('Previous synthetic output');

  const settled: CommandRun = {
    ...recent,
    state: 'completed',
    exit_code: 0,
    output: [{ seq: 1, stream: 'stdout', text: 'Current synthetic output' }],
  };
  commands.commandRuns.value = [other, settled, earlier];
  const output = String(commands.commandDialogSurface());
  expect(commands.commandRunFor('check')).toEqual(settled);
  expect(commands.commandRunFor('lint')).toEqual(other);
  expect(output).toContain('<strong>completed</strong>');
  expect(output).toContain('Exit 0');
  expect(output).toContain('Current synthetic output');
  expect(output).not.toContain('Previous synthetic output');
});
