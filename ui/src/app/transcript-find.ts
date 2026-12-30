import type { DiffRow } from './diff';
import type { FindState } from './find';
import { MAX_PAINTED, fold, matchesIn, nearest } from './find';
import type { CallView, Item } from './transcript-view';

/** A run of text find looks through: one `data-f` element of the transcript, on screen or folded away. */
export interface Segment {
  key: string;
  text: string;
  /** What has to be open for it to show. */
  at: { item: number; group?: string; call?: string };
}

export interface TextMatch {
  seg: Segment;
  start: number;
  end: number;
}

export interface SegmentSource {
  /** A markdown block's text as it reads. */
  plain(markdown: string): string;
  diffRows(c: CallView): DiffRow[];
  resultLine(c: CallView): string;
}

/** The transcript's text in reading order, collapsed or not. */
export function segments(items: readonly Item[], src: SegmentSource): Segment[] {
  const out: Segment[] = [];
  items.forEach((it, i) => {
    const at = { item: i };
    if (it.type === 'prompt') out.push({ key: `i${i}`, text: it.text, at });
    else if (it.type === 'text' || it.type === 'thinking' || it.type === 'agent') out.push({ key: `i${i}`, text: src.plain(it.text), at });
    else if (it.type === 'mate') {
      // The briefs of those who joined are searched one by one; leaving says nothing.
      it.members.forEach((m, n) => m.text && out.push({ key: `i${i}:${n}`, text: src.plain(m.text), at }));
    }
    else if (it.type === 'answered') it.pairs.forEach((p, n) => out.push({ key: `i${i}:${n}`, text: `${p.question} ${p.answer ?? 'Skipped'}`, at }));
    else if (it.type === 'orphan_result') out.push({ key: `i${i}`, text: it.summary, at });
    else if (it.type === 'group') {
      const group = it.calls[0].id;
      for (const c of it.calls) {
        out.push({ key: `${c.id}:call`, text: `${c.name}(${c.arg})`, at: { item: i, group } });
        if (c.diff) src.diffRows(c).forEach((r, n) => out.push({ key: `${c.id}:d${n}`, text: r.text, at: { item: i, group } }));
        if (!c.result) continue;
        // The result line usually repeats the start of the full text: count that once.
        const line = src.resultLine(c);
        if (!c.result.text.includes(line)) out.push({ key: `${c.id}:line`, text: line, at: { item: i, group } });
        out.push({ key: `${c.id}:text`, text: c.result.text, at: { item: i, group, call: c.id } });
      }
    }
  });
  return out;
}

export function findInSegments(segs: readonly Segment[], query: string): TextMatch[] {
  const folded = fold(query);
  return segs.flatMap((seg) => matchesIn(seg.text, folded).map((start) => ({ seg, start, end: start + folded.length })));
}

/** After the conversation changed: where the current match went, else the one before its place. */
export function relocate(matches: readonly TextMatch[], old: TextMatch | null, state: FindState): number {
  if (!old) return matches.length - 1;
  const same = matches.findIndex((m) => m.seg.key === old.seg.key && m.start === old.start);
  return same !== -1 ? same : Math.min(Math.max(state.index, 0), matches.length - 1);
}

/** The DOM ranges of matches within `el`, whose text is the segment's. */
function rangesIn(el: Element, spans: readonly TextMatch[]): Range[] {
  const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  let node = walk.nextNode();
  let base = 0;
  const seek = (offset: number, atEnd: boolean): [Node, number] | null => {
    while (node) {
      const len = node.nodeValue!.length;
      if (offset < base + len || (atEnd && offset === base + len)) return [node, offset - base];
      base += len;
      node = walk.nextNode();
    }
    return null;
  };
  const out: Range[] = [];
  for (const m of spans) {
    const a = seek(m.start, false);
    const b = a && seek(m.end, true);
    if (!a || !b) break; // the text was cut short (a long result's preview)
    const r = document.createRange();
    r.setStart(...a);
    r.setEnd(...b);
    out.push(r);
  }
  return out;
}

const ALL = 'hmx-find';
const CURRENT = 'hmx-find-on';
/** Without the Highlight API: marks the block holding the current match. */
const FALLBACK = 'hmx-find-block';

/** Paints matches with CSS highlights, so the rendered text is left alone. Highlights are
 *  shared by the whole page: each painter adds and takes away only its own ranges. */
export class MatchPainter {
  private mine: { name: string; range: Range }[] = [];
  private block: Element | null = null;

  /** Paint what is on screen; returns the current match's range (null while it isn't rendered). */
  paint(root: Element, matches: readonly TextMatch[], index: number): Range | null {
    this.clear();
    if (index < 0) return null;
    const els = new Map(Array.from(root.querySelectorAll('[data-f]'), (e) => [e.getAttribute('data-f')!, e]));
    const [from, to] = nearest(matches.length, index, MAX_PAINTED);
    const bySeg = new Map<string, TextMatch[]>();
    for (const m of matches.slice(from, to)) {
      const list = bySeg.get(m.seg.key);
      if (list) list.push(m);
      else bySeg.set(m.seg.key, [m]);
    }
    let current: Range | null = null;
    for (const [key, list] of bySeg) {
      const el = els.get(key);
      if (!el) continue;
      rangesIn(el, list).forEach((range, i) => {
        const on = list[i] === matches[index];
        if (on) current = range;
        if (on && !this.supported()) {
          this.block = el;
          el.classList.add(FALLBACK);
        }
        this.add(on ? CURRENT : ALL, range);
      });
    }
    return current;
  }

  clear(): void {
    for (const { name, range } of this.mine) CSS.highlights.get(name)?.delete(range);
    this.mine = [];
    this.block?.classList.remove(FALLBACK);
    this.block = null;
  }

  private supported(): boolean {
    return typeof Highlight !== 'undefined' && typeof CSS !== 'undefined' && 'highlights' in CSS;
  }

  private add(name: string, range: Range): void {
    if (!this.supported()) return;
    let h = CSS.highlights.get(name);
    if (!h) CSS.highlights.set(name, (h = new Highlight()));
    h.add(range);
    this.mine.push({ name, range });
  }
}
