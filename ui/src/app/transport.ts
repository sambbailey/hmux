import { Observable } from 'rxjs';
import { SimEvent, SimMsg } from './sim/sim-wire';

/** Link state to wherever the commands run. A local app is always `connected`. */
export type ConnState = 'connected' | 'reconnecting' | 'offline';

/** A new attach. `gen` is its generation (stale ones are ignored). `native`: the
 *  stream is the program's own output and the terminal keeps the history; else
 *  tmux draws the screen and keeps it. */
export interface Attached {
  gen: number;
  native: boolean;
}

/** An attached terminal. */
export interface PtyHandle extends Attached {
  /** `binary`: `data` is raw bytes, one per character. */
  write(data: string, binary?: boolean): Promise<void>;
  resize(cols: number, rows: number): Promise<void>;
  close(): Promise<void>;
}

/** A simulator on screen. Nothing here answers: what goes wrong comes as an error message. */
export interface SimHandle {
  /** Lost while there is no link: a tap must not arrive later. */
  input(e: SimEvent): void;
  size(maxHeight: number): void;
  close(): void;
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
    /** False once the caller has gone: an open still held back is then dropped. */
    wanted?: () => boolean,
  ): Promise<PtyHandle>;
  /** The pictures of this Mac's simulator `udid`, at most `maxHeight` high. After a
   *  `reconnecting` error they come again by themselves; any other error ends them. */
  openSim(udid: string, maxHeight: number, onMsg: (m: SimMsg) => void): SimHandle;
  readonly state$: Observable<ConnState>;
  /** Fires after every reconnect: events may have been missed, so refetch. */
  readonly resync$: Observable<void>;
}
