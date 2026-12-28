import { signal } from '@angular/core';
import type { IBuffer, IBufferLine, IDecoration, IDisposable, IMarker, ITheme, Terminal } from '@xterm/xterm';
import { FindState, MAX_PAINTED, NO_MATCH, fold, matchesIn, nearest, stepped } from './find';

/** Output comes in bursts: search again once it pauses this long. */
const SETTLE_MS = 150;
/** But no later than this while it keeps coming. */
const SETTLE_MAX_MS = 1000;
/** How much of the text colour a match's wash holds. */
const WASH = 0.22;

/** Part of a match on one row, in cells. */
interface Span {
  row: number;
  col: number;
  width: number;
}
/** A match: one span, or one per row where the line wraps. */
export type TermMatch = Span[];

/** `bg` with a share of `fg` in it, as #rrggbb (all xterm takes for a decoration). */
export function mix(bg: string, fg: string, share: number): string {
  const at = (hex: string, i: number) => parseInt(hex.slice(1 + i * 2, 3 + i * 2), 16);
  return '#' + [0, 1, 2].map((i) => Math.round(at(bg, i) * (1 - share) + at(fg, i) * share).toString(16).padStart(2, '0')).join('');
}

/** A row's text, and for each of its characters the cell it is in. */
function rowCells(line: IBufferLine, cols: number): { text: string; cells: [col: number, width: number][] } {
  let text = '';
  const cells: [number, number][] = [];
  for (let col = 0; col < Math.min(cols, line.length); col++) {
    const cell = line.getCell(col);
    const width = cell?.getWidth() ?? 1;
    if (width === 0) continue; // the second half of a wide character
    const chars = cell?.getChars() || ' ';
    text += chars;
    for (let i = 0; i < chars.length; i++) cells.push([col, width]);
  }
  return { text, cells };
}

/** Every match in the buffer, from the top; a wrapped line is read as one. */
export function findInBuffer(buffer: IBuffer, cols: number, query: string): TermMatch[] {
  const folded = fold(query);
  const out: TermMatch[] = [];
  if (!folded) return out;
  for (let first = 0; first < buffer.length; ) {
    let end = first + 1;
    while (end < buffer.length && buffer.getLine(end)?.isWrapped) end++;
    const lines = Array.from({ length: end - first }, (_, i) => buffer.getLine(first + i));
    // The cells are only looked at for a line that has a match.
    if (fold(lines.map((l) => l?.translateToString(false, 0, cols) ?? '').join('')).includes(folded)) {
      const rows = lines.map((l) => (l ? rowCells(l, cols) : { text: '', cells: [] }));
      const at = rows.flatMap((r, i) => r.cells.map(([col, width]) => ({ row: first + i, col, width })));
      for (const start of matchesIn(rows.map((r) => r.text).join(''), folded)) {
        const spans: Span[] = [];
        for (const c of at.slice(start, start + folded.length)) {
          const last = spans.at(-1);
          if (last?.row === c.row) last.width = c.col + c.width - last.col;
          else spans.push({ ...c });
        }
        out.push(spans);
      }
    }
    first = end;
  }
  return out;
}

/** ⌘F in one terminal: finds in its buffer, marks the matches, follows new output. */
export class TerminalFind {
  readonly state = signal<FindState>(NO_MATCH);
  private query = '';
  private matches: TermMatch[] = [];
  private painted: IDecoration[] = [];
  private markers: IMarker[] = [];
  /** The current match's row, kept by xterm as lines scroll away. */
  private anchor: { marker: IMarker; col: number; buffer: string } | null = null;
  private timer?: ReturnType<typeof setTimeout>;
  private dirtySince = 0;
  private readonly subs: IDisposable[];

  constructor(
    private readonly term: Terminal,
    private readonly theme: () => ITheme,
    /** tmux keeps the history, so there is only the screen to search. */
    private readonly screenOnly: () => boolean,
  ) {
    this.subs = [term.onWriteParsed(() => this.later()), term.onResize(() => this.later())];
  }

  find(query: string): void {
    this.query = query;
    this.search();
    this.go(this.matches.length - 1);
  }

  step(dir: 1 | -1): void {
    this.refresh();
    this.go(stepped(this.state(), dir));
  }

  clear(): void {
    clearTimeout(this.timer);
    this.query = '';
    this.matches = [];
    this.unpaint();
    this.state.set(NO_MATCH);
  }

  /** Paint again, e.g. in another theme's colours. */
  repaint(): void {
    if (this.query) this.show(this.state().index);
  }

  dispose(): void {
    this.clear();
    this.subs.forEach((s) => s.dispose());
  }

  private later(): void {
    if (!this.query) return;
    const now = Date.now();
    this.dirtySince ||= now;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.refresh(), Math.max(0, Math.min(SETTLE_MS, this.dirtySince + SETTLE_MAX_MS - now)));
  }

  private search(): void {
    clearTimeout(this.timer);
    this.dirtySince = 0;
    this.matches = findInBuffer(this.term.buffer.active, this.term.cols, this.query);
  }

  /** The buffer may have changed: search again and keep the current match, without scrolling. */
  private refresh(): void {
    if (!this.query) return;
    const a = this.anchor;
    const row = a && a.buffer === this.term.buffer.active.type ? a.marker.line : null;
    this.search();
    let i = this.matches.length - 1;
    if (a && row !== null) {
      // The same match, else the one just before where it was.
      while (i > 0 && (this.matches[i][0].row > row || (this.matches[i][0].row === row && this.matches[i][0].col > a.col))) i--;
    }
    this.show(i);
  }

  private go(index: number): void {
    this.show(index);
    const row = this.matches[index]?.[0].row;
    if (row === undefined) return;
    const top = this.term.buffer.active.viewportY;
    if (row < top || row >= top + this.term.rows) this.term.scrollToLine(Math.max(0, row - (this.term.rows >> 1)));
  }

  private show(index: number): void {
    this.unpaint();
    const total = this.matches.length;
    const buffer = this.term.buffer.active;
    const screenOnly = buffer.type === 'alternate' || this.screenOnly();
    this.state.set({ index, total, ...(screenOnly ? { screenOnly } : {}) });
    const { background: bg, foreground: fg } = this.theme();
    if (index < 0 || !bg || !fg) return;
    const wash = mix(bg, fg, WASH);
    const [from, to] = nearest(total, index, MAX_PAINTED);
    for (let i = from; i < to; i++) {
      const on = i === index;
      for (const s of this.matches[i]) {
        const marker = this.term.registerMarker(s.row - buffer.baseY - buffer.cursorY);
        if (!marker) continue;
        this.markers.push(marker);
        if (on && !this.anchor) this.anchor = { marker, col: s.col, buffer: buffer.type };
        const d = this.term.registerDecoration({
          marker,
          x: s.col,
          width: s.width,
          backgroundColor: on ? fg : wash,
          ...(on ? { foregroundColor: bg, layer: 'top' as const } : {}),
        });
        if (d) this.painted.push(d);
      }
    }
  }

  private unpaint(): void {
    this.painted.forEach((d) => d.dispose());
    this.markers.forEach((m) => m.dispose());
    this.painted = [];
    this.markers = [];
    this.anchor = null;
  }
}
