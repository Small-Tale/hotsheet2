import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

const publicDir = fileURLToPath(new URL('../../public/', import.meta.url));
const demoSource = readFileSync(fileURLToPath(new URL('./ticket-metadata-demo.tsx', import.meta.url)), 'utf8');

/** The top-level ISO base media boxes of a file, in order, with the `ftyp` major brand. */
function topLevelBoxes(bytes: Buffer) {
  const boxes: string[] = [];
  let offset = 0;
  while (offset + 8 <= bytes.length) {
    const size = bytes.readUInt32BE(offset);
    boxes.push(bytes.toString('latin1', offset + 4, offset + 8));
    if (size < 8) break;
    offset += size;
  }
  return { boxes, brand: bytes.toString('latin1', 8, 12), end: offset };
}

describe('UX gallery video fixtures (HS2-DRDH36)', () => {
  for (const [url, brand] of [
    ['/ux-gallery-video.mp4', 'isom'],
    ['/ux-gallery-video.mov', 'qt  '],
  ] as const) {
    it(`serves ${url} as a small, playable H.264 clip the demo names`, () => {
      expect(demoSource).toContain(`url: '${url}'`);
      const bytes = readFileSync(`${publicDir}${url.slice(1)}`),
        layout = topLevelBoxes(bytes);
      // Small enough to ship in the public folder with the catalog.
      expect(bytes.length).toBeLessThan(128 * 1024);
      expect(layout.end).toBe(bytes.length);
      expect(layout.boxes[0]).toBe('ftyp');
      expect(layout.brand).toBe(brand);
      // The index comes first so playback and the first frame start before the whole file arrives.
      expect(layout.boxes.indexOf('moov')).toBeGreaterThan(0);
      expect(layout.boxes.indexOf('moov')).toBeLessThan(layout.boxes.indexOf('mdat'));
      // H.264 (`avc1`) decodes in Chromium and WebKit alike.
      expect(bytes.includes(Buffer.from('avc1', 'latin1'))).toBe(true);
    });
  }
});
