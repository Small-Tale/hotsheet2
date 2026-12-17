import { describe, expect, it } from 'vitest';

import { dataAttributeName, MissingDataAttributeError, requireData } from './required-data';

function host(attributes: Record<string, string>, tag = 'button'): HTMLElement {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  return element;
}

function missing(read: () => unknown): MissingDataAttributeError {
  try {
    read();
  } catch (error) {
    if (error instanceof MissingDataAttributeError) return error;
    throw error;
  }
  throw new Error('expected a MissingDataAttributeError');
}

describe('requireData (HS2-YASXJT)', () => {
  it('returns a present value unchanged, including one that is not an id shape', () => {
    expect(requireData(host({ 'data-item-id': 'cmd-1' }), 'itemId')).toBe('cmd-1');
    expect(requireData(host({ 'data-context-action': 'move to backlog' }), 'contextAction')).toBe('move to backlog');
    expect(requireData(host({ 'data-project-id': '0' }), 'projectId')).toBe('0');
  });

  it('reads SVG hosts as well as HTML hosts', () => {
    const icon = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    icon.setAttribute('data-terminal-id', 'term-7');
    expect(requireData(icon, 'terminalId')).toBe('term-7');
  });

  it('throws a named error for an omitted attribute', () => {
    const error = missing(() => requireData(host({ 'data-other': 'x' }), 'itemId'));
    expect(error.name).toBe('MissingDataAttributeError');
    expect(error.key).toBe('itemId');
    expect(error.attribute).toBe('data-item-id');
    expect(error.message).toBe('Required data-item-id attribute is missing or empty.');
  });

  it('treats an empty value as missing', () => {
    expect(missing(() => requireData(host({ 'data-project-id': '' }), 'projectId')).attribute).toBe('data-project-id');
  });

  it('throws the same error when closest() found no host', () => {
    const orphan = host({});
    expect(missing(() => requireData(orphan.closest('[data-project-id]'), 'projectId')).key).toBe('projectId');
    expect(missing(() => requireData(undefined, 'ticketSlug')).attribute).toBe('data-ticket-slug');
  });

  it('reads the matched host found through closest()', () => {
    const tab = host({ 'data-project-id': 'demo' }, 'div'),
      close = document.createElement('button');
    tab.append(close);
    expect(requireData(close.closest('[data-project-id]'), 'projectId')).toBe('demo');
  });

  it('names attributes the way dataset maps them', () => {
    expect(dataAttributeName('itemId')).toBe('data-item-id');
    expect(dataAttributeName('ticketSlug')).toBe('data-ticket-slug');
    expect(dataAttributeName('action')).toBe('data-action');
  });
});
