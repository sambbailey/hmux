import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi } from './api.service';
import {
  ClaudeModels,
  FALLBACK_MODELS,
  setClaudeModels,
  STASH_MARK,
  slashCommandWrites,
  DEFAULT_MODEL,
  defaultModelChoices,
  FAVORITE_MODELS,
  MODELS,
  ModelSwitcher,
  canSwitchModel,
  chosenValue,
  listedModel,
  modelByValue,
  showsModel,
  validModelValue,
} from './model';

describe('model helpers', () => {
  it('one list: Default (recommended) first, then the models, all with sendable values', () => {
    expect(MODELS().map((m) => m.label)).toEqual([
      'Default',
      'Opus 5.5',
      'Fable 5.2',
      'Sonnet 5.5',
      'Haiku 5.5',
      'Fable 5.1',
      'Haiku 4.5',
      'Sonnet 5',
      'Opus 5',
      'Fable 5',
    ]);
    expect(MODELS()[0]).toEqual({ value: DEFAULT_MODEL, label: 'Default', note: 'recommended' });
    expect(new Set(MODELS().map((m) => m.value)).size).toBe(MODELS().length);
    for (const m of MODELS().slice(1)) expect(validModelValue(m.value)).toBe(true);
    expect(FAVORITE_MODELS).toEqual(['default']);
    expect(modelByValue('claude-fable-5-2')!.label).toBe('Fable 5.2');
    expect(modelByValue('nope')).toBeNull();
  });

  it('settings choices are the same list, Default as null', () => {
    expect(defaultModelChoices()[0]).toEqual({ value: null, label: 'Default (recommended)' });
    expect(defaultModelChoices().slice(1).map((c) => c.value)).toEqual(MODELS().slice(1).map((m) => m.value));
  });

  it('listedModel matches by id (ignoring [1m] / date suffixes) or by name, never Default', () => {
    expect(listedModel('claude-opus-5-5')!.label).toBe('Opus 5.5');
    expect(listedModel('claude-opus-5-5[1m]')!.label).toBe('Opus 5.5');
    expect(listedModel('claude-haiku-4-5-20251001')!.label).toBe('Haiku 4.5');
    expect(listedModel('claude-sonnet-5')!.label).toBe('Sonnet 5');
    expect(listedModel(null, 'Fable 5.1')!.value).toBe('claude-fable-5-1');
    expect(listedModel('gpt', 'Default')).toBeNull();
    expect(listedModel(null)).toBeNull();
  });

  it('chosenValue: Default when no choice, the listed choice, else the reported model', () => {
    const a = { id: 'a', name: 'a', status: 'idle', model: 'Opus 5.5', modelId: 'claude-opus-5-5' };
    expect(chosenValue(a)).toBe(DEFAULT_MODEL);
    expect(chosenValue({ ...a, modelChoice: null })).toBe(DEFAULT_MODEL);
    expect(chosenValue({ ...a, modelChoice: 'default' })).toBe(DEFAULT_MODEL);
    expect(chosenValue({ ...a, modelChoice: 'claude-haiku-4-5' })).toBe('claude-haiku-4-5');
    expect(chosenValue({ ...a, modelChoice: 'opus' })).toBe('claude-opus-5-5');
    expect(chosenValue({ id: 'a', name: 'a', status: 'idle', modelChoice: 'opus' })).toBeNull();
  });

  it('validModelValue allows aliases and claude- ids only', () => {
    expect(['opus', 'sonnet', 'haiku', 'fable', 'claude-opus-5-5'].every(validModelValue)).toBe(true);
    expect(['default', 'gpt-5', 'claude-x y', 'claude-', ''].some(validModelValue)).toBe(false);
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
      TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { writePane, setModelChoice: vi.fn(async () => {}) } }] });
      const sw = TestBed.inject(ModelSwitcher);
      const done = sw.choose({ id: 'a1', name: 'a', status: 'idle' }, { value: 'opus', label: 'Opus' });
      await vi.advanceTimersByTimeAsync(1000);
      expect(await done).toBe(true);
      expect(writePane.mock.calls.map((c) => c[1])).toEqual([STASH_MARK, STASH_MARK, ...slashCommandWrites('/model opus')]);
    } finally {
      vi.useRealTimers();
    }
  });

  it('picking the current model sends it but shows nothing pending', async () => {
    const writePane = vi.fn(async () => {});
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { writePane, setModelChoice: vi.fn(async () => {}) } }] });
    const sw = TestBed.inject(ModelSwitcher);
    const agent = { id: 'a1', name: 'a', status: 'idle', model: 'Opus 5.5', modelId: 'claude-opus-5-5' };
    await sw.choose(agent, modelByValue('claude-opus-5-5')!);
    expect(writePane).toHaveBeenCalledTimes(5);
    expect(sw.display(agent)).toEqual({ label: 'Opus 5.5', pending: false, isDefault: false });
  });

  it('stashes a half-typed draft around the command, so the draft is never submitted with it', () => {
    // Ctrl+E + marker (so Ctrl+S never pops an older stash), Ctrl+S, command, Enter, Backspace the restored marker.
    expect(slashCommandWrites('/model opus')).toEqual(['\x05x', '\x13', '/model opus', '\r', '\x7f']);
  });
});

describe('the Claude model list', () => {
  // What a current Claude Code offers: aliases for the newest of each family, ids for the rest.
  const live = [
    { value: 'default', name: 'Default (recommended)', description: 'Opus 5.6' },
    { value: 'opus', name: 'Opus 5.6', description: 'For complex work' },
    { value: 'claude-opus-5-5', name: 'Opus 5.5' },
    { value: 'fable', name: 'Fable 5.2' },
    { value: 'sonnet', name: 'Sonnet 5.6' },
    { value: 'claude-x;rm', name: 'Unsendable' },
  ];

  it('is Default plus what Claude Code offers, minus its own Default and anything unsendable', () => {
    setClaudeModels(live);
    expect(MODELS().map((m) => [m.value, m.label])).toEqual([
      ['default', 'Default'],
      ['opus', 'Opus 5.6'],
      ['claude-opus-5-5', 'Opus 5.5'],
      ['fable', 'Fable 5.2'],
      ['sonnet', 'Sonnet 5.6'],
    ]);
    expect(defaultModelChoices().map((c) => c.value)).toEqual([null, 'opus', 'claude-opus-5-5', 'fable', 'sonnet']);
  });

  it('an empty list falls back to the family aliases', () => {
    setClaudeModels([]);
    expect(MODELS()).toBe(FALLBACK_MODELS);
    expect(FALLBACK_MODELS.slice(1).every((m) => validModelValue(m.value))).toBe(true);
  });

  it('ticks an alias row for the model it resolves to: by name, else by family', () => {
    setClaudeModels(live);
    expect(listedModel('claude-opus-5-6', 'Opus 5.6')!.value).toBe('opus');
    expect(listedModel('claude-opus-5-5', 'Opus 5.5')!.value).toBe('claude-opus-5-5');
    expect(listedModel('claude-sonnet-5-6')!.value).toBe('sonnet');
    const a = { id: 'a', name: 'a', status: 'idle', model: 'Opus 5.6', modelId: 'claude-opus-5-6', modelChoice: 'opus' };
    expect(chosenValue(a)).toBe('opus');
    setClaudeModels([]);
    expect(listedModel('claude-fable-5-2', 'Fable 5.2')!.value).toBe('fable');
  });

  it('refresh loads the list, and keeps it when Claude Code cannot be asked', async () => {
    const claudeModels = vi.fn().mockResolvedValueOnce(live).mockRejectedValueOnce('not_logged_in');
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { claudeModels } }] });
    const models = TestBed.inject(ClaudeModels);
    setClaudeModels([]);
    await models.refresh();
    expect(MODELS()[1].label).toBe('Opus 5.6');
    await models.refresh();
    expect(MODELS()[1].label).toBe('Opus 5.6');
    expect(claudeModels).toHaveBeenCalledTimes(2);
  });
});
