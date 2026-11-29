import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi } from './api.service';
import { ModelSwitcher, aliasOf, canSwitchModel, showsModel } from './model';

describe('model helpers', () => {
  it('aliasOf finds the family in an id', () => {
    expect(aliasOf('claude-opus-5-5')).toBe('opus');
    expect(aliasOf('Sonnet 4.5')).toBe('sonnet');
    expect(aliasOf('claude-haiku-4-5')).toBe('haiku');
    expect(aliasOf('gpt')).toBeNull();
    expect(aliasOf(null)).toBeNull();
  });

  it('only idle and done agents can switch', () => {
    const a = (status: string) => ({ id: 'a', name: 'a', status });
    expect(['idle', 'done', 'running', 'needs_you', 'stopped'].map((s) => canSwitchModel(a(s)))).toEqual([
      true,
      true,
      false,
      false,
      false,
    ]);
  });

  it('Claude agents and Terminals running Claude show a model', () => {
    expect(showsModel({ id: 'a', name: 'a', status: 'idle' })).toBe(true);
    expect(showsModel({ id: 'a', name: 'a', status: 'idle', kind: 'shell' })).toBe(false);
    expect(showsModel({ id: 'a', name: 'a', status: 'idle', kind: 'shell', claudeActive: true } as never)).toBe(true);
  });
});

describe('ModelSwitcher', () => {
  it('retries while the pane is still attaching', async () => {
    vi.useFakeTimers();
    try {
      let fails = 2;
      const writePane = vi.fn(async (_id: string, _d: string) => {
        if (fails-- > 0) throw 'pane a1 not attached';
      });
      TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { writePane } }] });
      const sw = TestBed.inject(ModelSwitcher);
      const done = sw.choose({ id: 'a1', name: 'a', status: 'idle' }, { alias: 'opus', label: 'Opus' });
      await vi.advanceTimersByTimeAsync(1000);
      expect(await done).toBe(true);
      expect(writePane.mock.calls.map((c) => c[1])).toEqual(['/model opus', '/model opus', '/model opus', '\r']);
    } finally {
      vi.useRealTimers();
    }
  });

  it('picking the current model sends it but shows nothing pending', async () => {
    const writePane = vi.fn(async () => {});
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { writePane } }] });
    const sw = TestBed.inject(ModelSwitcher);
    const agent = { id: 'a1', name: 'a', status: 'idle', model: 'Opus 5.5', modelId: 'claude-opus-5-5' };
    await sw.choose(agent, { alias: 'opus', label: 'Opus' });
    expect(writePane).toHaveBeenCalledTimes(2);
    expect(sw.display(agent)).toEqual({ label: 'Opus 5.5', pending: false });
  });
});
