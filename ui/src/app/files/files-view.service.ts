import { Injectable, signal } from '@angular/core';
import type { EditorState, Text } from '@codemirror/state';

/** One open file in the Files view. */
export interface OpenFile {
  path: string;
  /** Editor state (text, undo history, selection); null while loading or when not text. */
  state: EditorState | null;
  /** The text as last loaded or saved, to tell unsaved edits. */
  saved: Text | null;
  /** The on-disk version the edits started from. */
  version: string | null;
  /** Why the file shows no editor (binary, too large, an error). */
  note: string | null;
  /** The file changed on disk while it had unsaved edits. */
  conflict: boolean;
}

/** Per-project tabs and tree state, kept while the app runs so closing the view loses nothing. */
export interface FilesSession {
  open: OpenFile[];
  active: string | null;
  expanded: Set<string>;
  /** Folder listings seen so far ('' = top), drawn at once on reopen and refreshed behind. */
  children: Map<string, import('../api.service').FileEntryDto[]>;
  /** Path -> git tint, likewise. */
  git: Map<string, string>;
}

/**
 * The Files view (project tree and editor) replaces the tab area while open,
 * like Git and the board. ⌘E or the title-bar button toggles it.
 */
@Injectable({ providedIn: 'root' })
export class FilesViewService {
  readonly visible = signal(false);
  /** Set by the mounted view: ⌘W closes its open file. */
  closeActive: (() => void) | null = null;
  /** A file someone asked to see; the view of that project takes it once. */
  readonly asked = signal<{ workspaceId: string; path: string } | null>(null);

  ask(workspaceId: string, path: string): void {
    this.asked.set({ workspaceId, path });
  }

  show(): void {
    this.visible.set(true);
  }
  hide(): void {
    this.visible.set(false);
    this.asked.set(null);
  }
}
