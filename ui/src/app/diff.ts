/** One row of a file diff view. `no` is the line's number in the new file
 * (removed lines: in the old file); `oldNo`/`newNo`, when set, are its
 * numbers on each side (0: not on that side). A `gap` row stands for
 * skipped lines. */
export type DiffRow =
  | { kind: 'ctx' | 'add' | 'del'; no: number; text: string; oldNo?: number; newNo?: number }
  | { kind: 'gap'; no: null; text: '' };

/** Unchanged lines kept around each change. */
const CONTEXT = 3;
/** Above this many LCS cells, a changed middle is shown as removed + added. */
const MAX_CELLS = 250_000;

type Op = { kind: 'ctx' | 'add' | 'del'; oldNo: number; newNo: number; text: string };

/**
 * Line diff of `oldText` → `newText` (`null` = a new file: every line added),
 * cut into hunks with {@link CONTEXT} lines around each change.
 */
export function lineDiff(oldText: string | null, newText: string): DiffRow[] {
  const b = newText.split('\n');
  if (oldText === null) return b.map((text, i) => ({ kind: 'add', no: i + 1, text }));
  const a = oldText.split('\n');
  const ops = diffOps(a, b);
  if (!ops.some((o) => o.kind !== 'ctx')) return [];
  // Keep changes plus CONTEXT lines either side; mark skipped runs with a gap.
  const keep = ops.map(() => false);
  ops.forEach((o, i) => {
    if (o.kind === 'ctx') return;
    for (let j = Math.max(0, i - CONTEXT); j <= Math.min(ops.length - 1, i + CONTEXT); j++) keep[j] = true;
  });
  const rows: DiffRow[] = [];
  let skipped = false;
  ops.forEach((o, i) => {
    if (!keep[i]) {
      skipped = true;
      return;
    }
    if (skipped && rows.length) rows.push({ kind: 'gap', no: null, text: '' });
    skipped = false;
    rows.push({ kind: o.kind, no: o.kind === 'del' ? o.oldNo : o.newNo, text: o.text, oldNo: o.kind === 'add' ? 0 : o.oldNo, newNo: o.kind === 'del' ? 0 : o.newNo });
  });
  return rows;
}

function diffOps(a: string[], b: string[]): Op[] {
  let pre = 0;
  while (pre < a.length && pre < b.length && a[pre] === b[pre]) pre++;
  let suf = 0;
  while (suf < a.length - pre && suf < b.length - pre && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf++;
  const ops: Op[] = [];
  for (let i = 0; i < pre; i++) ops.push({ kind: 'ctx', oldNo: i + 1, newNo: i + 1, text: a[i] });
  const am = a.slice(pre, a.length - suf);
  const bm = b.slice(pre, b.length - suf);
  const mid = (am.length + 1) * (bm.length + 1) <= MAX_CELLS ? lcsOps(am, bm) : coarseOps(am, bm);
  for (const o of mid) ops.push({ ...o, oldNo: o.oldNo + pre, newNo: o.newNo + pre });
  for (let i = 0; i < suf; i++) {
    const ai = a.length - suf + i;
    const bi = b.length - suf + i;
    ops.push({ kind: 'ctx', oldNo: ai + 1, newNo: bi + 1, text: a[ai] });
  }
  return ops;
}

/** Everything in the middle removed, then added (too big for LCS). */
function coarseOps(a: string[], b: string[]): Op[] {
  return [
    ...a.map((text, i) => ({ kind: 'del' as const, oldNo: i + 1, newNo: 0, text })),
    ...b.map((text, i) => ({ kind: 'add' as const, oldNo: 0, newNo: i + 1, text })),
  ];
}

/** Longest-common-subsequence diff; removals before additions in a change. */
function lcsOps(a: string[], b: string[]): Op[] {
  const n = a.length;
  const m = b.length;
  const w = m + 1;
  const len = new Uint32Array((n + 1) * w);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      len[i * w + j] = a[i] === b[j] ? len[(i + 1) * w + j + 1] + 1 : Math.max(len[(i + 1) * w + j], len[i * w + j + 1]);
    }
  }
  const ops: Op[] = [];
  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && a[i] === b[j]) {
      ops.push({ kind: 'ctx', oldNo: i + 1, newNo: j + 1, text: a[i] });
      i++;
      j++;
    } else if (i < n && (j >= m || len[(i + 1) * w + j] >= len[i * w + j + 1])) {
      ops.push({ kind: 'del', oldNo: i + 1, newNo: j, text: a[i] });
      i++;
    } else {
      ops.push({ kind: 'add', oldNo: i, newNo: j + 1, text: b[j] });
      j++;
    }
  }
  return ops;
}
