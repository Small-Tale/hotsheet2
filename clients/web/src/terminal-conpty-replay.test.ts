import { Terminal } from '@xterm/xterm';
import { describe, expect, it } from 'vitest';

import {
  conptyRepaintAlignment,
  type ConptyReplaySegment,
  type ConptyReplayTarget,
  createOrderedTerminalWriter,
  splitConptyRepaints,
} from './terminal-conpty-replay';

const encoder = new TextEncoder();
const line = (index: number) => `replay line ${String(index).padStart(5, '0')}`;
// 60 lines printed on ConPTY's 80x24 screen, as `terminal-viewport.test.ts` (HS2-X4RZA7) prints them.
const printed = `\u001b[2J\u001b[H${Array.from({ length: 60 }, (_, index) => `${line(index)}\r\n`).join('')}REPLAY-READY\r\n`;
// The repaint ConPTY wrote for a resize of that screen to 45x60, captured on Windows 11 ARM64.
const growRepaint = [
  '\u001b[?25l\u001b[8;60;45t\u001b[H',
  ...Array.from({ length: 22 }, (_, index) => `${line(index + 38)}\u001b[K\r\n`),
  'REPLAY-READY\u001b[K\r\n',
  '\u001b[K\r\n'.repeat(36),
  '\u001b[K\u001b[24;1H\u001b[?25h',
].join('');

/** Replay `bytes` into a fresh emulator of the viewer's size, the way the runtime writes a replay. */
async function replay(bytes: string, cols: number, rows: number, split = true) {
  const terminal = new Terminal({ cols, rows, windowsPty: { backend: 'conpty' } });
  const writer = createOrderedTerminalWriter(terminal, (repaint) =>
    conptyRepaintAlignment(repaint, terminal.buffer.active.cursorY, terminal.rows),
  );
  const payload = encoder.encode(bytes);
  await new Promise<void>((resolve) => {
    writer.write(split ? splitConptyRepaints(payload) : [{ bytes: payload }], resolve);
  });
  const buffer = terminal.buffer.active;
  const text = Array.from(
    { length: buffer.length },
    (_, index) => buffer.getLine(index)?.translateToString(true) ?? '',
  );
  const cursor = { y: buffer.baseY + buffer.cursorY, x: buffer.cursorX };
  terminal.dispose();
  return {
    lines: text.flatMap((value) => (value.startsWith('replay line ') ? [Number(value.slice(12))] : [])),
    ready: text.filter((value) => value === 'REPLAY-READY').length,
    cursorText: text[cursor.y - 1],
  };
}

describe('a replay across a ConPTY resize repaint (HS2-8QY2ZX)', () => {
  it('keeps every captured history line once when replayed at the grown size', async () => {
    const result = await replay(printed + growRepaint, 45, 60);
    expect(result.lines).toEqual(Array.from({ length: 60 }, (_, index) => index));
    expect(result.ready).toBe(1);
    // The cursor lands on the prompt row after REPLAY-READY, where ConPTY put it.
    expect(result.cursorText).toBe('REPLAY-READY');
  });

  it('loses the rows the repaint covers when the replay is written whole', async () => {
    const result = await replay(printed + growRepaint, 45, 60, false);
    expect(result.lines).not.toContain(10);
    expect(result.lines.length).toBeLessThan(60);
  });

  it('keeps every line once across a shrink repaint replayed at the taller size', async () => {
    // Printed on a 60-row ConPTY screen, then shrunk to 24 rows: ConPTY keeps its cursor row in
    // view and repaints the screen's last 24 rows.
    const shrink = [
      '\u001b[?25l\u001b[8;24;80t\u001b[H',
      ...Array.from({ length: 22 }, (_, index) => `${line(index + 38)}\u001b[K\r\n`),
      'REPLAY-READY\u001b[K\r\n',
      '\u001b[K\u001b[24;1H\u001b[?25h',
    ].join('');
    expect((await replay(printed + shrink, 80, 60, false)).lines.length).toBeLessThan(60);
    const result = await replay(printed + shrink, 80, 60);
    expect(result.lines).toEqual(Array.from({ length: 60 }, (_, index) => index));
    expect(result.ready).toBe(1);
  });

  it('keeps history across two repaints and live output written meanwhile stays after the replay', async () => {
    const second = [
      '\u001b[?25l\u001b[8;30;45t\u001b[H',
      ...Array.from({ length: 22 }, (_, index) => `${line(index + 38)}\u001b[K\r\n`),
      'REPLAY-READY\u001b[K\r\n',
      '\u001b[K\r\n'.repeat(6),
      '\u001b[K\u001b[24;1H\u001b[?25h',
    ].join('');
    const terminal = new Terminal({ cols: 45, rows: 60, windowsPty: { backend: 'conpty' } });
    const writer = createOrderedTerminalWriter(terminal, (repaint) =>
      conptyRepaintAlignment(repaint, terminal.buffer.active.cursorY, terminal.rows),
    );
    const done = new Promise<void>((resolve) => {
      writer.write(splitConptyRepaints(encoder.encode(printed + growRepaint + second)), resolve);
    });
    // A live frame arriving while the replay is still being parsed.
    writer.write([{ bytes: encoder.encode('LIVE-AFTER\r\n') }]);
    await done;
    await new Promise<void>((resolve) => {
      terminal.write('', resolve);
    });
    const buffer = terminal.buffer.active;
    const text = Array.from({ length: buffer.length }, (_, index) => buffer.getLine(index)?.translateToString(true));
    terminal.dispose();
    expect(text.flatMap((value) => (value?.startsWith('replay line ') ? [Number(value.slice(12))] : []))).toEqual(
      Array.from({ length: 60 }, (_, index) => index),
    );
    expect(text.indexOf('LIVE-AFTER')).toBeGreaterThan(text.indexOf('REPLAY-READY'));
  });
});

describe('splitConptyRepaints (HS2-8QY2ZX)', () => {
  it('returns the same bytes as one segment when the replay holds no resize repaint', () => {
    const bytes = encoder.encode('plain \u001b[31mred\u001b[0m\r\n\u001b[5;1Hmoved\u001b[?25h');
    const segments = splitConptyRepaints(bytes);
    expect(segments).toHaveLength(1);
    expect(segments[0]?.bytes).toBe(bytes);
    expect(segments[0]?.repaint).toBeUndefined();
  });

  it('splits before the size report and reads the repaint size and closing cursor row', () => {
    const segments = splitConptyRepaints(encoder.encode(printed + growRepaint));
    expect(segments).toHaveLength(2);
    expect(new TextDecoder().decode(segments[0]?.bytes)).toBe(`${printed}\u001b[?25l`);
    expect(new TextDecoder().decode(segments[1]?.bytes).startsWith('\u001b[8;60;45t')).toBe(true);
    expect(segments[1]?.repaint).toEqual({ rows: 60, cols: 45, cursorRow: 23 });
  });

  it('records the previous in-band size and leaves a repaint without a cursor show unresolved', () => {
    const segments = splitConptyRepaints(
      encoder.encode('\u001b[8;24;80t\u001b[Hone\r\n\u001b[3;1H\u001b[8;40;80t\u001b[Htwo\u001b[2;5H'),
    );
    expect(segments.map((segment) => segment.repaint)).toEqual([
      // The first report's cursor move is followed by the next report, not a cursor show.
      { rows: 24, cols: 80 },
      { rows: 40, cols: 80, previousRows: 24 },
    ]);
  });

  it('stops looking for the closing cursor row past the repaint line feeds', () => {
    const tooLong = `\u001b[8;3;80t\u001b[Ha\r\nb\r\nc\r\n\u001b[9;1H\u001b[?25h`;
    expect(splitConptyRepaints(encoder.encode(tooLong))[0]?.repaint).toEqual({ rows: 3, cols: 80 });
    const fits = `\u001b[8;3;80t\u001b[Ha\r\nb\r\nc\u001b[3f\u001b[?25h`;
    expect(splitConptyRepaints(encoder.encode(fits))[0]?.repaint).toEqual({ rows: 3, cols: 80, cursorRow: 2 });
  });

  it('ignores other window operations and incomplete sequences', () => {
    const bytes = encoder.encode('\u001b[14t\u001b[8;0;80t\u001b[8;24t\u001b[8;24;80');
    expect(splitConptyRepaints(bytes)).toEqual([{ bytes }]);
  });
});

describe('conptyRepaintAlignment (HS2-8QY2ZX)', () => {
  it("feeds the rows above ConPTY's cursor row into scrollback from the bottom row", () => {
    expect(conptyRepaintAlignment({ rows: 60, cols: 45, cursorRow: 23 }, 59, 60)).toBe(
      `\u001b[60;1H${'\n'.repeat(36)}`,
    );
  });

  it("falls back to the previous size's last row, and does nothing without either", () => {
    expect(conptyRepaintAlignment({ rows: 60, cols: 45, previousRows: 24 }, 40, 60)).toBe(
      `\u001b[60;1H${'\n'.repeat(17)}`,
    );
    expect(conptyRepaintAlignment({ rows: 60, cols: 45 }, 59, 60)).toBe('');
  });

  it("does nothing when xterm's cursor is not below ConPTY's", () => {
    expect(conptyRepaintAlignment({ rows: 60, cols: 45, cursorRow: 23 }, 23, 60)).toBe('');
    expect(conptyRepaintAlignment({ rows: 60, cols: 45, cursorRow: 23 }, 5, 60)).toBe('');
  });
});

describe('createOrderedTerminalWriter (HS2-8QY2ZX)', () => {
  const fake = () => {
    const writes: string[] = [];
    const callbacks: (() => void)[] = [];
    const target: ConptyReplayTarget = {
      write(data, callback) {
        writes.push(typeof data === 'string' ? data : new TextDecoder().decode(data));
        if (callback) callbacks.push(callback);
      },
    };
    const parse = () => {
      callbacks.shift()?.();
    };
    return { target, writes, callbacks, parse };
  };
  const segment = (text: string, repaint?: ConptyReplaySegment['repaint']): ConptyReplaySegment => ({
    bytes: encoder.encode(text),
    ...(repaint ? { repaint } : {}),
  });

  it('passes a plain write straight through, with or without a callback', () => {
    const { target, writes, callbacks } = fake();
    const writer = createOrderedTerminalWriter(target, () => 'never');
    let done = 0;
    writer.write([segment('a')]);
    writer.write([segment('b')], () => {
      done += 1;
    });
    writer.write([]);
    expect(writes).toEqual(['a', 'b', '']);
    callbacks[0]?.();
    expect(done).toBe(1);
  });

  it('aligns before each repaint after the bytes before it are parsed, holding later writes in order', () => {
    const { target, writes, parse } = fake();
    const measured: number[] = [];
    const writer = createOrderedTerminalWriter(target, (repaint) => {
      measured.push(repaint.rows);
      return `<align ${String(repaint.rows)}>`;
    });
    let done = 0;
    writer.write(
      [segment('history'), segment('repaint-1', { rows: 60, cols: 45 }), segment('repaint-2', { rows: 30, cols: 45 })],
      () => {
        done += 1;
      },
    );
    writer.write([segment('live-1')]);
    writer.write([segment('replay-2'), segment('repaint-3', { rows: 10, cols: 45 })]);
    writer.write([segment('live-2')]);
    expect(writes).toEqual(['history']);
    expect(measured).toEqual([]);
    parse();
    expect(writes).toEqual(['history', '<align 60>', 'repaint-1']);
    parse();
    expect(writes.slice(3)).toEqual(['<align 30>', 'repaint-2']);
    expect(done).toBe(0);
    parse();
    expect(done).toBe(1);
    // The held live write, then the next split replay, which holds the write after it again.
    expect(writes.slice(5)).toEqual(['live-1', 'replay-2']);
    parse();
    expect(writes.slice(7)).toEqual(['<align 10>', 'repaint-3']);
    parse();
    expect(writes.slice(9)).toEqual(['live-2']);
    expect(measured).toEqual([60, 30, 10]);
  });

  it('writes nothing extra when a repaint needs no alignment, and splits a lone repaint segment', () => {
    const { target, writes, parse } = fake();
    const writer = createOrderedTerminalWriter(target, () => '');
    writer.write([segment('repaint', { rows: 24, cols: 80 })]);
    writer.write([segment('live')]);
    expect(writes).toEqual(['repaint']);
    parse();
    expect(writes).toEqual(['repaint', 'live']);
  });
});
