import { describe, expect, it } from 'vitest';

import {
  isTicketTitleExpanded,
  isTitlePresentation,
  recordedTicketTitleClip,
  recordTicketTitleClip,
  toggleTicketTitleExpanded,
} from './ticket-title-disclosure';

describe('mobile ticket title disclosure', () => {
  it('keeps each ticket and presentation independent across renders and repeated toggles', () => {
    const first = 'HS2-TITLE-DISCLOSURE-FIRST';
    const second = 'HS2-TITLE-DISCLOSURE-SECOND';
    expect(isTicketTitleExpanded(first, 'sidebar')).toBe(false);
    expect(toggleTicketTitleExpanded(first, 'sidebar')).toBe(true);
    expect(isTicketTitleExpanded(first, 'sidebar')).toBe(true);
    expect(isTicketTitleExpanded(first, 'reader')).toBe(false);
    expect(isTicketTitleExpanded(second, 'sidebar')).toBe(false);
    expect(toggleTicketTitleExpanded(first, 'reader')).toBe(true);
    expect(toggleTicketTitleExpanded(first, 'sidebar')).toBe(false);
    expect(isTicketTitleExpanded(first, 'reader')).toBe(true);
    expect(isTicketTitleExpanded(first, 'sidebar')).toBe(false);
    expect(toggleTicketTitleExpanded(first, 'reader')).toBe(false);
  });

  it('keeps the last recorded clip per ticket and presentation, overwritten in both directions (HS2-9NPDMF)', () => {
    const ticket = 'alpha:HS2-TITLE-CLIP';
    expect(recordedTicketTitleClip(ticket, 'sidebar')).toBeUndefined();
    recordTicketTitleClip(ticket, 'sidebar', true);
    expect(recordedTicketTitleClip(ticket, 'sidebar')).toBe(true);
    expect(recordedTicketTitleClip(ticket, 'reader')).toBeUndefined();
    expect(recordedTicketTitleClip('beta:HS2-TITLE-CLIP', 'sidebar')).toBeUndefined();
    recordTicketTitleClip(ticket, 'sidebar', false);
    expect(recordedTicketTitleClip(ticket, 'sidebar')).toBe(false);
    recordTicketTitleClip(ticket, 'sidebar', true);
    expect(recordedTicketTitleClip(ticket, 'sidebar')).toBe(true);
  });

  it('accepts only the two title presentations', () => {
    expect(isTitlePresentation('sidebar')).toBe(true);
    expect(isTitlePresentation('reader')).toBe(true);
    expect(isTitlePresentation('phone')).toBe(false);
    expect(isTitlePresentation(undefined)).toBe(false);
  });
});
