import { FALLBACK_MODELS, setClaudeModels } from './model';
import { DEFAULT_SETTINGS, plannedStart, uiTextScale, validateSettings } from './settings';

describe('validateSettings', () => {
  it('context window: Auto (absent or null) or 200k / 400k / 1M', () => {
    for (const w of [undefined, null, 200_000, 400_000, 1_000_000]) {
      expect(validateSettings({ ...DEFAULT_SETTINGS, contextWindow: w })).toBeNull();
    }
    expect(validateSettings({ ...DEFAULT_SETTINGS, contextWindow: 300_000 })).toBe('Context window must be Auto, 200k, 400k or 1M.');
  });

  const ok = DEFAULT_SETTINGS;

  it('accepts the defaults and the edges of the ranges', () => {
    expect(validateSettings(ok)).toBeNull();
    expect(validateSettings({ ...ok, fontSize: 10 })).toBeNull();
    expect(validateSettings({ ...ok, fontSize: 20 })).toBeNull();
    expect(validateSettings({ ...ok, claudeArgs: 'x'.repeat(500) })).toBeNull();
  });

  it('rejects font sizes outside 10–20 or not whole', () => {
    expect(validateSettings({ ...ok, fontSize: 9 })).toMatch(/font size/i);
    expect(validateSettings({ ...ok, fontSize: 21 })).toMatch(/font size/i);
    expect(validateSettings({ ...ok, fontSize: 12.5 })).toMatch(/font size/i);
    expect(validateSettings({ ...ok, fontSize: NaN })).toMatch(/font size/i);
  });

  it('usage poll interval: 1, 2 or 5 minutes only', () => {
    expect(DEFAULT_SETTINGS.usageMeter).toBe(true);
    expect(DEFAULT_SETTINGS.usageBackground).toBe(true);
    expect(DEFAULT_SETTINGS.usagePollMins).toBe(1);
    for (const m of [1, 2, 5]) expect(validateSettings({ ...ok, usagePollMins: m })).toBeNull();
    for (const m of [0, 3, 10, 1.5, NaN]) expect(validateSettings({ ...ok, usagePollMins: m })).toMatch(/usage/i);
  });

  it('auto-compact defaults on at 90 and the threshold must be a whole 50-95', () => {
    expect(DEFAULT_SETTINGS.autoCompact).toBe(true);
    expect(DEFAULT_SETTINGS.autoCompactThreshold).toBe(90);
    for (const t of [50, 75, 95]) expect(validateSettings({ ...ok, autoCompactThreshold: t })).toBeNull();
    for (const t of [49, 96, 72.5, NaN]) expect(validateSettings({ ...ok, autoCompactThreshold: t })).toMatch(/compact/i);
  });

  it('rejects long flags and newlines', () => {
    expect(validateSettings({ ...ok, claudeArgs: 'x'.repeat(501) })).toMatch(/500/);
    expect(validateSettings({ ...ok, claudeArgs: 'a\nb' })).toMatch(/newline/i);
    expect(validateSettings({ ...ok, claudeArgs: 'a\rb' })).toMatch(/newline/i);
  });

  it('default model: a listed alias or claude- id, never "default" or junk', () => {
    expect(validateSettings({ ...ok, defaultModel: 'claude-fable-5-2' })).toBeNull();
    expect(validateSettings({ ...ok, defaultModel: 'opus' })).toBeNull();
    expect(validateSettings({ ...ok, defaultModel: null })).toBeNull();
    expect(validateSettings({ ...ok, defaultModel: 'default' })).toMatch(/model/i);
    expect(validateSettings({ ...ok, defaultModel: 'gpt-5' })).toMatch(/model/i);
    expect(validateSettings({ ...ok, defaultModel: 'claude-x; rm' })).toMatch(/model/i);
  });

  it('grok_mode_and_model_validate', () => {
    for (const m of ['manual', 'auto', 'always-approve']) expect(validateSettings({ ...ok, grokMode: m })).toBeNull();
    expect(validateSettings({ ...ok, grokMode: 'agent' })).toMatch(/grok build mode/i);
  });
  it('codex_mode_and_model_validate', () => {
    expect(DEFAULT_SETTINGS.codexMode).toBe('agent');
    for (const m of ['read-only', 'workspace-write', 'agent', 'agent-full-access']) expect(validateSettings({ ...ok, codexMode: m })).toBeNull();
    expect(validateSettings({ ...ok, codexMode: 'plan' })).toMatch(/codex mode/i);
    expect(validateSettings({ ...ok, codexModel: 'a b' })).toMatch(/codex model/i);
  });

  it('cursor_mode_and_model_validate', () => {
    expect(DEFAULT_SETTINGS.cursorMode).toBe('agent');
    expect(DEFAULT_SETTINGS.cursorModel ?? null).toBeNull();
    for (const m of ['agent', 'plan', 'ask']) expect(validateSettings({ ...ok, cursorMode: m })).toBeNull();
    expect(validateSettings({ ...ok, cursorMode: 'yolo' })).toMatch(/cursor mode/i);
    expect(validateSettings({ ...ok, cursorModel: 'gpt-5[reasoning=high]' })).toBeNull();
    expect(validateSettings({ ...ok, cursorModel: null })).toBeNull();
    for (const bad of ['a b', 'a\nb', 'x'.repeat(101), '']) expect(validateSettings({ ...ok, cursorModel: bad })).toMatch(/cursor model/i);
  });
});

describe('plannedStart', () => {
  it('names what a new Claude tab will start with', () => {
    expect(plannedStart(DEFAULT_SETTINGS)).toEqual({ model: 'Default', effort: 'Default', mode: 'Manual' });
    expect(plannedStart(null)).toEqual({ model: 'Default', effort: 'Default', mode: 'Manual' });
    expect(plannedStart({ ...DEFAULT_SETTINGS, defaultModel: 'claude-sonnet-5-5', claudeEffort: 'xhigh', claudeMode: 'plan' })).toEqual({
      model: 'Sonnet 5.5',
      effort: 'Extra high',
      mode: 'Plan',
    });
  });

  it('shows an alias or unlisted id as typed, family names capitalised', () => {
    expect(plannedStart({ ...DEFAULT_SETTINGS, defaultModel: 'sonnet' }).model).toBe('Sonnet');
    expect(plannedStart({ ...DEFAULT_SETTINGS, defaultModel: 'claude-future-9' }).model).toBe('claude-future-9');
  });

  const started = (defaultModel: string) => plannedStart({ ...DEFAULT_SETTINGS, defaultModel }).model;

  it('names a full id that Claude Code lists under its alias', () => {
    setClaudeModels([{ value: 'haiku', name: 'Haiku 5.5' }]);
    expect(started('claude-haiku-5-5')).toBe('Haiku 5.5');
    expect(started('claude-future-9')).toBe('claude-future-9');
  });

  it('names the family when only the fallback list is known', () => {
    setClaudeModels([]);
    expect(FALLBACK_MODELS.map((m) => m.value)).not.toContain('claude-haiku-5-5');
    expect(started('claude-haiku-5-5')).toBe('Haiku');
  });

  it('prefers a listed full id to the alias', () => {
    setClaudeModels([
      { value: 'opus', name: 'Opus 5.6' },
      { value: 'claude-opus-5-5', name: 'Opus 5.5' },
    ]);
    expect(started('claude-opus-5-5')).toBe('Opus 5.5');
  });

  it('an unknown effort or mode falls back to the defaults', () => {
    expect(plannedStart({ ...DEFAULT_SETTINGS, claudeEffort: 'turbo', claudeMode: 'yolo' })).toMatchObject({ effort: 'Default', mode: 'Manual' });
  });
});

describe('uiTextScale', () => {
  it('renders the default 13pt UI text slightly larger than the authored px sizes', () => {
    expect(uiTextScale(DEFAULT_SETTINGS.fontSize)).toBeGreaterThan(1);
    expect(uiTextScale(DEFAULT_SETTINGS.fontSize)).toBeLessThan(1.15);
  });

  it('scales linearly with the font size', () => {
    expect(uiTextScale(12)).toBe(1);
    expect(uiTextScale(18)).toBeCloseTo(1.5, 6);
  });
});
