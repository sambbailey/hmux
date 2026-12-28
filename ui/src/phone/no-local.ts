import { NEVER, Observable, of } from 'rxjs';
import { ConnState, PtyHandle, SimHandle, Transport } from '../app/transport';

/** "This machine" on a phone: nothing runs here. */
export class NoLocal implements Transport {
  readonly state$: Observable<ConnState> = of('connected');
  readonly resync$: Observable<void> = NEVER;

  call<T>(): Promise<T> {
    return Promise.reject('not on the phone');
  }
  async on(): Promise<() => void> {
    return () => {};
  }
  openPty(): Promise<PtyHandle> {
    return Promise.reject('not on the phone');
  }
  openSim(): SimHandle {
    return { input: () => {}, size: () => {}, close: () => {} };
  }
}
