import { Injectable, signal } from '@angular/core';

/** Unsent drafts per Claude tab, so switching tabs keeps what you typed. */
@Injectable({ providedIn: 'root' })
export class ChatDrafts {
  private readonly drafts = new Map<string, string>();
  private readonly attached = new Map<string, string[]>();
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
  set(id: string, text: string): void {
    if (text) this.drafts.set(id, text);
    else this.drafts.delete(id);
    this.changed(id);
  }
}
