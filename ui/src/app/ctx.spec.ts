import { AgentDto } from './api.service';
import { ctxLevel, showsCtx } from './ctx';

const agent = (over: Partial<AgentDto> = {}): AgentDto => ({ id: 'a1', name: 'a', status: 'idle', contextPct: 6, ...over });

describe('ctx helpers', () => {
  it('levels_at_the_boundaries', () => {
    expect([0, 69, 69.9].map(ctxLevel)).toEqual(['ok', 'ok', 'ok']);
    expect([70, 89, 89.9].map(ctxLevel)).toEqual(['warn', 'warn', 'warn']);
    expect([90, 99, 100].map(ctxLevel)).toEqual(['danger', 'danger', 'danger']);
  });

  it('shows_ctx_only_for_claude_tabs_with_a_number', () => {
    expect(showsCtx(agent())).toBe(true);
    expect(showsCtx(agent({ contextPct: 0 }))).toBe(true);
    expect(showsCtx(agent({ contextPct: null }))).toBe(false);
    expect(showsCtx(agent({ contextPct: undefined }))).toBe(false);
    expect(showsCtx(agent({ contextPct: NaN }))).toBe(false);
    expect(showsCtx(agent({ kind: 'shell', contextPct: 50 }))).toBe(false);
    expect(showsCtx(agent({ kind: 'shell', claudeActive: true, contextPct: 50 }))).toBe(true);
  });
});
