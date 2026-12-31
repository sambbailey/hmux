import { Injectable, Signal, inject, signal, untracked } from '@angular/core';
import { AgentDto, HmuxApi, ServerDto, ServerInput } from '../api.service';

/**
 * The owner's saved SSH servers with the connection hmux keeps to each, and
 * the hosts of the ssh config that could be saved. Fetched on first use and
 * again on every `servers-changed`.
 */
@Injectable({ providedIn: 'root' })
export class ServersService {
  private readonly api = inject(HmuxApi);
  private readonly list = signal<ServerDto[]>([]);
  private readonly hosts = signal<string[]>([]);
  readonly servers: Signal<ServerDto[]> = this.list.asReadonly();
  readonly available: Signal<string[]> = this.hosts.asReadonly();
  private started = false;
  /** Counts fetches: only the newest answer is kept. */
  private seq = 0;

  init(): void {
    if (this.started) return;
    this.started = true;
    try {
      this.api.onServersChanged(() => void this.refresh()).catch(() => {});
    } catch {
      // No servers backend (tests with a partial API): nothing to show.
      return;
    }
    void this.refresh();
  }

  /** Fetch again. A failure keeps the list there was. */
  async refresh(): Promise<void> {
    const seq = ++this.seq;
    try {
      const dto = await this.api.servers();
      if (seq !== this.seq) return;
      this.list.set(dto.servers);
      this.hosts.set(dto.available);
    } catch {
      // As it was.
    }
  }

  byId(id: string): ServerDto | undefined {
    untracked(() => this.init());
    return this.list().find((s) => s.id === id);
  }

  /** These reject with the backend's message. */
  open(workspaceId: string, id: string): Promise<AgentDto> {
    return this.api.serversOpen(workspaceId, id);
  }

  tryAgain(id: string): Promise<void> {
    return this.api.serversTryAgain(id);
  }

  /** The new server's id. */
  async add(input: ServerInput): Promise<string> {
    const { id } = await this.api.serversAdd(input);
    await this.refresh();
    return id;
  }

  async edit(id: string, input: ServerInput): Promise<void> {
    await this.api.serversEdit(id, input);
    await this.refresh();
  }

  async remove(id: string): Promise<void> {
    await this.api.serversRemove(id);
    await this.refresh();
  }
}
