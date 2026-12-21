import type { AcpCommand, AuthStatus } from './api.service';
import {
  CLAUDE_ACTIONS,
  slashMenu,
} from './claude-actions';

const signedIn: AuthStatus = {
  loggedIn: true,
  email: 'sam@example.com',
  orgName: 'Acme',
  plan: 'Max',
};

const adapter: AcpCommand[] = [
  { name: 'review', description: 'Review a pull request', hint: 'PR number' },
  { name: 'compact', description: 'Compact the conversation', hint: null },
  { name: 'prereq', description: 'Check prerequisites', hint: null },
  { name: 'login', description: 'Adapter login', hint: null },
];

describe('claude actions', () => {
  it('slashMenu prefix before substring', () => {
    const out = slashMenu('re', signedIn, adapter);
    const names = out.flatMap((s) => s.rows.map((r) => r.label));
    expect(names).toEqual(['/review', '/prereq']);
    expect(out[0].rows.map((r) => r.id)).toEqual(['cmd:review', 'cmd:prereq']);
    expect(out[0].rows[0]).toEqual(
      expect.objectContaining({ mono: true, description: 'Review a pull request', hint: 'PR number' }),
    );

    // Case-insensitive prefix match.
    const upper = slashMenu('RE', signedIn, adapter);
    expect(upper.flatMap((s) => s.rows.map((r) => r.label))).toEqual(['/review', '/prereq']);
  });

  it('hmux owns login over adapter login', () => {
    const out = slashMenu('log', signedIn, adapter);
    const rows = out.flatMap((s) => s.rows);
    expect(rows.map((r) => r.id)).toEqual(['action:login', 'action:logout']);
    expect(rows.some((r) => r.id === 'cmd:login')).toBe(false);
  });

  it('empty query lists all', () => {
    const out = slashMenu('', signedIn, adapter);
    expect(out.map((s) => s.heading)).toEqual(['hmux', 'Claude Code']);
    expect(out[0].rows.map((r) => r.id)).toEqual(['action:login', 'action:logout']);
    expect(out[1].rows.map((r) => r.id)).toEqual(['cmd:review', 'cmd:compact', 'cmd:prereq']);
    expect(out[1].rows[1].hint).toBeUndefined();
  });

  it('no matches gives no sections', () => {
    expect(slashMenu('zzz', signedIn, adapter)).toEqual([]);
  });

  it('hmux owns login case-insensitively over adapter Login', () => {
    const out = slashMenu('', signedIn, [
      { name: 'Login', description: 'Adapter login', hint: null },
      { name: 'review', description: 'Review a pull request', hint: null },
    ]);
    const ids = out.flatMap((s) => s.rows.map((r) => r.id));
    expect(ids).toEqual(['action:login', 'action:logout', 'cmd:review']);
  });

  it('exposes reload with no slash', () => {
    const reload = CLAUDE_ACTIONS.find((a) => a.id === 'reload');
    expect(reload?.slash).toBeUndefined();
  });
});
