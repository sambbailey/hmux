import assert from 'node:assert/strict';
import { test } from 'node:test';
import { DatabaseSync } from 'node:sqlite';
import { modelStats, summary } from './model-stats.mjs';

function board() {
  const db = new DatabaseSync(':memory:');
  db.exec(`
    CREATE TABLE tickets (project_id TEXT, id INTEGER, title TEXT, merge_sha TEXT);
    CREATE TABLE ticket_runs (id INTEGER PRIMARY KEY, project_id TEXT, ticket_id INTEGER, config_json TEXT, base_sha TEXT, submitted_sha TEXT);
    CREATE TABLE ticket_events (id INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT, ticket_id INTEGER, run_id INTEGER, kind TEXT, payload_json TEXT);
  `);
  let runs = 0;
  return {
    db,
    ticket(id, events, { project = 'p', config = {} } = {}) {
      const run = ++runs;
      db.prepare('INSERT INTO tickets VALUES (?, ?, ?, NULL)').run(project, id, `T ${id}`);
      db.prepare('INSERT INTO ticket_runs VALUES (?, ?, ?, ?, ?, ?)').run(run, project, id, JSON.stringify(config), 'base', 'tip');
      for (const [kind, payload = {}] of events) {
        db.prepare('INSERT INTO ticket_events (project_id, ticket_id, run_id, kind, payload_json) VALUES (?, ?, ?, ?, ?)')
          .run(project, id, run, kind, JSON.stringify(payload));
      }
    },
  };
}

const started = (model) => ['model_started', { model }];
const submit = (added, deleted) => ['submit', added === undefined ? {} : { diff: [1, added, deleted] }];
const rows = (db, sizeOf = () => null) => modelStats(db, { project: 'p', sizeOf });
const one = (events, opts) => {
  const b = board();
  b.ticket(1, events, opts);
  return rows(b.db)[0];
};

test('a run that passed first time', () => {
  assert.deepEqual(one([started('claude-sonnet-5-5'), submit(10, 5), ['review_pass']]), {
    id: 1, title: 'T 1', start: 'claude-sonnet-5-5', movedEarly: false, passedFirst: true, lines: 15,
  });
});

test('sent back first and passed later is not a first-time pass', () => {
  const r = one([started('m'), submit(1, 0), ['review_send_back'], submit(400, 0), ['review_pass']]);
  assert.equal(r.passedFirst, false);
  assert.equal(r.lines, 1, 'the size at the first verdict');
});

test('giving up as the first verdict is not a pass', () => {
  assert.equal(one([started('m'), submit(1, 0), ['review_gave_up']]).passedFirst, false);
});

test('an old run starts on what it was first escalated from', () => {
  const r = one([submit(1, 0), ['advisor_escalated', { from: 'sonnet', to: 'opus' }], ['review_pass']], {
    config: { model: 'opus', advisor_enabled: true },
  });
  assert.equal(r.start, 'sonnet');
  assert.equal(r.movedEarly, false, 'moved after its first submit');
});

test('an old run’s start comes from its saved config', () => {
  const start = (config) => one([submit(1, 0), ['review_pass']], { config }).start;
  assert.equal(start({ model: 'haiku' }), 'haiku');
  assert.equal(start({ model: null, advisor_enabled: true, advisor_base_model: 'sonnet' }), 'sonnet');
  assert.equal(start({ model: null }), 'default');
});

test('one moved before its first submit is a group of its own', () => {
  const b = board();
  b.ticket(1, [started('claude-sonnet-5-5'), ['advisor_escalated', { from: 'claude-sonnet-5-5' }], submit(1, 0), ['review_pass']]);
  b.ticket(2, [started('claude-sonnet-5-6'), submit(500, 0), ['review_send_back']]);
  b.ticket(3, [started('claude-opus-5-5'), submit(), ['review_pass']]);
  const all = rows(b.db);
  assert.equal(all[0].movedEarly, true);
  assert.deepEqual(summary(all).map((g) => [g.group, g.all, g.small, g.large, g.unknown]), [
    ['opus', [1, 1], [0, 0], [0, 0], [1, 1]],
    ['sonnet', [1, 0], [0, 0], [1, 0], [0, 0]],
    ['sonnet, moved before the first submit', [1, 1], [1, 1], [0, 0], [0, 0]],
  ]);
});

test('size comes from git without a recorded diff, else is unknown', () => {
  const b = board();
  b.ticket(1, [submit(), ['review_pass']]);
  assert.equal(rows(b.db, (t, run) => (t.id === 1 && run.base_sha === 'base' ? 42 : null))[0].lines, 42);
  assert.equal(rows(b.db)[0].lines, null);
});

test('other projects and tickets without a verdict are left out', () => {
  const b = board();
  b.ticket(1, [submit(1, 0), ['review_pass']], { project: 'other' });
  b.ticket(2, [submit(1, 0)]);
  assert.deepEqual(rows(b.db), []);
});
