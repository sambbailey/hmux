#!/usr/bin/env node
// How tickets did by the model they started on. Reads the board's database and
// never writes it.
//
//   node scripts/model-stats.mjs --project <id> [--db <path>] [--repo <path>]

import { execFileSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const VERDICTS = ['review_pass', 'review_send_back', 'review_gave_up'];
/** Changes under this many lines count as small. */
const SMALL = 300;

function startOf(events, run) {
  const started = events.find((e) => e.kind === 'model_started');
  if (started) return started.payload.model ?? 'default';
  const moved = events.find((e) => e.kind === 'advisor_escalated');
  if (moved?.payload.from) return moved.payload.from;
  const cfg = JSON.parse(run.config_json || '{}');
  return cfg.model ?? (cfg.advisor_enabled ? cfg.advisor_base_model : null) ?? 'default';
}

/**
 * One row per reviewed ticket, from its first run with a verdict. `sizeOf`
 * gives the changed lines of a run that recorded no size, or null.
 */
export function modelStats(db, { project, sizeOf }) {
  const tickets = db.prepare('SELECT id, title, merge_sha FROM tickets WHERE project_id = ? ORDER BY id').all(project);
  const runs = db.prepare('SELECT * FROM ticket_runs WHERE project_id = ? AND ticket_id = ? ORDER BY id');
  const eventsOf = db.prepare('SELECT kind, payload_json FROM ticket_events WHERE project_id = ? AND run_id = ? ORDER BY id');
  const rows = [];
  for (const ticket of tickets) {
    for (const run of runs.all(project, ticket.id)) {
      const events = eventsOf.all(project, run.id).map((e) => ({ kind: e.kind, payload: JSON.parse(e.payload_json) }));
      const verdict = events.findIndex((e) => VERDICTS.includes(e.kind));
      if (verdict < 0) continue;
      const firstSubmit = events.findIndex((e) => e.kind === 'submit');
      const moved = events.findIndex((e) => e.kind === 'advisor_escalated');
      const diff = events.slice(0, verdict).findLast((e) => e.kind === 'submit')?.payload.diff;
      rows.push({
        id: ticket.id,
        title: ticket.title,
        start: startOf(events, run),
        movedEarly: moved >= 0 && (firstSubmit < 0 || moved < firstSubmit),
        passedFirst: events[verdict].kind === 'review_pass',
        lines: diff ? diff[1] + diff[2] : sizeOf(ticket, run),
      });
      break;
    }
  }
  return rows;
}

const family = (model) => /^claude-(sonnet|opus)-/.exec(model)?.[1] ?? model;

/** `[tickets, passed first time]` per starting model, in all and by size. */
export function summary(rows) {
  const groups = new Map();
  for (const r of rows) {
    const group = family(r.start) + (r.movedEarly ? ', moved before the first submit' : '');
    let g = groups.get(group);
    if (!g) groups.set(group, (g = { group, all: [0, 0], small: [0, 0], large: [0, 0], unknown: [0, 0] }));
    const size = r.lines === null ? 'unknown' : r.lines < SMALL ? 'small' : 'large';
    for (const cell of [g.all, g[size]]) {
      cell[0] += 1;
      cell[1] += r.passedFirst ? 1 : 0;
    }
  }
  return [...groups.values()].sort((a, b) => a.group.localeCompare(b.group));
}

/** Changed lines of a run, asked of git; null when git can't say. */
function gitLines(repo) {
  return (ticket, run) => {
    const range = ticket.merge_sha ? `${ticket.merge_sha}^1..${ticket.merge_sha}` : run.submitted_sha && `${run.base_sha}...${run.submitted_sha}`;
    if (!range) return null;
    try {
      const out = execFileSync('git', ['diff', '--numstat', range, '--'], { cwd: repo, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
      // Binary files show `-`: no lines.
      return out.split('\n').reduce((sum, line) => sum + line.split('\t').slice(0, 2).reduce((n, v) => n + (Number(v) || 0), 0), 0);
    } catch {
      return null;
    }
  };
}

function table(cells) {
  const widths = cells[0].map((_, i) => Math.max(...cells.map((row) => String(row[i]).length)));
  return cells.map((row) => row.map((v, i) => String(v).padEnd(widths[i])).join('  ').trimEnd()).join('\n');
}

function main() {
  const { values } = parseArgs({ options: { project: { type: 'string' }, db: { type: 'string' }, repo: { type: 'string' } } });
  const path = values.db ?? join(homedir(), 'Library/Application Support/hmux/hmux.db');
  const db = new DatabaseSync(path, { readOnly: true });
  if (!values.project) {
    console.error('Give --project <id>. Boards in this database:');
    for (const p of db.prepare('SELECT project_id, COUNT(*) AS n FROM tickets GROUP BY project_id ORDER BY project_id').all()) {
      console.error(`  ${p.project_id}  ${p.n} tickets`);
    }
    process.exit(1);
  }
  const rows = modelStats(db, { project: values.project, sizeOf: gitLines(values.repo ?? process.cwd()) });
  const of = ([n, passed]) => (n ? `${passed}/${n}` : '-');
  console.log('Passed review first time, by starting model\n');
  console.log(table([
    ['model', 'tickets', 'passed first', `under ${SMALL} lines`, `${SMALL} or more`, 'size unknown'],
    ...summary(rows).map((g) => [g.group, g.all[0], g.all[1], of(g.small), of(g.large), of(g.unknown)]),
  ]));
  console.log('\nTickets\n');
  console.log(table([
    ['ticket', 'started on', 'moved early', 'passed first', 'lines', 'title'],
    ...rows.map((r) => [`T-${r.id}`, r.start, r.movedEarly ? 'yes' : 'no', r.passedFirst ? 'yes' : 'no', r.lines ?? 'unknown', r.title]),
  ]));
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) main();
