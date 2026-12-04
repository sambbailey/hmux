/** Lane layout for the Git view's commit graph. Pure, so it is easy to test. */

export interface GraphNode {
  hash: string;
  parents: string[];
}

/**
 * A line in one row: in the top half it runs from the row's top edge at lane
 * `from` to the middle at lane `to`; in the bottom half from the middle at
 * `from` to the bottom edge at `to`.
 */
export interface GraphSeg {
  half: 'top' | 'bottom';
  from: number;
  to: number;
  color: number;
}

export interface GraphRow {
  hash: string;
  lane: number;
  color: number;
  segs: GraphSeg[];
  /** The commit that started this lane (its branch tip in view). */
  tip: string;
}

export interface GraphLayout {
  rows: GraphRow[];
  /** Widest row, in lanes. */
  lanes: number;
}

/**
 * Lay commits (children before parents, newest first) out in lanes. Each
 * lane holds the commit it expects next; a commit takes the first lane that
 * expects it (other lanes expecting it fold in), its first parent carries
 * the lane on, and further parents (merges) take their own lane. `main`, when
 * listed, holds lane 0 (color 0) so the default branch runs straight down the
 * left. Every new lane gets the next color.
 */
export function layoutGraph(commits: GraphNode[], main?: string | null): GraphLayout {
  const lanes: (string | null)[] = [];
  const colors: number[] = [];
  const tips: string[] = [];
  let next = 0;
  if (main && commits.some((c) => c.hash === main)) {
    lanes[0] = main;
    colors[0] = next++;
    tips[0] = main;
  }
  const free = (): number => {
    const i = lanes.indexOf(null);
    return i < 0 ? lanes.length : i;
  };
  const rows: GraphRow[] = [];
  let widest = 0;
  for (const c of commits) {
    const before = lanes.slice();
    const beforeColors = colors.slice();
    let lane = lanes.indexOf(c.hash);
    if (lane < 0) {
      lane = free();
      lanes[lane] = c.hash;
      colors[lane] = next++;
      tips[lane] = c.hash;
    }
    const color = colors[lane];
    const tip = tips[lane];
    const segs: GraphSeg[] = [];
    before.forEach((h, i) => {
      if (h === null || h === undefined) return;
      if (h === c.hash) {
        segs.push({ half: 'top', from: i, to: lane, color: beforeColors[i] });
        if (i !== lane) lanes[i] = null;
      } else {
        segs.push({ half: 'top', from: i, to: i, color: beforeColors[i] });
      }
    });
    lanes[lane] = c.parents[0] ?? null;
    const merged = new Set<number>();
    for (const p of c.parents.slice(1)) {
      let j = lanes.indexOf(p);
      if (j < 0) {
        j = free();
        lanes[j] = p;
        colors[j] = next++;
        tips[j] = tip;
      }
      merged.add(j);
      segs.push({ half: 'bottom', from: lane, to: j, color: colors[j] });
    }
    lanes.forEach((h, i) => {
      if (h === null) return;
      if (i === lane) segs.push({ half: 'bottom', from: lane, to: lane, color });
      else if (!merged.has(i) || before[i] === h) segs.push({ half: 'bottom', from: i, to: i, color: colors[i] });
    });
    while (lanes.length && lanes[lanes.length - 1] === null) lanes.pop();
    widest = Math.max(widest, before.length, lanes.length, lane + 1);
    rows.push({ hash: c.hash, lane, color, segs, tip });
  }
  return { rows, lanes: widest };
}

/** Lane colors: 0 is the default branch (neutral), the rest cycle. */
export const LANE_COLORS = ['var(--text-2)', '#8b8bff', '#e0a458', '#45c46e', '#e879a8', '#5ec8e5', '#c79bff', '#f0c05a', '#ff8a65']; // theme-ok: branch identity hues, the same in every theme

export function laneColor(i: number): string {
  return i === 0 ? LANE_COLORS[0] : LANE_COLORS[1 + ((i - 1) % (LANE_COLORS.length - 1))];
}

/** Commits reachable from `from` by parents (within the listed ones). */
export function reachable(commits: GraphNode[], from: string): Set<string> {
  const byHash = new Map(commits.map((c) => [c.hash, c]));
  const seen = new Set<string>();
  const stack = [from];
  while (stack.length) {
    const h = stack.pop()!;
    if (seen.has(h)) continue;
    const c = byHash.get(h);
    if (!c) continue;
    seen.add(h);
    stack.push(...c.parents);
  }
  return seen;
}
