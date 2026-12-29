import { describe, expect, it, vi } from 'vitest';
import { borrowPaneFocus, claimPaneFocus, clearPaneFocus, releasePaneFocus, repeatPaneFocus } from './pane-focus';

describe('repeatPaneFocus', () => {
  it('tells a new backend which pane is in front, and nothing once it is released', () => {
    const api = { setFocusedAgent: vi.fn(async () => {}) };
    claimPaneFocus(api, 'a1');
    api.setFocusedAgent.mockClear();
    repeatPaneFocus(api);
    expect(api.setFocusedAgent.mock.calls).toEqual([['a1']]);

    releasePaneFocus(api, 'a1');
    api.setFocusedAgent.mockClear();
    repeatPaneFocus(api);
    expect(api.setFocusedAgent).not.toHaveBeenCalled();
  });
});

describe('borrowPaneFocus', () => {
  const fresh = async () => {
    const calls: (string | null)[] = [];
    const api = { setFocusedAgent: vi.fn(async (id: string | null) => void calls.push(id)) };
    clearPaneFocus(api);
    claimPaneFocus(api, 'a');
    calls.length = 0;
    return { api, calls };
  };

  it('gives the focus to another agent, and then back to the pane underneath', async () => {
    const { api, calls } = await fresh();
    const giveBack = await borrowPaneFocus(api, 'b');
    // Cleared first: b may be on another machine, which this one's backend hears nothing of.
    expect(calls).toEqual([null, 'b']);
    calls.length = 0;
    await giveBack();
    expect(calls).toEqual(['a']);
  });

  it('swapping keeps who had it first', async () => {
    const { api, calls } = await fresh();
    const first = await borrowPaneFocus(api, 'b');
    const second = await borrowPaneFocus(api, 'c');
    calls.length = 0;
    await first(); // no longer the one that has it
    expect(calls).toEqual([]);
    await second();
    expect(calls).toEqual(['a']);
  });

  it('a pane that comes or goes underneath does not take it', async () => {
    const { api, calls } = await fresh();
    const giveBack = await borrowPaneFocus(api, 'b');
    calls.length = 0;
    releasePaneFocus(api, 'a');
    claimPaneFocus(api, 'd');
    expect(calls).toEqual([]);
    repeatPaneFocus(api);
    expect(calls).toEqual(['b']);
    await giveBack();
    expect(calls).toEqual(['b', 'd']);
  });

  it('nothing underneath: nothing has it afterwards', async () => {
    const { api, calls } = await fresh();
    releasePaneFocus(api, 'a');
    calls.length = 0;
    await (await borrowPaneFocus(api, 'b'))();
    expect(calls).toEqual(['b', null]);
  });
});
