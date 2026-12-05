import { formatDuration, formatElapsed, nextWorkAnchor } from './elapsed';

describe('formatElapsed', () => {
  it('formats m:ss under an hour and h:mm:ss beyond', () => {
    expect(formatElapsed(0)).toBe('0:00');
    expect(formatElapsed(9_999)).toBe('0:09');
    expect(formatElapsed(252_000)).toBe('4:12');
    expect(formatElapsed(3_600_000 + 65_000)).toBe('1:01:05');
  });
  it('clamps clock skew to zero', () => {
    expect(formatElapsed(-5000)).toBe('0:00');
  });
});

describe('formatDuration', () => {
  it('formats seconds, minutes and hours', () => {
    expect(formatDuration(45_000)).toBe('45s');
    expect(formatDuration(12 * 60_000)).toBe('12m');
    expect(formatDuration(72 * 60_000)).toBe('1h 12m');
  });
});

describe('nextWorkAnchor', () => {
  it('starts the clock when the agent starts running', () => {
    expect(nextWorkAnchor(undefined, 'running', 1000, 0)).toBe(1000);
  });
  it('keeps the clock while running, even if the status time moves', () => {
    expect(nextWorkAnchor(1000, 'running', 5000, 0)).toBe(1000);
  });
  it('keeps the clock after the turn ends while a background task runs', () => {
    expect(nextWorkAnchor(1000, 'done', 9000, 1)).toBe(1000);
    expect(nextWorkAnchor(1000, 'needs_you', 9000, 2)).toBe(1000);
  });
  it('does not start a clock for an idle agent with a background task', () => {
    expect(nextWorkAnchor(undefined, 'done', 9000, 1)).toBeUndefined();
  });
  it('stops the clock once the agent is idle with nothing running', () => {
    expect(nextWorkAnchor(1000, 'done', 9000, 0)).toBeUndefined();
  });
  it('has no clock when the status time is unknown', () => {
    expect(nextWorkAnchor(undefined, 'running', null, 0)).toBeUndefined();
  });
});
