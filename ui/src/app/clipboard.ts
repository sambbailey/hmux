import { Injectable } from '@angular/core';
import { invoke } from '@tauri-apps/api/core';

/** Largest text a pane may put on the clipboard (matches the backend cap). */
export const MAX_CLIPBOARD_BYTES = 1024 * 1024;

/**
 * Text an OSC 52 sequence asks to put on the clipboard, or null to ignore it.
 *
 * `data` is everything after `52;`: `<targets>;<base64>`. tmux sends an empty
 * target list; other apps use `c` (clipboard) or `p` (primary), sometimes
 * with `s`/digits. Anything naming neither c nor p (and not empty) is not for
 * the system clipboard. A `?` payload is a request to READ the clipboard: it
 * is always refused, so programs in a pane can never see what was copied
 * elsewhere. Invalid base64, invalid UTF-8 and text over the size cap are
 * dropped.
 */
export function decodeOsc52(data: string): string | null {
  const semi = data.indexOf(';');
  if (semi < 0) return null;
  const targets = data.slice(0, semi);
  const payload = data.slice(semi + 1);
  if (targets !== '' && !/[cp]/.test(targets)) return null;
  if (payload === '?' || payload === '') return null;
  // 4 base64 chars per 3 bytes: reject oversized payloads before decoding.
  if (payload.length > Math.ceil(MAX_CLIPBOARD_BYTES / 3) * 4 + 4) return null;
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(payload)) return null;
  let bin: string;
  try {
    bin = atob(payload);
  } catch {
    return null;
  }
  if (bin.length > MAX_CLIPBOARD_BYTES) return null;
  const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return null;
  }
}

type KeyLike = Pick<KeyboardEvent, 'key' | 'metaKey' | 'altKey' | 'ctrlKey' | 'shiftKey'>;

/** Plain ⌘<letter> (no other modifier), by the character the layout produces. */
function plainCmd(e: KeyLike, letter: string): boolean {
  return e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey && e.key?.toLowerCase() === letter;
}
export const isCopyKey = (e: KeyLike): boolean => plainCmd(e, 'c');
export const isPasteKey = (e: KeyLike): boolean => plainCmd(e, 'v');

/**
 * System clipboard through the backend (native pasteboard). WKWebView's
 * `navigator.clipboard` rejects writes not tied to a user gesture, and OSC 52
 * copies never are. Outside Tauri (browser mock) it falls back to
 * `navigator.clipboard`.
 */
@Injectable({ providedIn: 'root' })
export class PaneClipboard {
  private get native(): boolean {
    return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
  }

  writeText(text: string): Promise<void> {
    if (this.native) return invoke('clipboard_write_text', { text });
    return navigator.clipboard?.writeText(text) ?? Promise.resolve();
  }

  readText(): Promise<string> {
    if (this.native) return invoke<string>('clipboard_read_text');
    return navigator.clipboard?.readText() ?? Promise.resolve('');
  }
}
