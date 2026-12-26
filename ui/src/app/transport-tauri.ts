import { Channel, invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { EMPTY, Observable, of } from 'rxjs';
import { Attached, ConnState, PtyHandle, Transport } from './transport';

/** The desktop app's own runtime, through Tauri commands and events. */
export class TauriTransport implements Transport {
  readonly state$: Observable<ConnState> = of<ConnState>('connected');
  readonly resync$: Observable<void> = EMPTY;

  call<T>(method: string, args?: object): Promise<T> {
    return (args === undefined ? invoke<T>(method) : invoke<T>(method, args as Record<string, unknown>));
  }

  on<T>(event: string, cb: (data: T) => void): Promise<() => void> {
    return listen<T>(event, (e) => cb(e.payload));
  }

  async openPty(
    agentId: string,
    cols: number,
    rows: number,
    onBytes: (bytes: Uint8Array) => void,
  ): Promise<PtyHandle> {
    const channel = new Channel<ArrayBuffer | number[]>();
    channel.onmessage = (msg) => {
      onBytes(msg instanceof Uint8Array ? msg : new Uint8Array(msg));
    };
    // `gen`: detach passes it back.
    const { gen, native } = await invoke<Attached>('attach_pane', { agentId, cols, rows, native: true, onData: channel });
    return {
      gen,
      native,
      write: (data, binary) => invoke('write_pane', binary ? { agentId, data, binary } : { agentId, data }),
      resize: (c, r) => invoke('resize_pane', { agentId, cols: c, rows: r }),
      close: () => invoke('detach_pane', { agentId, gen }),
    };
  }
}
