import { formatDuration, formatElapsed } from './elapsed';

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
