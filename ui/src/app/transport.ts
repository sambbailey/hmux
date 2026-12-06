import { Observable } from 'rxjs';

/** Link state to wherever the commands run. A local app is always `connected`. */
export type ConnState = 'connected' | 'reconnecting' | 'offline';

/** An attached terminal. `gen` is the attach generation (stale ones are ignored). */
export interface PtyHandle {
  gen: number;
  write(data: string): Promise<void>;
  resize(cols: number, rows: number): Promise<void>;
  close(): Promise<void>;
}

/**
 * How `HmuxApi` reaches a runtime: the desktop app's own (Tauri) or a daemon
 * on a remote (WebSocket). Method names and camelCase args are the same.
 */
export interface Transport {
  /** Rejects with the command's error message. */
  call<T>(method: string, args?: object): Promise<T>;
  on<T>(event: string, cb: (data: T) => void): Promise<() => void>;
  openPty(
    agentId: string,
    cols: number,
    rows: number,
    onBytes: (bytes: Uint8Array) => void,
  ): Promise<PtyHandle>;
  readonly state$: Observable<ConnState>;
  /** Fires after every reconnect: events may have been missed, so refetch. */
  readonly resync$: Observable<void>;
}
