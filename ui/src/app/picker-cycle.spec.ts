import { nextChoice } from './picker-cycle';

const c = (...vs: string[]) => vs.map((value) => ({ value, name: value }));
const ALL_MODES = c('default', 'acceptEdits', 'plan', 'auto', 'bypassPermissions');

describe('nextChoice', () => {
  it('mode: plan wraps back to default', () => {
    expect(nextChoice('mode', ALL_MODES, 'plan')).toBe('default');
  });

  it('mode: steps default -> acceptEdits -> plan', () => {
    expect(nextChoice('mode', ALL_MODES, 'default')).toBe('acceptEdits');
    expect(nextChoice('mode', ALL_MODES, 'acceptEdits')).toBe('plan');
  });

  it('mode: from bypass (outside the cycle) goes to default, never to auto or bypass', () => {
    expect(nextChoice('mode', ALL_MODES, 'bypassPermissions')).toBe('default');
    expect(nextChoice('mode', ALL_MODES, 'auto')).toBe('default');
  });

  it('mode: skips cycle modes that are not offered', () => {
    expect(nextChoice('mode', c('default', 'plan', 'bypassPermissions'), 'default')).toBe('plan');
  });

  it('mode: nothing to move to when the only offered cycle mode is current', () => {
    expect(nextChoice('mode', c('default', 'bypassPermissions'), 'default')).toBeNull();
  });

  it('mode: a Codex tab with other mode ids does nothing', () => {
    expect(nextChoice('mode', c('agent', 'read-only'), 'agent')).toBeNull();
  });

  it('effort: steps up in offered order and wraps to the lowest', () => {
    expect(nextChoice('thought_level', c('low', 'medium', 'high'), 'medium')).toBe('high');
    expect(nextChoice('thought_level', c('low', 'medium', 'high'), 'high')).toBe('low');
  });

  it('effort: an unknown current starts at the first offered', () => {
    expect(nextChoice('thought_level', c('low', 'medium'), 'x')).toBe('low');
  });

  it('nothing offered: null', () => {
    expect(nextChoice('model', [], 'x')).toBeNull();
  });
});
