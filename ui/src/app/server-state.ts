import { InjectionToken } from '@angular/core';
import { asyncScheduler, combineLatest, defer, merge, Observable, of, SchedulerLike, timer } from 'rxjs';
import { distinctUntilChanged, map, switchMap } from 'rxjs/operators';
import { ConnState } from './transport';
import { LocalTransport, StartError } from './transport-server';

export type Phase = 'quiet' | 'starting' | 'slow' | 'reconnecting' | 'error' | 'ok';

/** How long a link may be down before the screen says so, and then gives up. */
const SAY_MS = 1000;
const SLOW_MS = 5000;
const GIVE_UP_MS = 15_000;

/**
 * What to say about the server: nothing for the first second, then "Starting"
 * (or, once it was connected, "Reconnecting"), and the error card after 15 s.
 * A reason that waiting cannot fix shows the card at once.
 */
export function serverPhase(
  state$: Observable<ConnState>,
  startError$: Observable<StartError | null>,
  clock: SchedulerLike = asyncScheduler,
): Observable<Phase> {
  const link$ = defer(() => {
    let was = false;
    const at = (ms: number, p: Phase) => timer(ms, clock).pipe(map(() => p));
    return state$.pipe(
      map((s) => s === 'connected'),
      distinctUntilChanged(),
      switchMap((up) => {
        if (up) {
          was = true;
          return of<Phase>('ok');
        }
        const later = was ? [at(SAY_MS, 'reconnecting')] : [at(SAY_MS, 'starting'), at(SLOW_MS, 'slow')];
        return merge(of<Phase>('quiet'), ...later, at(GIVE_UP_MS, 'error'));
      }),
    );
  });
  return combineLatest([link$, startError$]).pipe(
    map(([phase, e]): Phase => (phase !== 'ok' && e && e.code !== 'none' ? 'error' : phase)),
    distinctUntilChanged(),
  );
}

/** What the window needs to know about, and ask of, a runtime that is a server. */
export interface ServerStatus {
  readonly phase$: Observable<Phase>;
  readonly error$: Observable<StartError | null>;
  /** A client whose link is down: what cannot load now loads when it is back. */
  readonly away: boolean;
  retry(): void;
  /** The error card is up: what was held for the server is not sent. */
  giveUp(): void;
  openLoginItems(): void;
  showLog(): void;
  quit(): void;
}

export const SERVER_STATUS = new InjectionToken<ServerStatus | null>('server status');

export function serverStatus(local: LocalTransport): ServerStatus {
  return {
    phase$: serverPhase(local.state$, local.startError$),
    error$: local.startError$,
    get away() {
      return local.away;
    },
    retry: () => local.retry(),
    giveUp: () => local.giveUp(),
    openLoginItems: () => void local.call('open_login_items').catch(() => {}),
    showLog: () => void local.call('show_server_log').catch(() => {}),
    quit: () => void local.call('quit_app').catch(() => {}),
  };
}
