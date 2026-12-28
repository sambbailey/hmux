import { BehaviorSubject } from 'rxjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Phase, serverPhase } from './server-state';
import { ConnState } from './transport';
import { StartError } from './transport-server';

const error = (code: StartError['code']): StartError => ({ code, message: 'x', app: '1', server: null, port: 1, program: null, log: [] });

function watch(start: ConnState = 'reconnecting') {
  const state$ = new BehaviorSubject<ConnState>(start);
  const error$ = new BehaviorSubject<StartError | null>(null);
  const seen: Phase[] = [];
  serverPhase(state$, error$).subscribe((p) => seen.push(p));
  return { state$, error$, now: () => seen.at(-1), seen };
}

describe('serverPhase', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('first start: quiet, starting at 1 s, slow at 5 s, error at 15 s', () => {
    const w = watch();
    expect(w.now()).toBe('quiet');
    vi.advanceTimersByTime(999);
    expect(w.now()).toBe('quiet');
    vi.advanceTimersByTime(1);
    expect(w.now()).toBe('starting');
    vi.advanceTimersByTime(4000);
    expect(w.now()).toBe('slow');
    vi.advanceTimersByTime(9999);
    expect(w.now()).toBe('slow');
    vi.advanceTimersByTime(1);
    expect(w.now()).toBe('error');
    w.state$.next('connected');
    expect(w.now()).toBe('ok');
  });

  it('link lost later: quiet, reconnecting at 1 s, error at 15 s, whatever the retries say', () => {
    const w = watch('connected');
    w.state$.next('reconnecting');
    expect(w.now()).toBe('quiet');
    vi.advanceTimersByTime(1000);
    expect(w.now()).toBe('reconnecting');
    vi.advanceTimersByTime(7000);
    w.state$.next('offline');
    w.state$.next('reconnecting');
    expect(w.now()).toBe('reconnecting');
    vi.advanceTimersByTime(7000);
    expect(w.now()).toBe('error');
  });

  it('a 0.9 s restart shows nothing', () => {
    const w = watch('connected');
    w.state$.next('reconnecting');
    vi.advanceTimersByTime(900);
    w.state$.next('connected');
    vi.advanceTimersByTime(60_000);
    expect(w.seen).toEqual(['ok', 'quiet', 'ok']);
  });

  it.each(['off', 'newer', 'older', 'port'] as const)('%s shows the card at once', (code) => {
    const w = watch('offline');
    w.error$.next(error(code));
    expect(w.now()).toBe('error');
  });

  it('a reason that comes while reconnecting shows the card at once, none does not', () => {
    const w = watch('connected');
    w.state$.next('reconnecting');
    vi.advanceTimersByTime(2000);
    w.error$.next(error('none'));
    expect(w.now()).toBe('reconnecting');
    w.error$.next(error('off'));
    expect(w.now()).toBe('error');
  });

  it('none waits its 15 s', () => {
    const w = watch('offline');
    w.error$.next(error('none'));
    expect(w.now()).toBe('quiet');
  });
});
