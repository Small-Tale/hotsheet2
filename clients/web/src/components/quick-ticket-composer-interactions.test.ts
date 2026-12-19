import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { flushDraftInputs } from '../draft-input-coalescing';
import { defined } from '../test-defined';
import { NEW_TICKET_ATTACHMENT_PICKER } from './quick-ticket-composer';
import { wireQuickTicketComposer } from './quick-ticket-composer-interactions';
import { wireTicketRowUpNextToggle } from './ticket-collection-interactions';

interface Registration {
  event: string;
  selector: string;
  handle: (event: unknown, target: unknown) => unknown;
}
const registrations = vi.hoisted(() => [] as Registration[]);
const pickers = vi.hoisted(() => [] as ((change: { id: string; files: File[] }) => void)[]);
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ event, selector, handle });
    return () => undefined;
  },
  delegateCapture: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ event: `capture:${event}`, selector, handle });
    return () => undefined;
  },
}));
vi.mock('@kerfjs/ui/wire-file-pickers', () => ({
  wireFilePickers: (_root: unknown, options: { onFiles: (change: { id: string; files: File[] }) => void }) => {
    pickers.push(options.onFiles);
    return () => undefined;
  },
}));
const handler = (event: string, selector: string) =>
  registrations.find((item) => item.event === event && item.selector.includes(selector))!.handle;
const cancelable = (extra: Record<string, unknown> = {}) => ({
  preventDefault: vi.fn(),
  stopPropagation: vi.fn(),
  target: { closest: () => null },
  ...extra,
});

describe('wireQuickTicketComposer (HS2-NRW5ZR)', () => {
  let expanded = false,
    closing = false,
    submitting = false,
    ticketDrag = false;
  const bindings = {
    expand: vi.fn(() => {
      expanded = true;
      closing = false;
    }),
    expanded: () => expanded,
    canHide: () => !submitting,
    closeRequested: vi.fn(() => {
      closing = true;
      expanded = false;
    }),
    closing: () => closing,
    closed: vi.fn(() => {
      closing = false;
    }),
    dismissed: vi.fn(),
    setTitle: vi.fn(),
    setDetails: vi.fn(),
    setCategory: vi.fn(),
    setSource: vi.fn(),
    toggleDestination: vi.fn(),
    setDestinationOptionsOpen: vi.fn(),
    setPriority: vi.fn(),
    setMilestone: vi.fn(),
    chooseDestination: vi.fn(),
    addFiles: vi.fn(),
    removeAttachment: vi.fn(),
    clearAttachments: vi.fn(),
    draggingTickets: () => ticketDrag,
    submit: vi.fn(),
    minimize: vi.fn(),
  };
  wireQuickTicketComposer({} as HTMLElement, bindings);

  it('routes the draft fields, the destination control, attachment removal, and submit', () => {
    handler('input', 'new-ticket-title')({}, { value: 'Title' });
    handler('input', 'new-ticket-details')({}, { value: 'Body' });
    handler('change', 'new-ticket-category')({}, { value: 'bug' });
    handler('change', 'new-ticket-source')({}, { value: '' });
    handler('change', 'new-ticket-source')({}, { value: 'git' });
    handler('click', 'toggle-new-ticket-destination')({}, {});
    handler('change', 'new-ticket-priority')({}, { value: 'high' });
    // HS2-SMH0K5: menu choices report their destination; an unknown value is ignored.
    handler('click', 'choose-new-ticket-destination')({}, { getAttribute: () => 'backlog' });
    handler('click', 'choose-new-ticket-destination')({}, { getAttribute: () => 'up-next' });
    handler('click', 'choose-new-ticket-destination')({}, { getAttribute: () => 'started' });
    handler('click', 'remove-new-ticket-attachment')({}, { dataset: { pendingAttachmentId: 'a' } });
    handler('click', 'clear-new-ticket-attachments')({}, {});
    const submit = cancelable();
    handler('submit', 'create-ticket-form')(submit, {});
    expect(bindings.setTitle).toHaveBeenCalledWith('Title');
    expect(bindings.setDetails).toHaveBeenCalledWith('Body');
    expect(bindings.setCategory).toHaveBeenCalledWith('bug');
    expect(bindings.setSource.mock.calls).toEqual([[undefined], ['git']]);
    expect(bindings.toggleDestination).toHaveBeenCalledTimes(1);
    expect(bindings.setPriority).toHaveBeenCalledWith('high');
    expect(bindings.chooseDestination.mock.calls).toEqual([['backlog'], ['up-next']]);
    expect(bindings.removeAttachment).toHaveBeenCalledWith('a');
    expect(bindings.clearAttachments).toHaveBeenCalledTimes(1);
    expect(submit.preventDefault).toHaveBeenCalled();
    expect(bindings.submit).toHaveBeenCalledTimes(1);
  });

  it('HS2-3JR0ZH minimizes from its control without taking focus, and its later close is no dismissal', () => {
    const press = cancelable();
    handler('mousedown', 'minimize-ticket-composer')(press, {});
    expect(press.preventDefault).toHaveBeenCalledTimes(1);
    handler('click', 'minimize-ticket-composer')({}, {});
    expect(bindings.minimize).toHaveBeenCalledTimes(1);
    // Minimizing collapses the composer without a close request, so its native close keeps the draft.
    const popup = {};
    expanded = false;
    handler('capture:close', 'quick-ticket-composer')({ target: popup }, popup);
    expect(bindings.closed).not.toHaveBeenCalled();
    expect(bindings.dismissed).not.toHaveBeenCalled();
  });

  it('HS2-CR912H refuses a close request while submitting and resets the draft once the dialog has closed', () => {
    const popup = {};
    expanded = true;
    submitting = true;
    const refused = cancelable({ target: popup });
    handler('capture:kui-request-close', 'quick-ticket-composer')(refused, popup);
    expect(refused.preventDefault).toHaveBeenCalledTimes(1);
    expect(bindings.closeRequested).not.toHaveBeenCalled();
    expect(expanded).toBe(true);
    submitting = false;
    // A nested control's close request is not the composer's.
    handler('capture:kui-request-close', 'quick-ticket-composer')(cancelable({ target: {} }), popup);
    expect(bindings.closeRequested).not.toHaveBeenCalled();
    const accepted = cancelable({ target: popup });
    handler('capture:kui-request-close', 'quick-ticket-composer')(accepted, popup);
    expect(accepted.preventDefault).not.toHaveBeenCalled();
    // The open state clears at once so the controlled-open pass cannot reopen it; the draft stays.
    expect(bindings.closeRequested).toHaveBeenCalledTimes(1);
    expect(expanded).toBe(false);
    expect(bindings.dismissed).not.toHaveBeenCalled();
    handler('capture:close', 'quick-ticket-composer')({ target: {} }, popup);
    expect(bindings.dismissed).not.toHaveBeenCalled();
    handler('capture:close', 'quick-ticket-composer')({ target: popup }, popup);
    expect(bindings.closed).toHaveBeenCalledTimes(1);
    expect(bindings.dismissed).toHaveBeenCalledTimes(1);
    // A second close without a new request changes nothing.
    handler('capture:close', 'quick-ticket-composer')({ target: popup }, popup);
    expect(bindings.dismissed).toHaveBeenCalledTimes(1);
  });

  it('HS2-791W19 keeps a draft reopened during the exit motion, and ignores a request while collapsed', () => {
    bindings.dismissed.mockClear();
    bindings.closeRequested.mockClear();
    const popup = {};
    expanded = false;
    handler('capture:kui-request-close', 'quick-ticket-composer')(cancelable({ target: popup }), popup);
    expect(bindings.closeRequested).not.toHaveBeenCalled();
    expanded = true;
    handler('capture:kui-request-close', 'quick-ticket-composer')(cancelable({ target: popup }), popup);
    expect(closing).toBe(true);
    // Reopening reverses Kerf's exit, and the host forgets the request.
    bindings.expand();
    handler('capture:close', 'quick-ticket-composer')({ target: popup }, popup);
    expect(bindings.dismissed).not.toHaveBeenCalled();
    // A request then a reopen then a later minimize's close still keeps the draft.
    expanded = false;
    handler('capture:close', 'quick-ticket-composer')({ target: popup }, popup);
    expect(bindings.dismissed).not.toHaveBeenCalled();
  });

  it('stages files the Kerf trigger and drop zone report, ignoring other pickers and empty picks', () => {
    bindings.addFiles.mockClear();
    const picked = [{ name: 'b' } as File];
    defined(pickers[0])({ id: NEW_TICKET_ATTACHMENT_PICKER, files: picked });
    defined(pickers[0])({ id: 'other', files: picked });
    defined(pickers[0])({ id: NEW_TICKET_ATTACHMENT_PICKER, files: [] });
    expect(bindings.addFiles.mock.calls).toEqual([[picked]]);
  });

  it('accepts a file drag on the enter alone, for WebKit (HS2-1CW64N)', () => {
    expect(handler('dragenter', 'new-ticket-drop-target')).toBe(handler('dragover', 'new-ticket-drop-target'));
    const target = { dataset: {} as Record<string, string> };
    ticketDrag = false;
    const enter = cancelable();
    handler('dragenter', 'new-ticket-drop-target')(enter, target);
    expect(enter.preventDefault).toHaveBeenCalledOnce();
    expect(target.dataset.dragging).toBe('true');
  });

  it('drops files onto a collapsed composer by expanding it first, and ignores ticket drags', () => {
    bindings.addFiles.mockClear();
    bindings.expand.mockClear();
    expanded = false;
    const target = { dataset: {} as Record<string, string> };
    ticketDrag = true;
    const ignored = cancelable();
    handler('dragover', 'new-ticket-drop-target')(ignored, target);
    handler('drop', 'new-ticket-drop-target')(ignored, target);
    expect(ignored.preventDefault).not.toHaveBeenCalled();
    ticketDrag = false;
    handler('dragover', 'new-ticket-drop-target')(cancelable(), target);
    expect(target.dataset.dragging).toBe('true');
    handler('dragleave', 'new-ticket-drop-target')({}, target);
    expect(target.dataset.dragging).toBeUndefined();
    handler('drop', 'new-ticket-drop-target')(cancelable({ dataTransfer: { files: { length: 0 } } }), target);
    const files = { length: 1 } as FileList;
    handler('drop', 'new-ticket-drop-target')(cancelable({ dataTransfer: { files } }), target);
    handler('drop', 'new-ticket-drop-target')(cancelable({ dataTransfer: { files } }), target);
    expect(bindings.expand).toHaveBeenCalledTimes(1);
    expect(bindings.addFiles.mock.calls).toEqual([[files], [files]]);
    // A drop on the Kerf FileDropZone is staged by its own wiring, never twice (HS2-RB7KXZ).
    handler('drop', 'new-ticket-drop-target')(
      cancelable({ dataTransfer: { files }, target: { closest: () => ({}) } }),
      target,
    );
    expect(bindings.addFiles).toHaveBeenCalledTimes(2);
    handler('click', 'expand-ticket-composer')({}, target);
    expect(bindings.expand).toHaveBeenCalledTimes(2);
  });
});

describe('wireQuickTicketComposer typing coalescing (HS2-458QGG)', () => {
  const log: string[] = [];
  let expanded = true,
    closing = false;
  const first = registrations.length;
  wireQuickTicketComposer({} as HTMLElement, {
    expand: () => {
      expanded = true;
      closing = false;
      log.push('expand');
    },
    expanded: () => expanded,
    canHide: () => true,
    closeRequested: () => {
      closing = true;
      expanded = false;
      log.push('closeRequested');
    },
    closing: () => closing,
    closed: () => {
      closing = false;
    },
    dismissed: () => log.push('dismissed'),
    setTitle: (title) => log.push(`title:${title}`),
    setDetails: (details) => log.push(`details:${details}`),
    setCategory: () => undefined,
    setSource: () => undefined,
    toggleDestination: () => undefined,
    setDestinationOptionsOpen: () => undefined,
    setPriority: () => undefined,
    setMilestone: () => undefined,
    chooseDestination: () => undefined,
    addFiles: () => undefined,
    removeAttachment: () => undefined,
    clearAttachments: () => undefined,
    submit: () => log.push('submit'),
    minimize: () => log.push('minimize'),
  });
  const own = (event: string, selector: string) =>
    registrations.slice(first).find((item) => item.event === event && item.selector.includes(selector))!.handle;
  const type = (field: 'title' | 'details', text: string) => {
    for (let end = 1; end <= text.length; end += 1)
      own('input', `new-ticket-${field}`)({}, { value: text.slice(0, end) });
  };
  beforeEach(() => {
    vi.useFakeTimers();
    log.length = 0;
    expanded = true;
    closing = false;
  });
  afterEach(() => {
    flushDraftInputs();
    vi.useRealTimers();
  });

  it('shows keys natively and publishes only the latest text once typing pauses', () => {
    type('title', 'Fast');
    vi.advanceTimersByTime(100);
    type('title', 'Faster');
    vi.advanceTimersByTime(100);
    expect(log).toEqual([]);
    vi.advanceTimersByTime(60);
    expect(log).toEqual(['title:Faster']);
    // An edit after the publish starts a new pause, and empty-then-refill publishes both.
    own('input', 'new-ticket-title')({}, { value: '' });
    vi.advanceTimersByTime(150);
    type('title', 'Again');
    vi.advanceTimersByTime(150);
    expect(log).toEqual(['title:Faster', 'title:', 'title:Again']);
  });

  it('keeps title and details apart through interleaved typing', () => {
    type('title', 'T');
    type('details', 'D');
    type('title', 'Ti');
    vi.advanceTimersByTime(150);
    expect(log.sort()).toEqual(['details:D', 'title:Ti']);
  });

  it('publishes pending text when a field loses focus, then nothing more at the pause', () => {
    type('details', 'Body text');
    own('focusout', 'new-ticket-details')({}, {});
    expect(log).toEqual(['details:Body text']);
    vi.advanceTimersByTime(500);
    expect(log).toEqual(['details:Body text']);
  });

  it('flushes typed text before a submit, so type-then-Enter creates the whole title', () => {
    type('title', 'Created at once');
    type('details', 'With details');
    own('submit', 'create-ticket-form')(cancelable(), {});
    expect(log).toEqual(['title:Created at once', 'details:With details', 'submit']);
  });

  it('flushes before a minimize and before a close request', () => {
    type('title', 'Kept while minimized');
    own('click', 'minimize-ticket-composer')({}, {});
    expect(log).toEqual(['title:Kept while minimized', 'minimize']);
    log.length = 0;
    const popup = {};
    type('title', 'Typed then closed');
    own('capture:kui-request-close', 'quick-ticket-composer')(cancelable({ target: popup }), popup);
    expect(log).toEqual(['title:Typed then closed', 'closeRequested']);
  });

  it('drops text typed during the exit motion once the draft is dismissed', () => {
    const popup = {};
    own('capture:kui-request-close', 'quick-ticket-composer')(cancelable({ target: popup }), popup);
    type('title', 'late');
    own('capture:close', 'quick-ticket-composer')({ target: popup }, popup);
    vi.advanceTimersByTime(500);
    flushDraftInputs();
    expect(log).toEqual(['closeRequested', 'dismissed']);
  });

  it('publishes pending text to any other reader through flushDraftInputs (session save, page hide)', () => {
    type('title', 'Saved on hide');
    flushDraftInputs();
    expect(log).toEqual(['title:Saved on hide']);
  });
});

describe('wireTicketRowUpNextToggle (HS2-NRW5ZR)', () => {
  it('toggles the star row from a click or Enter/Space before the row sees the event', () => {
    const toggle = vi.fn();
    wireTicketRowUpNextToggle({} as HTMLElement, toggle);
    const row = { dataset: { ticketSlug: 'HS2-1' } },
      star = { closest: () => row },
      orphan = { closest: () => null };
    const click = cancelable();
    handler('capture:click', 'toggle-row-up-next')(click, star);
    handler('capture:click', 'toggle-row-up-next')(cancelable(), orphan);
    const keydown = handler('capture:keydown', 'toggle-row-up-next');
    const enter = cancelable({ key: 'Enter' });
    keydown(enter, star);
    keydown(cancelable({ key: ' ' }), star);
    const tab = cancelable({ key: 'Tab' });
    keydown(tab, star);
    expect(click.stopPropagation).toHaveBeenCalled();
    expect(enter.preventDefault).toHaveBeenCalled();
    expect(tab.preventDefault).not.toHaveBeenCalled();
    expect(toggle.mock.calls).toEqual([[row], [row], [row]]);
  });

  it('never toggles a star its provider disabled, yet keeps the row from seeing it (HS2-Y32T8A)', () => {
    const toggle = vi.fn();
    wireTicketRowUpNextToggle({} as HTMLElement, toggle);
    const star = { disabled: true, closest: () => ({ dataset: { ticketSlug: 'HS2-1' } }) },
      click = cancelable();
    handler('capture:click', 'toggle-row-up-next')(click, star);
    handler('capture:keydown', 'toggle-row-up-next')(cancelable({ key: 'Enter' }), star);
    expect(click.stopPropagation).toHaveBeenCalled();
    expect(toggle).not.toHaveBeenCalled();
  });
});
