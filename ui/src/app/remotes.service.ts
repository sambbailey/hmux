import { Injectable, InjectionToken, inject, signal } from '@angular/core';
import { invoke } from '@tauri-apps/api/core';
import { ConnState, Transport } from './transport';
import { RoutingTransport } from './transport-routing';
import { WsTransport } from './transport-ws';

export interface RemoteDto {
  id: string;
  name: string;
  sshHost: string;
  sshUser?: string;
  daemonPort: number;
}
export interface RemoteInput {
  name: string;
  sshHost: string;
  sshUser?: string;
  daemonPort: number;
}
/** What the chip shows: the link, or why there is none. */
export interface RemoteStatus {
  state: ConnState;
  /** A refused handshake or a missing token: retrying will not help. */
  error?: string;
}

interface Link extends Transport {
  connect(): void;
  close(): void;
  readonly failure: string | null;
}
/** Makes the WebSocket transport for a tunnel's local port (replaced in tests). */
export const REMOTE_LINK = new InjectionToken<(port: number, token: string) => Link>('remote link', {
  providedIn: 'root',
  factory: () => (port, token) => new WsTransport({ url: `ws://127.0.0.1:${port}`, token }),
});

/** The remotes this app knows, and a live link to each. */
@Injectable({ providedIn: 'root' })
export class RemotesService {
  private readonly router = inject(RoutingTransport);
  private readonly makeLink = inject(REMOTE_LINK);
  private readonly links = new Map<string, Link>();

  readonly remotes = signal<RemoteDto[]>([]);
  readonly status = signal<Record<string, RemoteStatus>>({});

  /** Load the list and bring every remote up. A failure shows on its chip only. */
  async init(): Promise<void> {
    try {
      this.remotes.set(await invoke<RemoteDto[]>('remotes_list'));
    } catch {
      return;
    }
    await Promise.all(this.remotes().map((r) => this.connect(r.id)));
  }

  async add(input: RemoteInput, token: string): Promise<RemoteDto> {
    const r = await invoke<RemoteDto>('remote_add', { input, token });
    this.remotes.update((l) => [...l, r]);
    void this.connect(r.id);
    return r;
  }

  async update(id: string, input: RemoteInput, token?: string): Promise<RemoteDto> {
    const r = await invoke<RemoteDto>('remote_update', { id, input, token: token ?? null });
    this.drop(id);
    this.remotes.update((l) => l.map((x) => (x.id === id ? r : x)));
    void this.connect(id);
    return r;
  }

  async remove(id: string): Promise<void> {
    await invoke('remote_remove', { id });
    this.drop(id);
    this.remotes.update((l) => l.filter((x) => x.id !== id));
    this.status.update(({ [id]: _gone, ...rest }) => rest);
    this.router.notifyResync();
  }

  private drop(id: string): void {
    this.links.get(id)?.close();
    this.links.delete(id);
    this.router.removeRemote(id);
  }

  private set(id: string, s: RemoteStatus): void {
    this.status.update((m) => ({ ...m, [id]: s }));
  }

  /** Open the tunnel, then the socket; the chip follows the socket. */
  async connect(id: string): Promise<void> {
    this.drop(id);
    this.set(id, { state: 'reconnecting' });
    let conn: { port: number; token: string };
    try {
      conn = await invoke<{ port: number; token: string }>('remote_connect', { id });
    } catch (e) {
      this.set(id, { state: 'offline', error: String(e) });
      return;
    }
    const link = this.makeLink(conn.port, conn.token);
    this.links.set(id, link);
    this.router.addRemote(id, link);
    let seenUp = false;
    link.state$.subscribe((state) => {
      if (this.links.get(id) !== link) return;
      this.set(id, link.failure ? { state, error: link.failure } : { state });
      if (state === 'connected' && !seenUp) {
        seenUp = true;
        this.router.notifyResync();
      }
    });
    link.connect();
  }

  /**
   * Test a remote: resolves with an error text, or null when it works.
   * `onTunnel` runs once the SSH tunnel is up, before the daemon is asked.
   */
  async test(id: string, onTunnel?: () => void): Promise<string | null> {
    await this.connect(id);
    const link = this.links.get(id);
    if (!link) return this.status()[id]?.error ?? 'could not connect';
    onTunnel?.();
    try {
      await link.call('get_state');
      return null;
    } catch (e) {
      return String(e);
    }
  }
}
