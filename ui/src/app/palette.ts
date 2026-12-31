/**
 * Subsequence fuzzy match: every query character must appear in order in
 * `text` (case-insensitive), the first at the start of a word (so "term"
 * does not match "notes remux"). Higher is better; null means no match. Rewards
 * a prefix hit, word-start hits and consecutive runs; penalises gaps.
 */
export function fuzzyScore(query: string, text: string): number | null {
  const q = query.trim().toLowerCase();
  if (!q) return 0;
  const t = text.toLowerCase();
  const isStart = (i: number) => i === 0 || /[\s\-_/.·]/.test(t[i - 1]);
  let score = 0;
  let ti = 0;
  let prev = -2;
  let first = true;
  for (const ch of q) {
    if (ch === ' ') continue;
    let at = t.indexOf(ch, ti);
    if (first) {
      while (at >= 0 && !isStart(at)) at = t.indexOf(ch, at + 1);
      first = false;
    }
    if (at < 0) return null;
    const wordStart = isStart(at);
    score += 1;
    if (at === prev + 1) score += 3;
    if (wordStart) score += 4;
    if (at === 0) score += 4;
    score -= Math.min(3, at - ti) * 0.25;
    prev = at;
    ti = at + 1;
  }
  return score;
}

export type PaletteGroup = 'Active' | 'Commands' | 'Servers' | 'Agents' | 'Workspaces' | 'Actions' | 'New ticket';
export const GROUP_ORDER: PaletteGroup[] = ['Active', 'Commands', 'Servers', 'Agents', 'Workspaces', 'Actions', 'New ticket'];

export interface PaletteItem {
  id: string;
  group: PaletteGroup;
  label: string;
  /** Muted secondary text (project, path). Also searched. */
  detail?: string;
  /** Right-aligned shortcut or status. */
  hint?: string;
  /** ⌘↵ runs this row wherever the highlight is. */
  cmdEnter?: boolean;
  run: () => void;
}

/** Items matching `query`, grouped in GROUP_ORDER, best match first within a group. */
export function filterPalette<T extends PaletteItem>(items: T[], query: string): T[] {
  const scored = items
    .map((item, i) => ({ item, i, s: fuzzyScore(query, `${item.label} ${item.detail ?? ''}`) }))
    .filter((x): x is { item: T; i: number; s: number } => x.s !== null);
  return scored
    .sort(
      (a, b) =>
        GROUP_ORDER.indexOf(a.item.group) - GROUP_ORDER.indexOf(b.item.group) || b.s - a.s || a.i - b.i,
    )
    .map((x) => x.item);
}

/** The results, then rows made from the text itself, unless it is the start of a result's name (⌘K → "new" is not a ticket). */
export function withTicketRows<T extends PaletteItem>(results: T[], query: string, make: (text: string) => T[]): T[] {
  const text = query.trim();
  const starts = text.toLowerCase();
  return !text || results.some((r) => r.label.toLowerCase().startsWith(starts)) ? results : [...results, ...make(text)];
}
