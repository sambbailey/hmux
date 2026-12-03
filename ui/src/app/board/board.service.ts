import { Injectable, inject, signal } from '@angular/core';
import { BoardDto, HmuxApi, TicketState } from '../api.service';

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * The open workspace's ticket board. `open` loads it and keeps it fresh: the
 * backend's `board-changed` for this workspace triggers a refetch. Actions
 * reject with the backend's message (the board shows it as a toast); the
 * board itself only changes when the backend says so, so a refused move
 * leaves the card where it was.
 */
@Injectable({ providedIn: 'root' })
export class BoardService {
  private readonly api = inject(HmuxApi);
  /**
   * The board overlay is showing. Pane-level handlers (file drops) stand
   * down while it is, so one drop never reaches two places.
   */
  readonly visible = signal(false);
  readonly board = signal<BoardDto | null>(null);
  /** The board's `max_check_retries`, for the retries badge; null until known. */
  readonly maxRetries = signal<number | null>(null);
  private ws: string | null = null;
  private seq = 0;
  private unlisten: Promise<() => void> | null = null;

  async open(workspaceId: string, onError?: (message: string) => void): Promise<void> {
    if (workspaceId !== this.ws) {
      this.board.set(null);
      this.maxRetries.set(null);
    }
    this.ws = workspaceId;
    this.unlisten ??= this.api.onBoardChanged((e) => {
      if (e.workspaceId === this.ws) this.refetch().catch((err) => onError?.(errText(err)));
    });
    void this.loadConfig(workspaceId);
    await this.refetch();
  }

  close(): void {
    this.ws = null;
    this.seq++;
    void this.unlisten?.then((f) => f());
    this.unlisten = null;
  }

  async refetch(): Promise<void> {
    const ws = this.ws;
    if (!ws) return;
    const seq = ++this.seq;
    try {
      const b = await this.api.boardState(ws);
      if (seq === this.seq && ws === this.ws) this.board.set(b);
    } catch (e) {
      throw new Error(errText(e));
    }
  }

  private async loadConfig(ws: string): Promise<void> {
    try {
      const c = await this.api.boardConfigGet(ws);
      const n = c.effective['max_check_retries'];
      if (ws === this.ws && typeof n === 'number') this.maxRetries.set(n);
    } catch {
      /* the badge just omits the max */
    }
  }

  private id(): string {
    if (!this.ws) throw new Error('no board open');
    return this.ws;
  }
  private async act(f: () => Promise<unknown>): Promise<void> {
    try {
      await f();
    } catch (e) {
      throw new Error(errText(e));
    }
  }

  create(title: string, description: string, acceptance: string): Promise<void> {
    return this.act(() => this.api.ticketCreate(this.id(), title.trim(), description, acceptance));
  }
  gitInit(): Promise<void> {
    return this.act(() => this.api.boardGitInit(this.id()));
  }
  reorder(ids: number[]): Promise<void> {
    return this.act(() => this.api.ticketReorder(this.id(), ids));
  }
  move(id: number, to: TicketState): Promise<void> {
    return this.act(() => this.api.ticketMove(this.id(), id, to));
  }
  start(id: number): Promise<void> {
    return this.act(() => this.api.ticketStart(this.id(), id));
  }
  answer(id: number, text: string): Promise<void> {
    return this.act(() => this.api.ticketAnswer(this.id(), id, text));
  }
  sendBack(id: number, notes: string): Promise<void> {
    return this.act(() => this.api.ticketSendBack(this.id(), id, notes));
  }
  approve(id: number): Promise<void> {
    return this.act(() => this.api.ticketApprove(this.id(), id));
  }
  reset(id: number): Promise<void> {
    return this.act(() => this.api.ticketReset(this.id(), id));
  }
  remove(id: number): Promise<void> {
    return this.act(() => this.api.ticketDelete(this.id(), id));
  }
}
