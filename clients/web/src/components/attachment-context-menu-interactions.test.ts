import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ATTACHMENTS_AND_GALLERY_TARGETS } from '../interaction-attrs/attachments-and-gallery';
import {
  type AttachmentContextMenuRequest,
  wireAttachmentContextMenuOpeners,
} from './attachment-context-menu-interactions';

interface Registration {
  event: string;
  selector: string;
  handle: (event: unknown, target: unknown) => unknown;
  attached: boolean;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    const entry = { event, selector, handle, attached: true };
    registrations.push(entry);
    return () => {
      entry.attached = false;
    };
  },
}));

const handler = (event: string, selector: string) => {
  const found = registrations.find((item) => item.event === event && item.selector === selector);
  expect(found, `${event} ${selector}`).toBeDefined();
  return found!.handle;
};
/** A fake element: `closest` answers only the selectors listed in `ancestors`. */
const element = (
  dataset: Record<string, string>,
  rect = { left: 0, right: 0, bottom: 0 },
  ancestors: Record<string, unknown> = {},
) =>
  ({
    dataset,
    getBoundingClientRect: () => rect,
    closest: (selector: string) => ancestors[selector] ?? null,
  }) as unknown as HTMLElement;
const pointerEvent = (clientX: number, clientY: number) => ({
  clientX,
  clientY,
  defaultPrevented: false,
  preventDefault() {
    this.defaultPrevented = true;
  },
});

beforeEach(() => {
  registrations.length = 0;
  vi.stubGlobal('window', { innerWidth: 1280, innerHeight: 800 });
});
afterEach(() => vi.unstubAllGlobals());

describe('attachment context-menu open and positioning (HS2-1RQA1E)', () => {
  it('opens row, gallery, and reference menus with their kind, origin, and anchor (HS2-52JZA3)', () => {
    const opened: AttachmentContextMenuRequest[] = [];
    let editable = true;
    const dispose = wireAttachmentContextMenuOpeners({} as HTMLElement, {
      open: (request) => opened.push(request),
      canOpenFromPointer: () => editable,
    });
    // Row ellipsis: anchored to the trigger's box with trailing edges aligned, so Kerf opens it below
    // the button when it fits. Its bottom-right corner is the fallback point; no menu size is estimated.
    const stop = vi.fn();
    const row = element({}, { left: 1238, right: 1270, bottom: 790 });
    handler('click', '[data-action="open-attachment-menu"]')({ stopPropagation: stop }, row);
    expect(stop).toHaveBeenCalledOnce();
    expect(opened.at(-1)).toMatchObject({
      kind: 'item',
      origin: 'row',
      x: 1270,
      y: 790,
      target: row,
      trigger: { element: row, placement: 'bottom-end' },
    });
    // Gallery menu button: host kind, anchored to the trigger.
    const galleryButton = element({}, { left: 568, right: 600, bottom: 64 });
    handler('click', '[data-action="open-gallery-attachment-menu"]')({}, galleryButton);
    expect(opened.at(-1)).toMatchObject({
      kind: 'host',
      origin: 'gallery',
      x: 600,
      y: 64,
      trigger: { element: galleryButton, placement: 'bottom-end' },
    });
    // Right-clicks: a row item, gallery media, and a Markdown reference.
    const contextmenu = handler('contextmenu', '[data-attachment-url]');
    const rowPointer = pointerEvent(50, 790);
    contextmenu(rowPointer, element({ attachmentMenuKind: 'item' }));
    expect(rowPointer.defaultPrevented).toBe(true);
    // An interior right-click opens at the pointer, and an edge click keeps the 8 px inset.
    expect(opened.at(-1)).toMatchObject({ kind: 'item', origin: 'row', x: 50, y: 790 });
    expect(opened.at(-1)?.trigger).toBeUndefined();
    contextmenu(pointerEvent(1278, 794), element({ attachmentMenuKind: 'item' }));
    expect(opened.at(-1)).toMatchObject({ kind: 'item', origin: 'row', x: 1272, y: 792 });
    expect(opened.at(-1)?.trigger).toBeUndefined();
    contextmenu(
      pointerEvent(400, 300),
      element({}, undefined, { [ATTACHMENTS_AND_GALLERY_TARGETS.attachmentGallery.selector]: {} }),
    );
    contextmenu(pointerEvent(10, 20), element({}));
    expect(opened.slice(-2).map(({ kind, origin }) => [kind, origin])).toEqual([
      ['host', 'gallery'],
      ['host', 'reference'],
    ]);
    // A delete-only provider's row declares the reduced `remote` menu from its ellipsis and a
    // right-click alike (HS2-51ADSG).
    const remoteRow = element(
      {},
      { left: 268, right: 300, bottom: 40 },
      {
        '[data-attachment-menu-kind]': { dataset: { attachmentMenuKind: 'remote' } },
      },
    );
    handler('click', '[data-action="open-attachment-menu"]')({ stopPropagation: stop }, remoteRow);
    expect(opened.at(-1)).toMatchObject({ kind: 'remote', origin: 'row' });
    contextmenu(pointerEvent(60, 70), element({ attachmentMenuKind: 'remote' }));
    expect(opened.at(-1)).toMatchObject({ kind: 'remote', origin: 'row', x: 60, y: 70 });
    // Read-only: a right-click keeps the native menu and opens nothing; triggers still open.
    editable = false;
    const count = opened.length,
      readOnly = pointerEvent(10, 20);
    contextmenu(readOnly, element({}));
    expect([opened.length, readOnly.defaultPrevented]).toEqual([count, false]);
    // Teardown detaches every opener.
    dispose();
    expect(registrations.every((item) => !item.attached)).toBe(true);
  });
  it('opens the same menu from Shift+F10 or the context-menu key, anchored to the focused control (HS2-PR3HXJ)', () => {
    const opened: AttachmentContextMenuRequest[] = [];
    let editable = true;
    wireAttachmentContextMenuOpeners({} as HTMLElement, {
      open: (request) => opened.push(request),
      canOpenFromPointer: () => editable,
    });
    const keydown = handler('keydown', '[data-attachment-url]');
    // The focused ellipsis inside a row: the row's kind, anchored below that button's leading edge.
    const button = element({}, { left: 1238, right: 1270, bottom: 790 }),
      row = Object.assign(element({ attachmentMenuKind: 'item' }), { contains: () => true }),
      key = (init: Record<string, unknown>) => ({
        key: 'F10',
        shiftKey: true,
        target: button,
        preventDefault: vi.fn(),
        ...init,
      });
    const first = key({});
    keydown(first, row);
    expect(first.preventDefault).toHaveBeenCalledOnce();
    expect(opened.at(-1)).toMatchObject({
      kind: 'item',
      origin: 'row',
      x: 1238,
      y: 790,
      target: row,
      trigger: { element: button, placement: 'bottom-start' },
    });
    // Gallery media focused itself: host kind from the gallery.
    const media = Object.assign(
      element(
        {},
        { left: 400, right: 480, bottom: 300 },
        { [ATTACHMENTS_AND_GALLERY_TARGETS.attachmentGallery.selector]: {} },
      ),
      { contains: () => true },
    );
    keydown(key({ key: 'ContextMenu', shiftKey: false, target: media }), media);
    expect(opened.at(-1)).toMatchObject({ kind: 'host', origin: 'gallery', x: 400, y: 300 });
    // Read-only: the key keeps its default, as a right-click keeps the native menu.
    editable = false;
    const readOnly = key({});
    keydown(readOnly, row);
    expect(opened).toHaveLength(2);
    expect(readOnly.preventDefault).not.toHaveBeenCalled();
  });
});
