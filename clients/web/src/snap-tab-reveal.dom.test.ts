import { afterEach, expect, it, vi } from 'vitest';

import { revealSnapTab } from './snap-tab-reveal';

function rect(left: number, width: number) {
  return { left, right: left + width, width, top: 0, bottom: 20, height: 20, x: left, y: 0 } as DOMRect;
}

/** A strip (border 1 px, 300 px visible) holding one tab item with a tab button inside. */
function mountStrip(itemLeft: number, itemWidth: number) {
  const stripElement = document.createElement('div'),
    item = document.createElement('div'),
    button = document.createElement('button');
  item.dataset.component = 'tab-bar-item';
  button.setAttribute('role', 'tab');
  item.append(button);
  stripElement.append(item);
  document.body.append(stripElement);
  vi.spyOn(stripElement, 'getBoundingClientRect').mockReturnValue(rect(99, 302));
  Object.defineProperty(stripElement, 'clientLeft', { value: 1 });
  Object.defineProperty(stripElement, 'clientWidth', { value: 300 });
  vi.spyOn(item, 'getBoundingClientRect').mockReturnValue(rect(itemLeft, itemWidth));
  const scroll = vi.fn();
  item.scrollIntoView = scroll;
  return { button, item, scroll };
}

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

it('HS2-R7ATJS aligns a clipped tab start with the snap edge instead of the nearest edge', () => {
  const { button, scroll } = mountStrip(330, 120);
  revealSnapTab(button);
  expect(scroll).toHaveBeenCalledExactlyOnceWith({ block: 'nearest', inline: 'start' });
});

it('HS2-R7ATJS reveals a tab clipped at the strip start', () => {
  const { item, scroll } = mountStrip(60, 120);
  revealSnapTab(item);
  expect(scroll).toHaveBeenCalledExactlyOnceWith({ block: 'nearest', inline: 'start' });
});

it('HS2-R7ATJS leaves a wholly visible tab and the user scroll alone', () => {
  const { button, scroll } = mountStrip(200, 120);
  revealSnapTab(button);
  expect(scroll).not.toHaveBeenCalled();
});

it('HS2-R7ATJS ignores a missing tab or one outside a tab item', () => {
  expect(() => {
    revealSnapTab(undefined);
  }).not.toThrow();
  const loose = document.createElement('button');
  document.body.append(loose);
  const scroll = vi.fn();
  loose.scrollIntoView = scroll;
  revealSnapTab(loose);
  expect(scroll).not.toHaveBeenCalled();
});
