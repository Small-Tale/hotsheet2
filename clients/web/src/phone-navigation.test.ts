import { describe, expect, it } from 'vitest';

import {
  PHONE_READER_LOADING_KEY,
  PHONE_WORKSPACE_READER,
  phoneNavigationBackLabel,
  phoneNavigationBackTarget,
  phoneNavigationEntries,
  type PhoneNavigationInput,
  phoneReaderViewKey,
} from './phone-navigation';

const closed: PhoneNavigationInput = {
  mobile: true,
  inspectorPushed: false,
  workspaceReaderOpen: false,
  singleSelection: true,
  linkedFrameIds: [],
};

describe('phone navigation stack (HS2-AZTESX)', () => {
  it('pushes nothing on desktop, whatever is open', () => {
    expect(
      phoneNavigationEntries({
        ...closed,
        mobile: false,
        inspectorPushed: true,
        workspaceReaderOpen: true,
        linkedFrameIds: ['a'],
      }),
    ).toEqual([]);
  });

  it('is empty at the root', () => {
    expect(phoneNavigationEntries(closed)).toEqual([]);
    expect(phoneNavigationBackTarget([])).toBeUndefined();
  });

  it('pushes the selected ticket, then linked tickets at any depth, oldest first', () => {
    const entries = phoneNavigationEntries({ ...closed, workspaceReaderOpen: true, linkedFrameIds: ['a', 'b', 'c'] });
    expect(entries.map((entry) => entry.key)).toEqual([
      phoneReaderViewKey(PHONE_WORKSPACE_READER),
      'reader:a',
      'reader:b',
      'reader:c',
    ]);
    expect(phoneNavigationBackTarget(entries)).toEqual({ kind: 'reader', key: 'reader:c', frameId: 'c' });
  });

  it('never pushes the workspace reader for a multi-selection', () => {
    expect(phoneNavigationEntries({ ...closed, workspaceReaderOpen: true, singleSelection: false })).toEqual([]);
  });

  it('keeps linked tickets pushed over a right-rail surface', () => {
    const entries = phoneNavigationEntries({ ...closed, inspectorPushed: true, linkedFrameIds: ['a'] });
    expect(entries.map((entry) => entry.kind)).toEqual(['inspector', 'reader']);
  });

  it('names Back after the view it returns to', () => {
    const names = {
      root: 'Queue',
      entry: (entry: { key: string }) => (entry.key === 'reader:workspace-reader' ? 'HS2-ONE' : 'Other'),
    };
    const one = phoneNavigationEntries({ ...closed, workspaceReaderOpen: true });
    expect(phoneNavigationBackLabel(one, names)).toBe('Back to Queue');
    const two = phoneNavigationEntries({ ...closed, workspaceReaderOpen: true, linkedFrameIds: ['a'] });
    expect(phoneNavigationBackLabel(two, names)).toBe('Back to HS2-ONE');
  });

  it("pushes a pending open's loading view on top, named by its ticket, and Back targets it (HS2-SJ3CAD)", () => {
    const entries = phoneNavigationEntries({ ...closed, linkedFrameIds: ['a'], pendingReaderSlug: 'HS2-LOAD01' });
    expect(entries.at(-1)).toEqual({ kind: 'loading', key: PHONE_READER_LOADING_KEY, slug: 'HS2-LOAD01' });
    expect(phoneNavigationBackTarget(entries)).toEqual(entries.at(-1));
    expect(phoneNavigationEntries({ ...closed, mobile: false, pendingReaderSlug: 'HS2-LOAD01' })).toEqual([]);
    expect(phoneNavigationEntries({ ...closed, pendingReaderSlug: 'HS2-LOAD01' })).toHaveLength(1);
  });
});
