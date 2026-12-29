import { Injectable, inject, signal } from '@angular/core';
import { HmuxApi, type GitLogDto, type GitPushResult, type GitStatusDto, type LastCommitDto, type StashDto, type UndoDto } from '../api.service';

/** Height of the new-branch popover, to keep it on screen. */
const NEW_BRANCH_H = 80;

/** How long an ok note stays in the strip. */
export const NOTE_MS = 8000;

/** One line of git feedback: a result, or an error that stays until dismissed. */
export interface GitNote {
  text: string;
  kind: 'ok' | 'err';
  action?: { label: string; run: () => void };
}

/**
 * The Git view (all branches, graph, commit detail; and the main checkout's
 * changes) replaces the tab area while open, like the board. Anything can
 * open it: the title-bar pill, ⌘G, the palette, a ticket's Commits tab.
 */
@Injectable({ providedIn: 'root' })
export class GitViewService {
  readonly visible = signal(false);
  /**
   * The latest git status and history seen for each workspace (the title-bar pill
   * keeps status fresh), so the side pane and commit box open with them at once
   * and only refresh behind the scenes.
   */
  private readonly statusCache = new Map<string, GitStatusDto | null>();
  private readonly logCache = new Map<string, GitLogDto>();
  private readonly lastCache = new Map<string, LastCommitDto | null>();
  cachedStatus(ws: string): GitStatusDto | null | undefined {
    return this.statusCache.get(ws);
  }
  putStatus(ws: string, s: GitStatusDto | null): void {
    this.statusCache.set(ws, s);
    const n = s?.files.length ?? 0;
    if ((this.changed()[ws] ?? 0) !== n) this.changed.update((c) => ({ ...c, [ws]: n }));
  }
  /** Changed-file count per workspace from the latest status, live for the side-pane icon's badge. */
  readonly changed = signal<Record<string, number>>({});
  cachedLog(ws: string): GitLogDto | undefined {
    return this.logCache.get(ws);
  }
  putLog(ws: string, l: GitLogDto): void {
    this.logCache.set(ws, l);
  }
  /** The commit box's "Last: …" line, likewise. */
  cachedLast(ws: string): LastCommitDto | null | undefined {
    return this.lastCache.get(ws);
  }
  putLast(ws: string, l: LastCommitDto | null): void {
    this.lastCache.set(ws, l);
  }
  /** See changes: the linked workspace whose remote is compared, instead of the history. */
  readonly compare = signal<string | null>(null);
  /** Branch to pick out once the graph loads (from a ticket). */
  readonly focusBranch = signal<string | null>(null);
  /** Open with the push confirm showing. */
  readonly autoPush = signal(false);

  private readonly api = inject(HmuxApi);
  /** When the last fetch finished (ms), per workspace. */
  readonly fetchedAt = signal<Record<string, number>>({});
  readonly fetching = signal(false);
  /** Bumped when git state changed (fetch, pull, switch): views reload. */
  readonly tick = signal(0);
  /** The git action in flight, shared by the top bar and the changes pane. */
  readonly busy = signal<'commit' | 'push' | 'pull' | 'undo' | 'switch' | 'stash' | null>(null);
  /** The commit just undone, until Redo or the next commit. */
  readonly undone = signal<(UndoDto & { hash: string; short: string }) | null>(null);

  /** The checked-out branch's newest commit, for the bar's Undo; the bar refreshes it on `tick`. */
  readonly lastCommit = signal<LastCommitDto | null>(null);
  private lastWs = '';

  /** Sidebar sections folded away, kept for the session. Remote starts folded. */
  readonly collapsed = signal<Record<'local' | 'remote' | 'tags' | 'stashes', boolean>>({ local: false, remote: true, tags: false, stashes: false });
  /** The workspace's stashes, loaded by the sidebar; the view reads it to follow an open stash. */
  readonly stashes = signal<StashDto[]>([]);
  /** The stash a Drop is waiting on (the confirm dialog shows while set). */
  readonly dropAsk = signal<StashDto | null>(null);
  /** The new-branch popover: where it starts (null = HEAD) and where it sits. */
  readonly newBranch = signal<{ from: string | null; x: number; y: number } | null>(null);

  toggleSection(key: 'local' | 'remote' | 'tags' | 'stashes'): void {
    this.collapsed.update((c) => ({ ...c, [key]: !c[key] }));
  }

  /** Open the new-branch popover under `anchor`'s bottom-left, starting at `from` (null = HEAD). */
  askNewBranch(from: string | null, anchor: HTMLElement): void {
    const r = anchor.getBoundingClientRect();
    // Under the anchor; above it when that would run off the bottom.
    const below = r.bottom + 4;
    const y = below + NEW_BRANCH_H > window.innerHeight - 8 ? Math.max(8, r.top - 4 - NEW_BRANCH_H) : below;
    this.newBranch.set({ from, x: Math.max(8, Math.min(r.left, window.innerWidth - 260)), y });
  }

  /** Apply a stash (keeps it) or pop it; says what happened. Conflicts keep the stash and are an error. */
  async stashApply(ws: string, s: StashDto, pop: boolean): Promise<void> {
    if (this.busy()) return;
    if (this.note()?.kind === 'err') this.dismiss();
    this.busy.set('stash');
    let conflicts: string[] = [];
    let err = '';
    try {
      conflicts = (await this.api.gitStashApply(ws, s.hash, pop)).conflicts;
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    } finally {
      this.busy.set(null);
    }
    this.tick.update((n) => n + 1);
    if (err) this.fail(err);
    else if (conflicts.length) this.fail(`Applied with conflicts: ${conflicts.join(', ')}. The stash is kept.`);
    else this.say(`${pop ? 'Popped' : 'Applied'} ${s.name}.`);
  }

  /** Drop a stash for good (the caller has asked first). */
  async stashDrop(ws: string, s: StashDto): Promise<void> {
    if (this.busy()) return;
    if (this.note()?.kind === 'err') this.dismiss();
    this.busy.set('stash');
    let err = '';
    try {
      await this.api.gitStashDrop(ws, s.hash);
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    } finally {
      this.busy.set(null);
    }
    this.tick.update((n) => n + 1);
    if (err) this.fail(err);
    else this.say(`Dropped ${s.name}.`);
  }

  /** The one feedback line shown in the strip under the view. */
  readonly note = signal<GitNote | null>(null);
  private noteTimer: ReturnType<typeof setTimeout> | null = null;

  /** A result; clears itself after NOTE_MS unless replaced (`sticky` stays until replaced or dismissed). */
  say(text: string, action?: GitNote['action'], sticky = false): void {
    this.clearTimer();
    this.note.set({ text, kind: 'ok', action });
    if (!sticky) this.noteTimer = setTimeout(() => this.dismiss(), NOTE_MS);
  }

  /** An error (optionally with an action, e.g. Undo); stays until dismissed or replaced. */
  fail(text: string, action?: GitNote['action']): void {
    this.clearTimer();
    this.note.set({ text, kind: 'err', action });
  }

  dismiss(): void {
    this.clearTimer();
    this.note.set(null);
  }

  private clearTimer(): void {
    if (this.noteTimer) clearTimeout(this.noteTimer);
    this.noteTimer = null;
  }

  /** Drop the strip's note only when it is an error; a result (with its Undo) stays. */
  clearErr(): void {
    if (this.note()?.kind === 'err') this.dismiss();
  }

  /** Re-read the last commit (null when there is none, or it can't be read). */
  async refreshLast(ws: string): Promise<LastCommitDto | null> {
    let l: LastCommitDto | null = null;
    this.lastWs = ws;
    try {
      l = (await this.api.gitLastCommit(ws)) ?? null;
    } catch {
      l = null;
    }
    // A slow answer for a workspace we have since left must not overwrite the newer one.
    if (this.lastWs === ws) this.lastCommit.set(l);
    return l;
  }

  /**
   * Take the last commit back (its changes stay in the files) when it is
   * undoable; says "Undid …" with Redo. Resolves the result, or null when
   * nothing was undone. Callers reload their views after.
   */
  async undoLast(ws: string): Promise<UndoDto | null> {
    if (this.busy()) return null;
    this.clearErr();
    this.busy.set('undo');
    try {
      const l = await this.api.gitLastCommit(ws);
      this.lastCommit.set(l);
      if (!l?.undoable) return null;
      const r = await this.api.gitUndoCommit(ws, l.hash);
      this.undone.set({ ...r, hash: l.hash, short: l.short });
      this.sayUndid(ws);
      await this.refreshLast(ws);
      return r;
    } catch (e) {
      this.fail(e instanceof Error ? e.message : String(e));
      return null;
    } finally {
      this.busy.set(null);
    }
  }

  /** "Undid <short>" with Redo, for the commit in `undone`. */
  sayUndid(ws: string): void {
    const u = this.undone();
    if (!u) return;
    const n = u.paths.length;
    this.say(`Undid ${u.short}. ${n} ${n === 1 ? 'file' : 'files'} back to uncommitted.`, { label: 'Redo', run: () => void this.redo(ws) }, true);
  }

  /** Take a commit back again (Redo after an undo); views reload after. */
  async redo(ws: string): Promise<void> {
    const u = this.undone();
    if (!u || this.busy()) return;
    this.busy.set('undo');
    try {
      await this.api.gitRedoCommit(ws, u.hash);
      this.undone.set(null);
      this.tick.update((n) => n + 1);
      this.say(`Redid ${u.short}.`);
    } catch (e) {
      this.fail(e instanceof Error ? e.message : String(e));
    } finally {
      this.busy.set(null);
    }
  }

  /**
   * Switch the checkout to `name`, creating it (from `start`, else HEAD) when `create`.
   * Views reload after (`tick`); resolves true when git switched.
   */
  async switchBranch(ws: string, name: string, create: boolean, start?: string | null): Promise<boolean> {
    if (this.busy()) return false;
    if (this.note()?.kind === 'err') this.dismiss();
    this.busy.set('switch');
    let err = '';
    try {
      if (start === undefined) await this.api.gitSwitchBranch(ws, name, create);
      else await this.api.gitSwitchBranch(ws, name, create, start);
      this.undone.set(null);
    } catch (e) {
      err = e instanceof Error ? e.message : String(e);
    } finally {
      this.busy.set(null);
    }
    this.tick.update((n) => n + 1);
    if (err) this.fail(err);
    else this.say(create ? `Created and switched to ${name}.` : `Switched to ${name}.`);
    return !err;
  }

  /** Fetch from the remotes; `quiet` swallows errors (the background fetch). */
  async fetch(ws: string, quiet = false): Promise<void> {
    if (this.fetching()) return;
    this.fetching.set(true);
    try {
      await this.api.gitFetch(ws);
      this.fetchedAt.update((m) => ({ ...m, [ws]: Date.now() }));
      this.tick.update((n) => n + 1);
    } catch (e) {
      if (!quiet) throw e;
    } finally {
      this.fetching.set(false);
    }
  }

  /** Push the checked-out branch; `busy` reads 'push' meanwhile, views reload after. */
  async push(ws: string): Promise<GitPushResult> {
    this.busy.set('push');
    try {
      const r = await this.api.gitPush(ws);
      this.tick.update((n) => n + 1);
      return r;
    } finally {
      this.busy.set(null);
    }
  }

  private curWs = '';

  /** The view is showing `ws`: when that is a different workspace than last time, forget the old one's state. */
  enterWs(ws: string): void {
    if (this.curWs && this.curWs !== ws) this.resetWs();
    this.curWs = ws;
  }

  /** Clear everything that belongs to one workspace (undo/redo, note, popovers, stashes, last commit). */
  resetWs(): void {
    this.undone.set(null);
    this.dismiss();
    this.newBranch.set(null);
    this.dropAsk.set(null);
    this.stashes.set([]);
    this.lastCommit.set(null);
  }

  show(opts: { branch?: string | null; push?: boolean } = {}): void {
    this.autoPush.set(!!opts.push);
    this.focusBranch.set(opts.branch ?? null);
    this.visible.set(true);
  }

  hide(): void {
    this.visible.set(false);
    this.compare.set(null);
    this.newBranch.set(null);
    this.dropAsk.set(null);
    this.autoPush.set(false);
    this.dismiss();
  }
}
