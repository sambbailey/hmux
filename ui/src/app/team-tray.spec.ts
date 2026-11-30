import { AgentDto, TeammateDto } from './api.service';
import { isCollapsed, mateColor, nextTarget, setCollapsed, trayState } from './team-tray';

const tm = (paneId: string, name: string, status = 'idle', color: string | null = 'blue'): TeammateDto => ({
  paneId,
  name,
  color,
  status,
  done: false,
});
const lead = (teammates: TeammateDto[], status = 'running'): AgentDto => ({ id: 'a1', name: 'lead', status, teammates });

describe('trayState', () => {
  it('is empty for an agent without teammates', () => {
    expect(trayState(lead([]), false)).toEqual({ team: false, visible: [], dots: [], badge: null });
    expect(trayState({ id: 'a', name: 'x', status: 'idle' }, true).team).toBe(false);
  });

  it('open: every teammate is a tab, no mini dots', () => {
    const s = trayState(lead([tm('%1', 'a'), tm('%2', 'b')]), false);
    expect(s.team).toBe(true);
    expect(s.visible.map((t) => t.name)).toEqual(['a', 'b']);
    expect(s.dots).toEqual([]);
  });

  it('collapsed: no teammate tabs, one dot per teammate carrying colour and status', () => {
    const s = trayState(lead([tm('%1', 'a', 'running', 'blue'), tm('%2', 'b', 'idle', 'green')]), true);
    expect(s.visible).toEqual([]);
    expect(s.dots).toEqual([
      { color: 'blue', status: 'running' },
      { color: 'green', status: 'idle' },
    ]);
  });

  it('badge shows the lead needing you, collapsed or not', () => {
    expect(trayState(lead([tm('%1', 'a')], 'needs_you'), true).badge).toBe('needs_you');
    expect(trayState(lead([tm('%1', 'a')], 'running'), true).badge).toBeNull();
  });
});

describe('nextTarget', () => {
  const a = lead([tm('%1', 'a'), tm('%2', 'b')]);
  it('cycles lead (null) → teammates → lead, both ways', () => {
    expect(nextTarget(a, null, 1)).toBe('%1');
    expect(nextTarget(a, '%1', 1)).toBe('%2');
    expect(nextTarget(a, '%2', 1)).toBeNull();
    expect(nextTarget(a, null, -1)).toBe('%2');
    expect(nextTarget(a, '%2', -1)).toBe('%1');
    expect(nextTarget(a, '%1', -1)).toBeNull();
  });
  it('a vanished current pane counts as the lead; no teammates stays on the lead', () => {
    expect(nextTarget(a, '%9', 1)).toBe('%1');
    expect(nextTarget(lead([]), null, 1)).toBeNull();
  });
});

describe('collapse persistence', () => {
  it('stores per lead id and survives a bad value', () => {
    const mem = new Map<string, string>();
    const st = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) };
    expect(isCollapsed('a1', st)).toBe(false);
    setCollapsed('a1', true, st);
    setCollapsed('a2', true, st);
    expect(isCollapsed('a1', st)).toBe(true);
    setCollapsed('a1', false, st);
    expect(isCollapsed('a1', st)).toBe(false);
    expect(isCollapsed('a2', st)).toBe(true);
    mem.set('hmux.teamCollapsed', '{not json');
    expect(isCollapsed('a1', st)).toBe(false);
  });
});

describe('mateColor', () => {
  it('maps Claude colour names and falls back to grey', () => {
    expect(mateColor('Blue')).toBe(mateColor('blue'));
    expect(mateColor('blue')).not.toBe(mateColor('green'));
    expect(mateColor(null)).toBe('#8a8a93');
    expect(mateColor('not-a-colour')).toBe('#8a8a93');
  });
});
