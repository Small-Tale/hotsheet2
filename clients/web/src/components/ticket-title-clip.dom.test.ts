import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { recordedTicketTitleClip } from '../ticket-title-disclosure';
import { mutationAffectsTitleDisclosure, type TitleClipEnvironment, wireTicketTitleClip } from './ticket-title-clip';

/**
 * HS2-8R0NV7: the title clip wiring observes the whole app but must only re-measure for mutations
 * that can change a ticket title disclosure. These run real jsdom mutation records through the
 * injectable environment and count the frames the wiring schedules.
 */
function disclosureMarkup(title: string): string {
  return `<div data-ticket-title-disclosure="true" data-title-expanded="false"><h1>${title}</h1><button type="button">Show full title</button></div>`;
}

let root: HTMLElement;
let frames: (() => void)[];
let dispose: () => void;
let resizeObserved: Element[];

/** Let the real MutationObserver deliver its records. */
async function settle(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

function flush(): void {
  for (const run of frames.splice(0)) run();
}

function byId(id: string): HTMLElement {
  const element = document.getElementById(id);
  if (!element) throw new Error(`missing #${id}`);
  return element;
}

function firstDisclosure(): HTMLElement {
  const element = root.querySelector<HTMLElement>('[data-ticket-title-disclosure]');
  if (!element) throw new Error('missing disclosure');
  return element;
}

beforeEach(() => {
  document.body.innerHTML = `
    <main id="app">
      <section class="chat"><div class="chat__bubble"><p id="chunk">Streaming</p></div></section>
      <aside id="inspector">${disclosureMarkup('Original title')}</aside>
      <textarea id="editor"></textarea>
    </main>`;
  root = byId('app');
  frames = [];
  resizeObserved = [];
  const environment: TitleClipEnvironment = {
    createResizeObserver: () => ({
      observe: (target: Element) => {
        resizeObserved.push(target);
      },
      unobserve: (target: Element) => {
        resizeObserved = resizeObserved.filter((item) => item !== target);
      },
      disconnect: () => {
        resizeObserved = [];
      },
    }),
    createMutationObserver: (callback) =>
      new MutationObserver((records) => {
        callback(records);
      }),
    requestFrame: (callback) => frames.push(callback),
    cancelFrame: () => undefined,
  };
  dispose = wireTicketTitleClip(root, environment);
});

afterEach(() => {
  dispose();
  document.body.innerHTML = '';
});

describe('wireTicketTitleClip mutation filter (HS2-8R0NV7)', () => {
  it('schedules no measurement for streamed chat chunks, typing or other DOM churn', async () => {
    const chunk = byId('chunk');
    // A streamed chunk: text rewritten, text appended, a new block added.
    const text = chunk.firstChild;
    if (text) text.textContent = 'Streaming again';
    chunk.append(' more');
    chunk.parentElement?.append(document.createElement('p'));
    const editor = byId('editor');
    editor.setAttribute('data-title-expanded', 'true');
    editor.textContent = 'typing';
    await settle();
    expect(frames).toHaveLength(0);
  });

  it('still syncs when heading text changes inside a disclosure', async () => {
    const heading = firstDisclosure().querySelector('h1');
    const text = heading?.firstChild;
    if (!heading || !text) throw new Error('missing heading text');
    text.textContent = 'Edited title';
    await settle();
    expect(frames).toHaveLength(1);
    flush();
    heading.textContent = 'Replaced title';
    await settle();
    expect(frames).toHaveLength(1);
  });

  it('still syncs when a disclosure renders, directly or inside a new pane, and when it is removed', async () => {
    const inspector = byId('inspector');
    const pane = document.createElement('section');
    pane.innerHTML = `<div class="pane">${disclosureMarkup('Second title')}</div>`;
    root.append(pane);
    await settle();
    expect(frames).toHaveLength(1);
    flush();
    expect(resizeObserved).toHaveLength(2);
    // The edit-mode swap removes the disclosure; the removed subtree is still recognised.
    inspector.replaceChildren(document.createElement('textarea'));
    await settle();
    expect(frames).toHaveLength(1);
    flush();
    expect(resizeObserved).toHaveLength(1);
    pane.remove();
    await settle();
    expect(frames).toHaveLength(1);
    flush();
    expect(resizeObserved).toHaveLength(0);
  });

  it('syncs on the expanded flag and on a dropped clipped flag, but not on its own publish', async () => {
    const disclosure = firstDisclosure();
    expect(disclosure.dataset.titleClipped).toBe('false');
    disclosure.dataset.titleExpanded = 'true';
    await settle();
    expect(frames).toHaveLength(1);
    flush();
    disclosure.dataset.titleExpanded = 'false';
    await settle();
    flush();
    // A re-render that drops the published flag gets a re-publish on the next frame.
    delete disclosure.dataset.titleClipped;
    await settle();
    expect(frames).toHaveLength(1);
    flush();
    expect(disclosure.dataset.titleClipped).toBe('false');
    // That publish wrote the flag; its own record schedules nothing further.
    await settle();
    expect(frames).toHaveLength(0);
  });
});

describe('wireTicketTitleClip recorded clip (HS2-9NPDMF)', () => {
  it('records each publish by ticket key and presentation, so a render that keeps the flag needs no frame', async () => {
    const pane = document.createElement('section');
    pane.innerHTML = `<div data-ticket-title-disclosure="true" data-ticket-slug="HS2-CLIP01" data-ticket-key="alpha:clip01" data-presentation="reader" data-title-expanded="false"><h1>Keyed title</h1></div>
      <div data-ticket-title-disclosure="true" data-ticket-slug="HS2-CLIP02" data-presentation="sidebar" data-title-expanded="false"><h1>Slug title</h1></div>
      <div data-ticket-title-disclosure="true" data-ticket-key="alpha:clip03" data-presentation="phone" data-title-expanded="false"><h1>Unknown presentation</h1></div>`;
    root.append(pane);
    await settle();
    flush();
    expect(recordedTicketTitleClip('alpha:clip01', 'reader')).toBe(false);
    expect(recordedTicketTitleClip('alpha:clip01', 'sidebar')).toBeUndefined();
    // Without a key the slug names the ticket, as the template's default key does.
    expect(recordedTicketTitleClip('HS2-CLIP02', 'sidebar')).toBe(false);
    expect(recordedTicketTitleClip('alpha:clip03', 'sidebar')).toBeUndefined();
    // A render pass that emits the recorded flag leaves the attribute alone: no record, no frame.
    const keyed = pane.querySelector<HTMLElement>('[data-ticket-key="alpha:clip01"]');
    if (!keyed) throw new Error('missing keyed disclosure');
    keyed.setAttribute('data-title-clipped', String(recordedTicketTitleClip('alpha:clip01', 'reader')));
    await settle();
    expect(frames).toHaveLength(0);
  });
});

describe('mutationAffectsTitleDisclosure (HS2-8R0NV7)', () => {
  it('ignores attribute records on elements that are not disclosures', () => {
    const other = document.createElement('div');
    other.setAttribute('data-title-expanded', 'true');
    const empty = document.createDocumentFragment().childNodes;
    expect(
      mutationAffectsTitleDisclosure({
        type: 'attributes',
        target: other,
        attributeName: 'data-title-expanded',
        addedNodes: empty,
        removedNodes: empty,
      }),
    ).toBe(false);
  });
});
