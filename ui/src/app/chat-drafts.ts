import { Injectable, signal } from '@angular/core';

export interface OpenPicks {
  model?: string;
  effort?: string;
}

/** Unsent drafts per Claude tab, so switching tabs keeps what you typed. */
@Injectable({ providedIn: 'root' })
export class ChatDrafts {
  private readonly drafts = new Map<string, string>();
  private readonly attached = new Map<string, string[]>();
  private readonly picked = new Map<string, OpenPicks>();
  private readonly carets = new Map<string, number>();
  private readonly watchers = new Map<string, (text: string, files: string[]) => void>();
  private readonly revSig = signal(0);
  /** Goes up with each change, for a box to show what someone else put in it. */
  readonly rev = this.revSig.asReadonly();
  /** Tell `fn` about each change to this one, to keep it across a relaunch. */
  watch(id: string, fn: (text: string, files: string[]) => void): void {
    this.watchers.set(id, fn);
  }
  private changed(id: string): void {
    this.revSig.update((n) => n + 1);
    this.watchers.get(id)?.(this.get(id), this.files(id));
  }
  /** The model and effort picked for a planner that isn't open yet. */
  picks(id: string): OpenPicks {
    return this.picked.get(id) ?? {};
  }
  setPicks(id: string, picks: OpenPicks): void {
    this.picked.set(id, picks);
    this.revSig.update((n) => n + 1);
  }
  files(id: string): string[] {
    return this.attached.get(id) ?? [];
  }
  setFiles(id: string, files: string[]): void {
    if (files.length) this.attached.set(id, files);
    else this.attached.delete(id);
    this.changed(id);
  }
  get(id: string): string {
    return this.drafts.get(id) ?? '';
  }
  /** Where the caret was in the text; null once someone else wrote it. */
  caret(id: string): number | null {
    return this.carets.get(id) ?? null;
  }
  /** Not a change anyone shows: `rev` stays. */
  setCaret(id: string, at: number): void {
    this.carets.set(id, at);
  }
  set(id: string, text: string): void {
    this.carets.delete(id);
    if (text) this.drafts.set(id, text);
    else this.drafts.delete(id);
    this.changed(id);
  }
}
