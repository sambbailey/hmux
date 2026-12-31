import { DestroyRef, Injectable, inject, signal } from '@angular/core';
import { HmuxApi, TicketDto } from '../api.service';
import { ChatDrafts } from '../chat-pane.component';
import { chipAgent } from '../at-agents';
import { forTicket, mentionLink, withoutAgents } from '../mentions';
import { BoardService, MAX_SCREENSHOTS, isScreenshot } from './board.service';
import { NEW_TICKET, TicketTabsService } from './ticket-tabs.service';
import { ticketTitle } from './ticket-title';

/** How long the owner pauses before their words are saved. */
export const AUTOSAVE_MS = 600;

export type TicketField = 'title' | 'description' | 'acceptance';
export type TicketWords = Record<TicketField, string>;
export type EditState = 'blank' | 'saving' | 'saved' | 'failed';
/** A page that went to the other machine of a linked pair (id 0: the blank page). */
export interface TicketMoved {
  from: { ws: string; id: number };
  to: { ws: string; id: number };
}

const FIELDS: readonly TicketField[] = ['title', 'description', 'acceptance'];
/** Where a page's unsent message to Claude is kept; the ticket's number follows (0: the blank page). */
const MESSAGE_KEY = 'hmux.ticketMessage.';
/** The backend's refusals once an agent has the ticket. */
const STARTED = /only backlog tickets can be edited|has already started/;

const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));
const hasWords = (t: TicketWords): boolean => FIELDS.some((f) => t[f].trim());
const same = (a: readonly string[], b: readonly string[]): boolean => a.length === b.length && a.every((x, i) => x === b[i]);
const joined = (a: string, b: string): string => (a.trim() && b.trim() ? `${a.trimEnd()}\n\n${b}` : a.trim() ? a : b);

/** A message's files by what a ticket does with them; `room`: how many more images it takes. */
export function splitChips(files: string[], room = MAX_SCREENSHOTS): { shots: string[]; paths: string[] } {
  const shots = files.filter(isScreenshot).slice(0, Math.max(0, room));
  return { shots, paths: files.filter((f) => !shots.includes(f)) };
}

/**
 * A message as a ticket's words, its files (the pictures it mentions among
 * them), and those its words don't name already.
 */
function asTicket(message: string, files: string[], had: string[]): { words: string; shots: string[]; paths: string[] } {
  const { text, images } = forTicket(message);
  const all = [...files, ...images.filter((i) => !files.includes(i))];
  const { shots, paths } = splitChips(all.filter((f) => !had.includes(f)), MAX_SCREENSHOTS - had.length);
  return { words: text, shots, paths: paths.filter((p) => !images.includes(p)) };
}

/** `text` with the paths it doesn't have yet on lines under it. */
function withPaths(text: string, paths: string[]): string {
  const said = new Set(text.split(/\s+/));
  return joined(text, paths.filter((p) => !said.has(p)).join('\n'));
}

interface Deps {
  api: HmuxApi;
  board: BoardService;
  tabs: TicketTabsService;
  /** The ticket started before these words were saved: keep them on the blank page. */
  /** A blank page has its ticket. */
  created(ws: string, id: number): void;
  handOver(ws: string, words: Partial<TicketWords>, screenshots: string[]): void;
}

/**
 * One ticket page's words, from blank to queued. Saves itself: at a pause, on
 * leaving a field, and on close. One request is out at a time; whatever was
 * typed meanwhile goes in the next one, so a blank page makes one ticket.
 */
export class TicketEditSession {
  private readonly idSig = signal<number | null>(null);
  private readonly textSig = signal<TicketWords>({ title: '', description: '', acceptance: '' });
  private readonly shotsSig = signal<string[]>([]);
  private readonly stateSig = signal<EditState>('blank');
  private readonly errorSig = signal('');
  readonly id = this.idSig.asReadonly();
  readonly text = this.textSig.asReadonly();
  readonly screenshots = this.shotsSig.asReadonly();
  readonly state = this.stateSig.asReadonly();
  readonly error = this.errorSig.asReadonly();

  /** The ticket's own words as last known. */
  private stored: TicketWords = { title: '', description: '', acceptance: '' };
  private readonly dirty = new Set<TicketField>();
  private shotsDirty = false;
  private focused: TicketField | null = null;
  /** Changes held back from the field with the caret. */
  private held: Partial<TicketWords> = {};
  private queued = false;
  /** Tickets this old or older predate our last save. */
  private staleMs = -1;
  private seenMs = -1;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private running: Promise<void> | null = null;

  constructor(private readonly ws: string, id: number | null, private readonly deps: Deps) {
    this.idSig.set(id);
    if (id === null) this.loadDraft();
    else this.stateSig.set('saved');
  }

  /** Take the blank page's words from the workspace's draft. */
  loadDraft(): void {
    const { title, description, acceptance, screenshots } = this.deps.board.draft(this.ws);
    this.textSig.set({ title, description, acceptance });
    this.shotsSig.set(screenshots);
  }

  set(field: TicketField, value: string): void {
    this.put(field, value);
    this.dirty.add(field);
    delete this.held[field];
    if (this.id() === null) this.deps.board.patchDraft(this.ws, { [field]: value });
    this.schedule();
  }

  setScreenshots(paths: string[]): void {
    this.shotsSig.set(paths.slice(0, MAX_SCREENSHOTS));
    this.shotsDirty = true;
    if (this.id() === null) this.deps.board.patchDraft(this.ws, { screenshots: this.screenshots() });
    this.schedule();
  }

  /** The caret moved to `field` (null: left the page's fields). */
  focus(field: TicketField | null): void {
    const left = this.focused;
    this.focused = field;
    if (left === null || left === field) return;
    const held = this.held[left];
    delete this.held[left];
    if (held !== undefined && !this.dirty.has(left)) this.put(left, held);
    // A saved ticket always has a title.
    if (left === 'title' && this.id() !== null && !this.text().title.trim()) {
      this.put('title', this.stored.title);
      this.dirty.delete('title');
    }
    if (this.dirty.size || this.shotsDirty) void this.flush();
  }

  /** The ticket as the board has it now. */
  sync(t: TicketDto): void {
    if (t.updatedMs <= this.staleMs) return;
    this.seenMs = Math.max(this.seenMs, t.updatedMs);
    this.queued = t.state === 'backlog' && !t.proposed;
    for (const f of FIELDS) {
      this.stored[f] = t[f];
      if (this.dirty.has(f)) continue;
      if (t[f] === this.text()[f]) delete this.held[f];
      else if (this.focused === f) this.held[f] = t[f];
      else this.put(f, t[f]);
    }
    const shots = t.screenshots ?? [];
    if (!this.shotsDirty && !same(shots, this.screenshots())) this.shotsSig.set(shots);
  }

  /** Save now. Resolves to the ticket's number, null while there is none. */
  async flush(): Promise<number | null> {
    clearTimeout(this.timer);
    this.running ??= this.drain().finally(() => (this.running = null));
    await this.running;
    return this.id();
  }

  /**
   * Make sure there is a ticket to plan. On a page with no words the message,
   * with its files, becomes the detail and Claude names the ticket; otherwise
   * they are the caller's to send. Agents' chats always are. Rejects when the ticket can't be saved.
   */
  async createForPlan(message: string, files: string[]): Promise<number> {
    if ((await this.flush()) === null && !hasWords(this.text()) && (withoutAgents(message) || files.length)) {
      const had = this.screenshots();
      const { words, shots, paths } = asTicket(message, files, had);
      this.setScreenshots([...had, ...shots]);
      // An image alone still needs words to make a ticket of.
      this.put('description', withPaths(words, words.trim() || paths.length ? paths : shots));
      clearTimeout(this.timer);
      this.running = this.drain(true).finally(() => (this.running = null));
      await this.running;
      if (this.id() === null) {
        // The message is still in Claude's box: don't leave it here as well.
        this.put('description', '');
        this.dirty.delete('description');
        this.setScreenshots(had);
        clearTimeout(this.timer);
      }
    }
    const id = this.id();
    if (id === null || this.state() === 'failed') throw new Error(this.error() || 'nothing to plan yet');
    if (this.queued) await this.park(id);
    return id;
  }

  /** Forget pending work: the ticket is gone. */
  drop(): void {
    clearTimeout(this.timer);
    this.dirty.clear();
    this.shotsDirty = false;
  }

  private put(field: TicketField, value: string): void {
    this.textSig.update((t) => (t[field] === value ? t : { ...t, [field]: value }));
  }

  private schedule(): void {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.flush(), AUTOSAVE_MS);
  }

  /** The edits a saved ticket is missing. A title is never sent empty. */
  private pending(): Partial<TicketWords> & { screenshots?: string[] } {
    const out: Partial<TicketWords> & { screenshots?: string[] } = {};
    for (const f of FIELDS) if (this.dirty.has(f) && (f !== 'title' || this.text().title.trim())) out[f] = this.text()[f];
    if (this.shotsDirty) out.screenshots = this.screenshots();
    return out;
  }

  private async drain(naming = false): Promise<void> {
    while (this.id() === null ? hasWords(this.text()) : Object.keys(this.pending()).length) {
      this.stateSig.set('saving');
      this.errorSig.set('');
      try {
        if (this.id() === null) await this.create(naming);
        else await this.update();
      } catch (e) {
        const message = errText(e);
        if (this.id() !== null && STARTED.test(message)) {
          this.giveUp();
          break;
        }
        this.errorSig.set(message);
        this.stateSig.set('failed');
        return;
      }
    }
    this.errorSig.set('');
    this.stateSig.set(this.id() === null ? 'blank' : 'saved');
  }

  private async create(naming: boolean): Promise<void> {
    const { api, board, tabs } = this.deps;
    const sent = this.text();
    const shots = this.screenshots();
    const title = sent.title.trim() || ticketTitle(sent.description) || ticketTitle(sent.acceptance);
    this.dirty.clear();
    this.shotsDirty = false;
    let t: TicketDto;
    try {
      t = naming
        ? await api.ticketCreate(this.ws, title, sent.description, sent.acceptance, shots, true, 'task', undefined, true)
        : await api.ticketCreate(this.ws, title, sent.description, sent.acceptance, shots, true);
    } catch (e) {
      for (const f of FIELDS) if (sent[f]) this.dirty.add(f);
      this.shotsDirty = true;
      throw e;
    }
    this.stored = { title, description: sent.description, acceptance: sent.acceptance };
    this.seenMs = t.updatedMs;
    if (!this.dirty.has('title') && !this.text().title.trim()) {
      if (this.focused === 'title') this.held.title = title;
      else this.put('title', title);
    }
    this.adopt(shots, t.screenshots ?? []);
    // Same tab, now the ticket's: before anything reads the new number.
    tabs.promote(this.ws, t.id);
    this.idSig.set(t.id);
    board.clearDraft(this.ws);
    this.deps.created(this.ws, t.id);
  }

  private async update(): Promise<void> {
    const id = this.id()!;
    const sent = this.pending();
    const seen = this.seenMs;
    if (this.queued) await this.park(id);
    await this.deps.api.ticketUpdate(this.ws, id, sent);
    this.staleMs = Math.max(this.staleMs, seen);
    for (const f of FIELDS) {
      const v = sent[f];
      if (v === undefined) continue;
      this.stored[f] = f === 'title' ? v.trim() : v;
      if (this.text()[f] === v) this.dirty.delete(f);
    }
    if (sent.screenshots && same(sent.screenshots, this.screenshots())) this.shotsDirty = false;
  }

  /** Swap picked files for the ticket's own copies of them. */
  private adopt(sent: string[], stored: string[]): void {
    this.shotsSig.update((cur) => cur.map((p) => stored[sent.indexOf(p)] ?? p));
  }

  private async park(id: number): Promise<void> {
    await this.deps.api.ticketPark(this.ws, id);
    this.queued = false;
  }

  /** An agent has the ticket: its words are fixed, ours go to a blank page. */
  private giveUp(): void {
    const { screenshots, ...words } = this.pending();
    this.dirty.clear();
    this.shotsDirty = false;
    this.held = {};
    this.textSig.set({ ...this.stored });
    this.deps.handOver(this.ws, words, screenshots ?? []);
  }
}

/** The open ticket pages' edit sessions. They live here, not in a component, so a pending save outlives its page. */
@Injectable({ providedIn: 'root' })
export class TicketEditorService {
  private readonly tabs = inject(TicketTabsService);
  private readonly board = inject(BoardService);
  private readonly drafts = inject(ChatDrafts);
  private readonly sessions = new Map<string, TicketEditSession>();
  private readonly api = inject(HmuxApi);
  /** The last page that changed machine; the app opens it there. */
  readonly moved = signal<TicketMoved | null>(null);
  private readonly deps: Deps = {
    api: this.api,
    board: this.board,
    tabs: this.tabs,
    created: (ws, id) => {
      // The unsent message goes with it.
      this.storeMessage(ws, NEW_TICKET, '', []);
      const key = this.tabs.keyOf(ws, id);
      this.storeMessage(ws, id, this.drafts.get(key), this.drafts.files(key));
    },
    handOver: (ws, words, shots) => this.keepOnBlank(ws, words, shots),
  };

  session(ws: string, id: number): TicketEditSession {
    const key = this.tabs.keyOf(ws, id);
    let s = this.sessions.get(key);
    if (!s) {
      s = new TicketEditSession(ws, id === NEW_TICKET ? null : id, this.deps);
      this.sessions.set(key, s);
      this.keepAcrossRelaunch(ws, key, s);
    }
    return s;
  }

  constructor() {
    // Leaving the window may be the last thing before a quit.
    const flush = (): void => this.sessions.forEach((s) => void s.flush());
    window.addEventListener('blur', flush);
    window.addEventListener('pagehide', flush);
    inject(DestroyRef).onDestroy(() => {
      window.removeEventListener('blur', flush);
      window.removeEventListener('pagehide', flush);
    });
  }

  /** The page's unsent message to Claude, back from before a relaunch and stored as it changes. */
  private keepAcrossRelaunch(ws: string, key: string, s: TicketEditSession): void {
    const { text, files } = this.storedMessage(ws, s.id() ?? NEW_TICKET);
    if (!this.drafts.get(key) && !this.drafts.files(key).length) {
      if (text) this.drafts.set(key, text);
      if (files.length) this.drafts.setFiles(key, files);
    }
    this.drafts.watch(key, (t, f) => this.storeMessage(ws, s.id() ?? NEW_TICKET, t, f));
  }

  private storedMessage(ws: string, id: number): { text: string; files: string[] } {
    try {
      const d = JSON.parse(localStorage.getItem(`${MESSAGE_KEY}${ws}.${id}`) ?? '{}') as { text?: unknown; files?: unknown };
      const files = Array.isArray(d.files) ? d.files.filter((f): f is string => typeof f === 'string') : [];
      // An older hmux kept a mentioned agent among the files.
      const agents = files.filter(chipAgent).map(mentionLink);
      return {
        text: [typeof d.text === 'string' ? d.text : '', ...agents].filter(Boolean).join(' '),
        files: files.filter((f) => !chipAgent(f)),
      };
    } catch {
      return { text: '', files: [] };
    }
  }

  private storeMessage(ws: string, id: number, text: string, files: string[]): void {
    try {
      if (text || files.length) localStorage.setItem(`${MESSAGE_KEY}${ws}.${id}`, JSON.stringify({ text, files }));
      else localStorage.removeItem(`${MESSAGE_KEY}${ws}.${id}`);
    } catch {
      /* storage unavailable: it just won't survive a relaunch */
    }
  }

  /** Save what's unsaved, then close the tab. False when that fails: it stays open, saying so. */
  async close(ws: string, id: number): Promise<boolean> {
    const key = this.tabs.keyOf(ws, id);
    const s = this.sessions.get(key);
    if (s) {
      await s.flush();
      if (s.state() === 'failed') return false;
      this.sessions.delete(key);
    }
    this.tabs.close(ws, s?.id() ?? id);
    return true;
  }

  /** Close the blank tab. A message Claude never got is kept in the detail, so nothing typed is lost. */
  async closeBlank(ws: string, message: string, files: string[] = []): Promise<boolean> {
    this.keepMessage(ws, NEW_TICKET, message, files);
    return this.close(ws, NEW_TICKET);
  }

  /** Turn the blank page's words, and an unsent message, into a ticket, leaving a fresh blank page. False when that fails. */
  async saveBlank(ws: string, message = '', files: string[] = []): Promise<boolean> {
    this.keepMessage(ws, NEW_TICKET, message, files);
    const s = this.session(ws, NEW_TICKET);
    await s.flush();
    return s.state() !== 'failed';
  }

  /** Words from before a relaunch get their blank tab back. */
  restore(ws: string): void {
    const d = this.board.draft(ws);
    const m = this.storedMessage(ws, NEW_TICKET);
    if (hasWords(d) || d.screenshots.length || m.text.trim() || m.files.length) this.tabs.restoreNew(ws);
  }

  /** Put an unsent message in the ticket's detail: files by path, agents by name, its images with the ticket's. */
  keepMessage(ws: string, id: number, message: string, files: string[]): void {
    const s = this.session(ws, id);
    const had = s.screenshots();
    const { words, shots, paths } = asTicket(message, files, had);
    // Being planned from this very message: it is the detail already.
    const detail = withPaths(words, paths);
    if (detail.trim() && detail.trim() !== s.text().description.trim()) s.set('description', joined(s.text().description, detail));
    if (shots.length) s.setScreenshots([...had, ...shots]);
  }

  /** The ticket was deleted: close its tab and save nothing. */
  discard(ws: string, id: number): void {
    const key = this.tabs.keyOf(ws, id);
    this.sessions.get(key)?.drop();
    this.drafts.set(key, '');
    this.drafts.setFiles(key, []);
    this.sessions.delete(key);
    this.tabs.close(ws, id);
  }

  /** Take the blank page's screenshots and unsent message to the other machine's blank page. */
  async carryBlank(from: string, to: string): Promise<void> {
    const screenshots = this.session(from, NEW_TICKET).screenshots();
    const said = this.drafts.files(this.tabs.keyOf(from, NEW_TICKET)).filter(isScreenshot);
    const copies = await this.copyImages([...new Set([...screenshots, ...said])], from, to);
    // The page is left behind and dropped: all of it goes, or none.
    if ([...screenshots, ...said].some((p) => !copies.has(p))) throw new Error('Couldn’t copy a picture to the other machine.');
    await this.carryMessage({ ws: from, id: NEW_TICKET }, { ws: to, id: NEW_TICKET }, null, copies);
    if (screenshots.length) {
      const s = this.session(to, NEW_TICKET);
      s.setScreenshots([...new Set([...s.screenshots(), ...screenshots.map((p) => copies.get(p)!)])]);
    }
    this.discard(from, NEW_TICKET);
    this.board.clearDraft(from);
  }

  /** What was typed to Claude and not sent goes along, its pictures copied across. */
  async carryMessage(from: { ws: string; id: number }, to: { ws: string; id: number }, planner: string | null = null, copied?: Map<string, string>): Promise<void> {
    const keys = [...(planner ? [planner] : []), this.tabs.keyOf(from.ws, from.id)];
    const text = keys.map((k) => this.drafts.get(k)).filter((t) => t.trim()).join('\n\n');
    const files = keys.flatMap((k) => this.drafts.files(k));
    if (!text && !files.length) return;
    const copies = copied ?? (await this.copyImages(files.filter(isScreenshot), from.ws, to.ws));
    const carried = files.flatMap((f) => (isScreenshot(f) ? (copies.get(f) ?? []) : f));
    // The session first: it is what keeps the message across a relaunch.
    this.session(to.ws, to.id);
    const key = this.tabs.keyOf(to.ws, to.id);
    this.drafts.set(key, [this.drafts.get(key), text].filter((t) => t.trim()).join('\n\n'));
    this.drafts.setFiles(key, [...this.drafts.files(key), ...carried]);
  }

  /** Each picture's copy on the other machine, by its path here; one that can't be read is left out. */
  private async copyImages(paths: readonly string[], from: string, to: string): Promise<Map<string, string>> {
    const out = new Map<string, string>();
    for (const path of paths) {
      try {
        const [, mime, data] = /^data:([^;]+);base64,(.*)$/s.exec(await this.api.imagePreview(path, { workspaceId: from })) ?? [];
        if (data) out.set(path, await this.api.savePastedImage(data, mime, { workspaceId: to }));
      } catch {
        /* gone, or the connection dropped */
      }
    }
    return out;
  }

  private keepOnBlank(ws: string, words: Partial<TicketWords>, shots: string[]): void {
    const had = this.board.draft(ws);
    const title = had.title.trim() ? had.title : (words.title ?? '');
    const spare = had.title.trim() ? (words.title ?? '') : '';
    this.board.patchDraft(ws, {
      title,
      description: joined(joined(had.description, spare), words.description ?? ''),
      acceptance: joined(had.acceptance, words.acceptance ?? ''),
      screenshots: [...new Set([...had.screenshots, ...shots])].slice(0, MAX_SCREENSHOTS),
    });
    this.sessions.get(this.tabs.keyOf(ws, NEW_TICKET))?.loadDraft();
    this.tabs.restoreNew(ws);
  }
}
