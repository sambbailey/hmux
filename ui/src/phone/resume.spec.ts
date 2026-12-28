import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ANSWER_MS, resume } from './resume';

describe('resume', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('renews only the links that do not answer', async () => {
    const renew = vi.fn().mockResolvedValue(undefined);
    const ask = (id: string) =>
      id === 'lives' ? Promise.resolve() : id === 'refused' ? Promise.reject('not connected') : new Promise(() => {});
    const done = resume({ ids: () => ['lives', 'silent', 'refused'], ask, renew });
    await vi.advanceTimersByTimeAsync(ANSWER_MS);
    await done;
    expect(renew.mock.calls.map((c) => c[0]).sort()).toEqual(['refused', 'silent']);
  });
});
