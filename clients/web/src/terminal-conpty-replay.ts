/**
 * Replaying Windows ConPTY output across a resize (HS2-8QY2ZX).
 *
 * ConPTY answers a resize with an in-band repaint of its own screen: `CSI 8;rows;cols t`, `CSI H`,
 * each row ending in `CSI K`, then an absolute cursor move and `CSI ?25h`. A live viewer grows its
 * rows the way ConPTY does (HS2-X4RZA7), so the repaint lands on identical rows. A replay is parsed
 * at the viewer's current size instead: history printed on a shorter ConPTY screen has already
 * scrolled further down xterm's screen than ConPTY's screen reached, so a repaint drawn from row 0
 * overwrites history rows above ConPTY's screen top.
 *
 * Before each replayed repaint the viewer therefore pushes the rows above ConPTY's screen top into
 * scrollback: it moves to its bottom row and feeds `cursorY - target` lines, where `target` is
 * ConPTY's cursor row. The repaint's own closing cursor move names that row exactly, for a grow
 * and a shrink alike. Without one (the program hid the cursor) the previous in-band size's last
 * row stands in, as the ticket's design sketch has it; without either, nothing moves.
 */

const ESC = 0x1b,
  BRACKET = 0x5b,
  LINE_FEED = 0x0a;

/** One in-band ConPTY resize repaint found in a replay. */
export interface ConptyRepaint {
  /** The new ConPTY size the repaint draws. */
  rows: number;
  cols: number;
  /** ConPTY's 0-based cursor row once the repaint is drawn: its closing cursor move. */
  cursorRow?: number;
  /** The rows of the previous in-band size in the same replay, when one came before. */
  previousRows?: number;
}

/** A run of replay bytes, starting at a repaint when `repaint` is set. */
export interface ConptyReplaySegment {
  bytes: Uint8Array;
  repaint?: ConptyRepaint;
}

interface Csi {
  /** Index of the ESC that starts the sequence. */
  start: number;
  /** Index just past the final byte. */
  end: number;
  params: string;
  final: string;
}

/** The CSI sequence starting at `index` (an ESC), or undefined when it is not a complete one. */
function csiAt(bytes: Uint8Array, index: number): Csi | undefined {
  if (bytes[index] !== ESC || bytes[index + 1] !== BRACKET) return undefined;
  let cursor = index + 2;
  // Parameter (0x30-0x3f) and intermediate (0x20-0x2f) bytes, then one final byte (0x40-0x7e).
  while (cursor < bytes.length && (bytes[cursor] ?? 0) >= 0x20 && (bytes[cursor] ?? 0) <= 0x3f) cursor += 1;
  const final = bytes[cursor];
  if (final === undefined || final < 0x40 || final > 0x7e) return undefined;
  return {
    start: index,
    end: cursor + 1,
    params: String.fromCharCode(...bytes.subarray(index + 2, cursor)),
    final: String.fromCharCode(final),
  };
}

/** `CSI 8;rows;cols t`: the size report ConPTY opens a resize repaint with. */
function resizeReport(csi: Csi): { rows: number; cols: number } | undefined {
  if (csi.final !== 't') return undefined;
  const match = /^8;(\d{1,5});(\d{1,5})$/.exec(csi.params);
  if (!match) return undefined;
  const rows = Number(match[1]),
    cols = Number(match[2]);
  return rows > 0 && cols > 0 ? { rows, cols } : undefined;
}

/** The 0-based row an absolute cursor move (`CSI row;col H` or `f`) goes to. */
function cursorMoveRow(csi: Csi): number | undefined {
  if (csi.final !== 'H' && csi.final !== 'f') return undefined;
  const match = /^(\d*)(?:;\d*)?$/.exec(csi.params);
  if (!match) return undefined;
  return Math.max(1, Number(match[1] || '1')) - 1;
}

/**
 * ConPTY's cursor row after the repaint whose size report ends at `from`: the last absolute cursor
 * move before the repaint shows the cursor again. A repaint writes at most `rows - 1` line feeds;
 * past them (or at the next size report) the bytes are the program's again and the row is unknown.
 */
function repaintCursorRow(bytes: Uint8Array, from: number, rows: number): number | undefined {
  let row: number | undefined,
    feeds = 0;
  for (let index = from; index < bytes.length; index += 1) {
    const byte = bytes[index];
    if (byte === LINE_FEED) {
      feeds += 1;
      if (feeds > rows - 1) return undefined;
      continue;
    }
    if (byte !== ESC) continue;
    const csi = csiAt(bytes, index);
    if (!csi) continue;
    if (resizeReport(csi)) return undefined;
    if (csi.params === '?25' && csi.final === 'h') return row;
    row = cursorMoveRow(csi) ?? row;
    index = csi.end - 1;
  }
  return undefined;
}

/**
 * Split a replay before each in-band ConPTY resize repaint. A replay without one is a single
 * segment holding the same bytes.
 */
export function splitConptyRepaints(bytes: Uint8Array): ConptyReplaySegment[] {
  const segments: ConptyReplaySegment[] = [];
  let segmentStart = 0,
    pending: ConptyRepaint | undefined,
    previousRows: number | undefined;
  for (let index = 0; index < bytes.length; index += 1) {
    if (bytes[index] !== ESC) continue;
    const csi = csiAt(bytes, index);
    if (!csi) continue;
    const size = resizeReport(csi);
    index = csi.end - 1;
    if (!size) continue;
    segments.push({ bytes: bytes.subarray(segmentStart, csi.start), ...(pending ? { repaint: pending } : {}) });
    segmentStart = csi.start;
    const cursorRow = repaintCursorRow(bytes, csi.end, size.rows);
    pending = {
      ...size,
      ...(cursorRow === undefined ? {} : { cursorRow }),
      ...(previousRows === undefined ? {} : { previousRows }),
    };
    previousRows = size.rows;
  }
  if (!pending) return [{ bytes }];
  segments.push({ bytes: bytes.subarray(segmentStart), repaint: pending });
  return segments.filter((segment) => segment.repaint !== undefined || segment.bytes.length > 0);
}

/**
 * The bytes that line xterm's screen up with ConPTY's before `repaint` is written: move to the
 * bottom of the `viewerRows`-row screen and feed the rows above ConPTY's screen top into
 * scrollback. Empty when xterm's cursor (`cursorY`) is not below ConPTY's.
 */
export function conptyRepaintAlignment(repaint: ConptyRepaint, cursorY: number, viewerRows: number): string {
  const target = repaint.cursorRow ?? (repaint.previousRows === undefined ? undefined : repaint.previousRows - 1);
  if (target === undefined) return '';
  const feeds = Math.min(cursorY, viewerRows - 1) - target;
  return feeds > 0 ? `\u001b[${String(viewerRows)};1H${'\n'.repeat(feeds)}` : '';
}

/** The part of an xterm `Terminal` the ordered writer drives. */
export interface ConptyReplayTarget {
  write(data: string | Uint8Array, callback?: () => void): void;
}

export interface OrderedTerminalWriter {
  /**
   * Write `segments` in order. Before each repaint segment, `alignmentFor` reads the emulator,
   * which has parsed everything before it, and returns the bytes to write first. Every write made
   * meanwhile waits until the last segment is parsed, so live output cannot land inside the
   * replay. `done` runs once the last segment is parsed.
   */
  write(segments: readonly ConptyReplaySegment[], done?: () => void): void;
}

export function createOrderedTerminalWriter(
  target: ConptyReplayTarget,
  alignmentFor: (repaint: ConptyRepaint) => string,
): OrderedTerminalWriter {
  // Writes made while a split replay is parsed; each returns whether it started another split.
  const held: (() => boolean)[] = [];
  let busy = false;
  const release = () => {
    busy = false;
    for (let next = held.shift(); next; next = held.shift()) if (next()) return;
  };
  /** Write now or hold; true when this write starts a split replay that holds later ones. */
  const write = (segments: readonly ConptyReplaySegment[], done?: () => void): boolean => {
    if (busy) {
      held.push(() => write(segments, done));
      return false;
    }
    const [only] = segments;
    if (segments.length <= 1 && only?.repaint === undefined) {
      const bytes = only?.bytes ?? new Uint8Array();
      if (done) target.write(bytes, done);
      else target.write(bytes);
      return false;
    }
    busy = true;
    let index = 0;
    const next = () => {
      const segment = segments.at(index);
      index += 1;
      if (!segment) return;
      const alignment = segment.repaint ? alignmentFor(segment.repaint) : '';
      if (alignment) target.write(alignment);
      const last = index >= segments.length;
      target.write(
        segment.bytes,
        last
          ? () => {
              done?.();
              release();
            }
          : next,
      );
    };
    next();
    return true;
  };
  return {
    write(segments, done) {
      write(segments, done);
    },
  };
}
