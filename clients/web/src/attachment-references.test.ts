import { describe, expect, it } from 'vitest';

import {
  attachmentReferences,
  attachmentReferenceUrl,
  attachmentTicketSegment,
  expandAttachmentReferences,
  isGalleryMediaAttachment,
  isImageAttachment,
  isVideoAttachment,
  namesAttachmentTicket,
  parseAttachmentReference,
  resolveAttachmentTicket,
} from './attachment-references';

const context = { baseUrl: '/project-api/demo', checkout: 'checkout one', ticket: 'HS2-LOCAL' };

describe('attachment references', () => {
  it('parses local and cross-ticket names without losing spaces', () => {
    expect(parseAttachmentReference('attachment:screen shot.png')).toEqual({ filename: 'screen shot.png' });
    expect(parseAttachmentReference('attachment:[HS2-OTHER]report.pdf')).toEqual({
      ticket: 'HS2-OTHER',
      filename: 'report.pdf',
    });
    expect(parseAttachmentReference('not-an-attachment')).toBeUndefined();
  });

  it('builds encoded checkout URLs and recognizes browser image formats', () => {
    expect(attachmentReferenceUrl(context, { ticket: 'HS2-OTHER', filename: 'wide view.svg' })).toBe(
      '/project-api/demo/checkouts/checkout%20one/tickets/HS2-OTHER/attachments/by-name/wide%20view.svg',
    );
    expect(isImageAttachment('capture.SVG')).toBe(true);
    expect(isImageAttachment('notes.md')).toBe(false);
    expect(isVideoAttachment('walkthrough.MP4')).toBe(true);
    expect(isVideoAttachment('poster.png')).toBe(false);
    expect(isGalleryMediaAttachment('capture.mov')).toBe(true);
    expect(isGalleryMediaAttachment('notes.md')).toBe(false);
  });

  it('expands code and standard Markdown references while retaining a discoverable list', () => {
    const source =
      'See attachment:diagram.svg, `attachment:report.pdf`, `attachment:[HS2-OTHER]screen shot.png`, ``attachment:proof`quote.png``, `` attachment:ends-in-tick` ``, [compact image link](attachment:diagram.svg), and [raw file](attachment:data.json).';
    const expanded = expandAttachmentReferences(source, context);
    expect(expanded).toContain(
      '[report.pdf](/project-api/demo/checkouts/checkout%20one/tickets/HS2-LOCAL/attachments/by-name/report.pdf "attachment:report.pdf")',
    );
    expect(expanded).toContain(
      '![diagram.svg](/project-api/demo/checkouts/checkout%20one/tickets/HS2-LOCAL/attachments/by-name/diagram.svg',
    );
    expect(expanded).toContain(
      '![screen shot.png](/project-api/demo/checkouts/checkout%20one/tickets/HS2-OTHER/attachments/by-name/screen%20shot.png',
    );
    expect(expanded).toContain(
      '[proof\\`quote.png](/project-api/demo/checkouts/checkout%20one/tickets/HS2-LOCAL/attachments/by-name/proof%60quote.png',
    );
    expect(expanded).toContain(
      '[ends-in-tick\\`](/project-api/demo/checkouts/checkout%20one/tickets/HS2-LOCAL/attachments/by-name/ends-in-tick%60',
    );
    expect(expanded).toContain(
      '[compact image link](/project-api/demo/checkouts/checkout%20one/tickets/HS2-LOCAL/attachments/by-name/diagram.svg',
    );
    expect(expanded).not.toContain('![compact image link]');
    expect(expanded).toContain(
      '[raw file](/project-api/demo/checkouts/checkout%20one/tickets/HS2-LOCAL/attachments/by-name/data.json',
    );
    expect(attachmentReferences(source)).toEqual([
      { filename: 'diagram.svg' },
      { filename: 'report.pdf' },
      { ticket: 'HS2-OTHER', filename: 'screen shot.png' },
      { filename: 'proof`quote.png' },
      { filename: 'ends-in-tick`' },
      { filename: 'data.json' },
    ]);
  });

  it('uses the longest matching real filename and leaves trailing sentence punctuation alone', () => {
    const known = {
      ...context,
      attachments: [
        { id: 'short-id', filename: 'server-details.png' },
        { id: 'narrow-id', filename: 'server-details-narrow.png' },
      ],
    };
    const source = 'See attachment:server-details-narrow.png.';
    const expanded = expandAttachmentReferences(source, known);
    expect(expanded).toContain('/attachments/narrow-id');
    expect(expanded).toContain('"attachment:server-details-narrow.png")');
    expect(expanded.endsWith(').')).toBe(true);
    expect(attachmentReferences(source, known)).toEqual([{ filename: 'server-details-narrow.png' }]);
    expect(expandAttachmentReferences('Cross attachment:[HS2-OTHER]capture.svg.', known)).toContain(
      '/tickets/HS2-OTHER/attachments/by-name/capture.svg',
    );
  });

  it('renders known local evidence by immutable attachment id', () => {
    const known = {
      ...context,
      attachments: [{ id: '01M22Q0ZGMJ0M0FE24ZSCGXRSS', filename: 'hs2-83qqg3-system-provenance-wide.png' }],
    };
    const expanded = expandAttachmentReferences('Evidence: attachment:hs2-83qqg3-system-provenance-wide.png.', known);
    expect(expanded).toContain('/tickets/HS2-LOCAL/attachments/01M22Q0ZGMJ0M0FE24ZSCGXRSS');
    expect(expanded.endsWith(').')).toBe(true);
  });
});

// HS2-RCPSV6: two linked sources can share a slug; attachment references resolve to one source's row.
describe('attachment ticket resolution across sources', () => {
  const alpha = { connection_id: 'alpha', qualified_id: 'alpha:7', slug: 'HS2-SHARED' },
    beta = { connection_id: 'beta', qualified_id: 'beta:7', slug: 'HS2-SHARED' },
    betaOnly = { connection_id: 'beta', qualified_id: 'beta:9', slug: 'HS2-BETAONLY' },
    alphaOther = { connection_id: 'alpha', qualified_id: 'alpha:8', slug: 'HS2-OTHER' },
    rows = [alpha, beta, alphaOther, betaOnly];

  it('takes a qualified id outright, then the owner, its own source, and the first row by slug', () => {
    expect(resolveAttachmentTicket('beta:7', alpha, rows)).toBe(beta);
    expect(resolveAttachmentTicket('HS2-SHARED', beta, rows)).toBe(beta);
    expect(resolveAttachmentTicket('HS2-SHARED', alpha, rows)).toBe(alpha);
    expect(resolveAttachmentTicket('HS2-SHARED', betaOnly, rows)).toBe(beta);
    expect(resolveAttachmentTicket('HS2-SHARED', alphaOther, rows)).toBe(alpha);
    expect(resolveAttachmentTicket('HS2-SHARED', undefined, rows)).toBe(alpha);
    expect(resolveAttachmentTicket('HS2-MISSING', beta, rows)).toBeUndefined();
    // An owner absent from the loaded rows still answers for its own slug and id.
    expect(resolveAttachmentTicket('HS2-SHARED', beta, [alpha])).toBe(beta);
    expect(resolveAttachmentTicket('beta:7', beta, [])).toBe(beta);
  });

  it('names a shared slug by qualified id in URLs and keeps a unique slug unchanged', () => {
    expect(attachmentTicketSegment('beta:7', beta, rows)).toBe('beta:7');
    expect(attachmentTicketSegment('HS2-SHARED', betaOnly, rows)).toBe('beta:7');
    expect(attachmentTicketSegment('alpha:8', alphaOther, rows)).toBe('HS2-OTHER');
    expect(attachmentTicketSegment('HS2-OTHER', betaOnly, rows)).toBe('HS2-OTHER');
    expect(attachmentTicketSegment('HS2-MISSING', beta, rows)).toBe('HS2-MISSING');
    // The owner counts toward sharing even when the listed rows hold only its sibling.
    expect(attachmentTicketSegment('beta:7', beta, [alpha])).toBe('beta:7');
    // A single source keeps slug URLs exactly as before.
    expect(attachmentTicketSegment('alpha:8', alphaOther, [alphaOther])).toBe('HS2-OTHER');
  });

  it('expands a shared-slug ticket and its cross-references to one source', () => {
    const owner = beta,
      resolveTicket = (reference: string) => attachmentTicketSegment(reference, owner, rows),
      shared = {
        ...context,
        ticket: resolveTicket(owner.qualified_id),
        resolveTicket,
        attachments: [{ id: 'A-BETA', filename: 'shot.svg' }],
      };
    const expanded = expandAttachmentReferences(
      'Local attachment:shot.svg, self attachment:[HS2-SHARED]shot.svg, other attachment:[HS2-OTHER]log.txt',
      shared,
    );
    expect(expanded).toContain('/tickets/beta%3A7/attachments/A-BETA "attachment:shot.svg"');
    expect(expanded).toContain('/tickets/beta%3A7/attachments/A-BETA "attachment:[HS2-SHARED]shot.svg"');
    expect(expanded).toContain('/tickets/HS2-OTHER/attachments/by-name/log.txt');
    expect(expanded).not.toContain('HS2-SHARED/attachments');
  });

  it('recognizes an owner reference by qualified id or slug only', () => {
    expect(namesAttachmentTicket('beta:7', beta)).toBe(true);
    expect(namesAttachmentTicket('HS2-SHARED', beta)).toBe(true);
    expect(namesAttachmentTicket('alpha:7', beta)).toBe(false);
    expect(namesAttachmentTicket(undefined, beta)).toBe(false);
  });
});
