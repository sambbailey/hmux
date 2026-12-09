import { Injectable, inject, signal } from '@angular/core';
import { BoardDto, HmuxApi, TicketState } from '../api.service';

/** A ticket being written; kept per workspace so closing the board loses nothing. */
export interface BoardDraft {
  open: boolean;
  expanded: boolean;
  title: string;
  description: string;
  acceptance: string;
  /** Image paths to attach (at most `MAX_SCREENSHOTS`). */
  screenshots: string[];
  /** Create an epic (split into sub-tasks, run by a lead) rather than a plain ticket. */
  epic: boolean;
  /** ⌘K New ticket: start as a planning chat, or write the ticket by hand. The last choice sticks. */
  mode: 'plan' | 'manual';
  /** The Backlog ticket whose planning chat ⌘K New ticket reopens (null when none is open). */
  planTicket: number | null;
}

/** Most screenshots one ticket may carry (the backend enforces it too). */
export const MAX_SCREENSHOTS = 5;

/** An image the backend accepts as a ticket screenshot. */
export function isScreenshot(path: string): boolean {
  return /\.(png|jpe?g|gif|webp)$/i.test(path);
}

const EMPTY_DRAFT: BoardDraft = { open: false, expanded: false, title: '', description: '', acceptance: '', screenshots: [], epic: false, mode: 'plan', planTicket: null };
const DRAFT_KEY = 'hmux.boardDraft.';
const SAVE_DELAY_MS = 300;
const SHOW_SUBTASKS_KEY = 'hmux.board.showSubtasks';

function loadDraft(ws: string): BoardDraft {
  try {
    const raw = localStorage.getItem(DRAFT_KEY + ws);
    if (!raw) return EMPTY_DRAFT;
    const d = JSON.parse(raw) as Partial<BoardDraft>;
    const str = (v: unknown) => (typeof v === 'string' ? v : '');
    const shots = Array.isArray(d.screenshots) ? d.screenshots.filter((p): p is string => typeof p === 'string').slice(0, MAX_SCREENSHOTS) : [];
    return {
      open: d.open === true, expanded: d.expanded === true, title: str(d.title), description: str(d.description), acceptance: str(d.acceptance),
      screenshots: shots, epic: d.epic === true,
      mode: d.mode === 'manual' ? 'manual' : 'plan', planTicket: typeof d.planTicket === 'number' ? d.planTicket : null,
    };
  } catch {
    return EMPTY_DRAFT;
  }
}

function readShowSubtasks(): boolean {
  try {
    return localStorage.getItem(SHOW_SUBTASKS_KEY) === '1';
  } catch {
    return false;
  }
}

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
  /** The workspace `board` was fetched for (null while none is loaded). */
  readonly loadedFor = signal<string | null>(null);
  /** The first load of the open board is in flight (a new board can take seconds to initialise). */
  readonly loading = signal(false);
  /** The board's `max_check_retries`, for the retries badge; null until known. */
  readonly maxRetries = signal<number | null>(null);
  /** The board has no check command (false until the config is read). */
  readonly noCheckCommand = signal(false);
  /** Board view pref: sub-tasks get their own cards in the columns (otherwise they live under their epic). */
  readonly showSubtasks = signal(readShowSubtasks());
  private readonly drafts = signal<Record<string, BoardDraft>>({});
  /** A New ticket create (or plan) is in flight; the board and the ⌘K capture share it. */
  readonly draftBusy = signal(false);
  /** Why the last New ticket create failed. */
  readonly draftError = signal('');
  /** The ticket just made by New ticket → Plan with AI: its quick look opens with the chat. */
  readonly planFor = signal<number | null>(null);
  private readonly drawers = signal<Record<string, number>>({});
  private readonly saveTimers = new Map<string, ReturnType<typeof setTimeout>>();
  private ws: string | null = null;
  private seq = 0;
  private unlisten: Promise<() => void> | null = null;

  setShowSubtasks(on: boolean): void {
    this.showSubtasks.set(on);
    try {
      localStorage.setItem(SHOW_SUBTASKS_KEY, on ? '1' : '0');
    } catch {
      /* storage unavailable: the pref just won't survive a reload */
    }
  }

  /** The workspace's draft (restored from storage after a reload). */
  draft(ws: string): BoardDraft {
    return this.drafts()[ws] ?? loadDraft(ws);
  }

  patchDraft(ws: string, patch: Partial<BoardDraft>): void {
    const next = { ...this.draft(ws), ...patch };
    this.drafts.update((m) => ({ ...m, [ws]: next }));
    clearTimeout(this.saveTimers.get(ws));
    this.saveTimers.set(ws, setTimeout(() => this.persistDraft(ws), SAVE_DELAY_MS));
  }

  /** New ticket: open the draft modal, keeping anything typed before. */
  openDraft(ws: string): void {
    this.patchDraft(ws, { open: true, expanded: true });
  }

  /** Cancel or finish: the draft and its error are dropped. */
  discardDraft(ws: string): void {
    this.draftError.set('');
    this.clearDraft(ws);
  }

  /** Create the workspace's draft as a ticket (parked as a draft ticket when asked). False when it failed or has no title. */
  async submitDraft(ws: string, parked = false): Promise<boolean> {
    const d = this.draft(ws);
    if (!d.title.trim() || this.draftBusy()) return false;
    this.draftBusy.set(true);
    this.draftError.set('');
    try {
      await this.api.ticketCreate(ws, d.title.trim(), d.description, d.acceptance, d.screenshots, parked, d.epic ? 'epic' : 'task');
      this.discardDraft(ws);
      return true;
    } catch (e) {
      this.draftError.set(errText(e));
      return false;
    } finally {
      this.draftBusy.set(false);
    }
  }

  /** New ticket → Plan with AI: save it as a draft ticket, then select it with its planning chat open. */
  async planDraft(ws: string): Promise<boolean> {
    const d = this.draft(ws);
    if (!d.title.trim() || this.draftBusy()) return false;
    this.draftBusy.set(true);
    this.draftError.set('');
    try {
      const t = await this.api.ticketCreate(ws, d.title.trim(), d.description, d.acceptance, d.screenshots, true, d.epic ? 'epic' : 'task');
      this.discardDraft(ws);
      this.planFor.set(t.id);
      if (this.ws === ws) await this.refetch();
      this.select(ws, t.id);
      return true;
    } catch (e) {
      this.draftError.set(errText(e));
      return false;
    } finally {
      this.draftBusy.set(false);
    }
  }

  /** The ⌘K capture's Plan with AI: make the Backlog ticket and hand it to the planning dialog (the draft's `planTicket`). */
  async planInDialog(ws: string): Promise<boolean> {
    const d = this.draft(ws);
    if (!d.title.trim() || this.draftBusy()) return false;
    this.draftBusy.set(true);
    this.draftError.set('');
    try {
      const t = await this.api.ticketCreate(ws, d.title.trim(), d.description, d.acceptance, d.screenshots, false, d.epic ? 'epic' : 'task');
      this.discardDraft(ws);
      this.patchDraft(ws, { mode: 'plan', planTicket: t.id });
      return true;
    } catch (e) {
      this.draftError.set(errText(e));
      return false;
    } finally {
      this.draftBusy.set(false);
    }
  }

  /** Drop the draft (after a create or cancel), in memory and in storage. */
  clearDraft(ws: string): void {
    clearTimeout(this.saveTimers.get(ws));
    this.saveTimers.delete(ws);
    // The chosen mode and an open planning chat outlive the typed fields.
    const { mode, planTicket } = this.draft(ws);
    this.drafts.update((m) => ({ ...m, [ws]: { ...EMPTY_DRAFT, mode, planTicket } }));
    this.persistDraft(ws);
  }

  private persistDraft(ws: string): void {
    this.saveTimers.delete(ws);
    const d = this.drafts()[ws];
    try {
      if (d && (d.open || d.mode !== 'plan' || d.planTicket !== null)) localStorage.setItem(DRAFT_KEY + ws, JSON.stringify(d));
      else localStorage.removeItem(DRAFT_KEY + ws);
    } catch {
      /* storage unavailable */
    }
  }

  /** Tickets whose planning chat the owner hid (`ws:id`); a planned ticket otherwise reopens with it. */
  private readonly planHidden = signal<ReadonlySet<string>>(new Set());
  isPlanHidden(ws: string, id: number): boolean {
    return this.planHidden().has(`${ws}:${id}`);
  }
  setPlanHidden(ws: string, id: number, hidden: boolean): void {
    this.planHidden.update((s) => {
      const n = new Set(s);
      if (hidden) n.add(`${ws}:${id}`);
      else n.delete(`${ws}:${id}`);
      return n;
    });
  }

  /** The ticket whose drawer is open in this workspace (the drawer kind follows its state). */
  selectedId(ws: string): number | null {
    return this.drawers()[ws] ?? null;
  }

  select(ws: string, id: number | null): void {
    this.drawers.update((m) => {
      const { [ws]: _, ...rest } = m;
      return id === null ? rest : { ...rest, [ws]: id };
    });
    // Board settings may have changed since the board opened.
    if (id !== null && ws === this.ws) void this.loadConfig(ws);
  }

  async open(workspaceId: string, onError?: (message: string) => void): Promise<void> {
    // Reopening the board that is still loaded (board view ⇄ ticket tab) keeps it on screen while it refetches.
    if (workspaceId !== (this.ws ?? this.loadedFor())) {
      this.board.set(null);
      this.loadedFor.set(null);
      this.maxRetries.set(null);
      this.noCheckCommand.set(false);
    }
    this.ws = workspaceId;
    this.loading.set(this.board() === null);
    this.unlisten ??= this.api.onBoardChanged((e) => {
      if (e.workspaceId === this.ws) this.refetch().catch((err) => onError?.(errText(err)));
    });
    void this.loadConfig(workspaceId);
    await this.refetch();
  }

  close(): void {
    this.ws = null;
    this.seq++;
    this.loading.set(false);
    void this.unlisten?.then((f) => f());
    this.unlisten = null;
  }

  async refetch(): Promise<void> {
    const ws = this.ws;
    if (!ws) return;
    const seq = ++this.seq;
    try {
      const b = await this.api.boardState(ws);
      if (seq === this.seq && ws === this.ws) {
        this.board.set(b);
        this.loadedFor.set(ws);
      }
    } catch (e) {
      throw new Error(errText(e));
    } finally {
      if (seq === this.seq && ws === this.ws) this.loading.set(false);
    }
  }

  private async loadConfig(ws: string): Promise<void> {
    try {
      const c = await this.api.boardConfigGet(ws);
      const n = c.effective['max_check_retries'];
      if (ws !== this.ws) return;
      if (typeof n === 'number') this.maxRetries.set(n);
      const cmd = c.effective['check_command'];
      this.noCheckCommand.set(typeof cmd === 'string' && cmd.trim() === '');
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

  create(title: string, description: string, acceptance: string, screenshots: string[] = [], draft = false, kind: 'task' | 'epic' = 'task'): Promise<void> {
    return this.act(() => this.api.ticketCreate(this.id(), title.trim(), description, acceptance, screenshots, draft, kind));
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
  /** Start a ticket; resolves to the queued message when the board is full. */
  async start(id: number): Promise<string | null> {
    try {
      return await this.api.ticketStart(this.id(), id);
    } catch (e) {
      throw new Error(errText(e));
    }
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
  archiveDone(): Promise<void> {
    return this.act(() => this.api.ticketArchiveDone(this.id()).then(() => undefined));
  }
  remove(id: number): Promise<void> {
    return this.act(() => this.api.ticketDelete(this.id(), id));
  }
}
