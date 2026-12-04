import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, HmuxApi } from './api.service';
import { EFFORTS, EffortSwitcher, showsEffort } from './effort';
import { slashCommandWrites, PENDING_MS } from './model';

const agent = (over: Partial<AgentDto> = {}): AgentDto => ({ id: 'a1', name: 'a', status: 'idle', effort: 'medium', ...over });

function setup() {
  const writePane = vi.fn(async (_id: string, _d: string) => {});
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { writePane } }] });
  return { sw: TestBed.inject(EffortSwitcher), writePane };
}

describe('effort helpers', () => {
  it('lists the five levels lowest first', () => {
    expect(EFFORTS.map((e) => e.value)).toEqual(['low', 'medium', 'high', 'xhigh', 'max']);
    expect(EFFORTS.map((e) => e.label)).toEqual(['Low', 'Medium', 'High', 'Extra high', 'Max']);
  });

  it('shows_effort_only_for_claude_tabs_with_a_known_level', () => {
    expect(showsEffort(agent())).toBe(true);
    expect(showsEffort(agent({ kind: 'claude' }))).toBe(true);
    expect(showsEffort(agent({ kind: 'shell', effort: 'high' }))).toBe(false);
    expect(showsEffort(agent({ kind: 'shell', claudeActive: true, effort: 'high' }))).toBe(true);
    expect(showsEffort(agent({ effort: undefined }))).toBe(false);
    expect(showsEffort(agent({ effort: null }))).toBe(false);
    expect(showsEffort(agent({ effort: 'ultracode' }))).toBe(false);
  });
});

describe('EffortSwitcher', () => {
  it('display_is_reported_level', () => {
    const { sw } = setup();
    expect(sw.display(agent({ effort: 'xhigh' }))).toEqual({ label: 'Extra high', value: 'xhigh', pending: false });
  });

  it('pick_types_effort_command_then_enter', async () => {
    const { sw, writePane } = setup();
    expect(await sw.choose(agent(), 'high')).toBe(true);
    expect(writePane.mock.calls).toEqual(slashCommandWrites('/effort high').map((d) => ['a1', d]));
  });

  it('pick_while_busy_types_nothing', async () => {
    const { sw, writePane } = setup();
    for (const status of ['running', 'needs_you', 'stopped']) {
      expect(await sw.choose(agent({ status }), 'high')).toBe(false);
    }
    expect(writePane).not.toHaveBeenCalled();
  });

  it('a pick mid-task is held, shown pending, and sent once the agent is idle', async () => {
    const { sw, writePane } = setup();
    for (const status of ['running', 'needs_you']) expect(sw.hold(agent({ status }), 'high')).toBe(true);
    expect(sw.hold(agent({ status: 'stopped' }), 'max')).toBe(false);
    expect(sw.display(agent({ status: 'running' }))).toEqual({ label: 'High', value: 'high', pending: true });
    await sw.flush(agent({ status: 'running' }));
    expect(writePane).not.toHaveBeenCalled();
    await sw.flush(agent({ status: 'idle' }));
    expect(writePane.mock.calls).toEqual(slashCommandWrites('/effort high').map((d) => ['a1', d]));
    await sw.flush(agent({ status: 'idle' }));
    expect(writePane).toHaveBeenCalledTimes(slashCommandWrites('/effort high').length);
  });

  it('pick_of_current_level_types_nothing', async () => {
    const { sw, writePane } = setup();
    expect(await sw.choose(agent({ effort: 'high' }), 'high')).toBe(false);
    expect(writePane).not.toHaveBeenCalled();
  });

  it('refuses a level that is not one of the five', async () => {
    const { sw, writePane } = setup();
    expect(await sw.choose(agent(), 'ultracode')).toBe(false);
    expect(writePane).not.toHaveBeenCalled();
  });

  it('pending_shows_picked_level_until_report_changes', async () => {
    const { sw } = setup();
    const a = agent({ effort: 'medium' });
    await sw.choose(a, 'max');
    expect(sw.display(a)).toEqual({ label: 'Max', value: 'max', pending: true });
    // The statusline confirms: reported level changed, so the pick is over.
    expect(sw.display({ ...a, effort: 'max' })).toEqual({ label: 'Max', value: 'max', pending: false });
    expect(sw.display({ ...a, effort: 'low' })).toEqual({ label: 'Low', value: 'low', pending: false });
  });

  it('pending_expires_after_30s', async () => {
    const { sw } = setup();
    const a = agent({ effort: 'medium' });
    await sw.choose(a, 'max');
    expect(sw.display(a, Date.now() + PENDING_MS + 1)).toEqual({ label: 'Medium', value: 'medium', pending: false });
  });

  it('pending_is_dropped_once_the_report_changes_and_never_comes_back', async () => {
    const { sw } = setup();
    const a = agent({ effort: 'medium' });
    await sw.choose(a, 'max');
    sw.settle({ ...a, effort: 'max' }); // confirmed
    expect(sw.pending()['a1']).toBeUndefined();
    // The user later types /effort medium themselves: not the old pick resurfacing.
    expect(sw.display({ ...a, effort: 'medium' })).toEqual({ label: 'Medium', value: 'medium', pending: false });
  });

  it('settle_keeps_a_pick_while_the_report_is_unchanged', async () => {
    const { sw } = setup();
    const a = agent({ effort: 'medium' });
    await sw.choose(a, 'max');
    sw.settle(a);
    expect(sw.pending()['a1']?.value).toBe('max');
  });

  it('can_pick_the_reported_level_to_undo_a_pending_pick', async () => {
    const { sw, writePane } = setup();
    const a = agent({ effort: 'medium' });
    await sw.choose(a, 'max');
    writePane.mockClear();
    expect(await sw.choose(a, 'medium')).toBe(true);
    expect(writePane.mock.calls.map((c) => c[1])).toEqual(slashCommandWrites('/effort medium'));
  });
});
