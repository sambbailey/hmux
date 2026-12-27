import { describe, expect, it, vi } from 'vitest';
import { claimPaneFocus, releasePaneFocus, repeatPaneFocus } from './pane-focus';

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
