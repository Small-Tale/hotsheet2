import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import { TICKET_READER_DIALOG } from './ticket-reader';
import { TicketReaderLoading } from './ticket-reader-loading';

beforeEach(() => {
  featureSettings.value = allFeaturesOn();
});
afterEach(() => {
  resetFeatureSettings();
});

const attribute = (markup: string, name: string) => new RegExp(`<dialog[^>]*${name}="([^"]*)"`).exec(markup)?.[1];

describe('TicketReaderLoading (HS2-5P2WK0)', () => {
  it('opens the reader modal at its own size, busy, naming the ticket being opened', () => {
    const markup = String(TicketReaderLoading({ slug: 'HS2-H892P1', projectName: 'Hot Sheet' }));
    expect(markup).toContain('data-reader-loading=""');
    expect(markup).toContain('aria-label="Opening HS2-H892P1 in Hot Sheet"');
    expect(markup).toContain('data-component="ticket-inspector-skeleton"');
    expect(markup).toContain('aria-busy="true"');
    // Not a reader frame: reader-dialog wiring and frame lookups skip it.
    expect(markup).not.toContain('data-reader-dialog');
    expect(markup).not.toContain('data-reader-frame-id');
  });

  it('uses the reader modal geometry and stacks frontmost above open readers', () => {
    const loading = String(TicketReaderLoading({ slug: 'HS2-H892P1', stackPosition: 3, stackSize: 3 }));
    expect(attribute(loading, 'class')).toBe(`kui-dialog-surface ${TICKET_READER_DIALOG.className}`);
    expect(attribute(loading, 'data-body-inset')).toBe(TICKET_READER_DIALOG.bodyInset);
    expect(attribute(loading, 'data-body-layout')).toBe(TICKET_READER_DIALOG.bodyLayout);
    expect(attribute(loading, 'data-stack-position')).toBe('3');
    expect(attribute(loading, 'data-stack-count')).toBe('3');
    expect(attribute(loading, 'data-stack-active')).toBe('true');
    expect(attribute(loading, 'aria-label')).toBe('Opening HS2-H892P1');
  });
});
