import { describe, expect, it } from 'vitest';

import { remoteTabToReveal } from './remote-tab-reveal';

const settled = {
  restoreSettled: true,
  selectedProjectId: '',
  selectedRestoreRoot: '',
  projects: [{ id: 'remote-a' }, { id: 'remote-b' }],
  opening: () => false,
  placeholderIds: ['placeholder-1'],
};

describe('remoteTabToReveal (HS2-A3J61P)', () => {
  it('reveals the first opened project, else the first placeholder', () => {
    expect(remoteTabToReveal(settled)).toEqual({ kind: 'project', project: { id: 'remote-a' } });
    expect(remoteTabToReveal({ ...settled, projects: [] })).toEqual({
      kind: 'placeholder',
      placeholderId: 'placeholder-1',
    });
    expect(remoteTabToReveal({ ...settled, projects: [], placeholderIds: [] })).toBeUndefined();
  });

  it('leaves a project whose open is still in flight to that open', () => {
    const opening = (id: string) => id === 'remote-a';
    expect(remoteTabToReveal({ ...settled, opening })).toBeUndefined();
    // Once the open has finished the project is revealed as usual.
    expect(remoteTabToReveal({ ...settled, opening: () => false })).toEqual({
      kind: 'project',
      project: { id: 'remote-a' },
    });
  });

  it('reveals nothing before the local restore settles or while a tab is chosen', () => {
    expect(remoteTabToReveal({ ...settled, restoreSettled: false })).toBeUndefined();
    expect(remoteTabToReveal({ ...settled, selectedProjectId: 'local' })).toBeUndefined();
    expect(remoteTabToReveal({ ...settled, selectedRestoreRoot: '/work/local' })).toBeUndefined();
  });
});
