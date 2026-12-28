/** What a simulator's helper sends (`tools/hmux-sim`), and what a pane sends back. */
export type SimMsg = SimInfo | { kind: 'frame'; key: boolean; timeUs: number; data: Uint8Array } | SimError;

export interface SimInfo {
  kind: 'info';
  name: string;
  /** "26.5" */
  os: string;
  /** Of the pictures; the device upright, however it is turned. */
  width: number;
  height: number;
  codec: string;
  description: Uint8Array;
  /** Degrees clockwise the picture is to be turned. */
  orientation: number;
  /** Whether taps and keys work with this Xcode. */
  input: boolean;
}

export interface SimError {
  kind: 'error';
  /** From the helper `unsupported`, `not_found`, `shutdown`; the server `ended`; here `reconnecting`, `bad_frame`. */
  code: string;
  message: string;
}

export type SimEvent =
  | { t: 'touch'; phase: 'down' | 'move' | 'up'; x: number; y: number }
  /** `usage`: of a USB keyboard. */
  | { t: 'key'; usage: number; down: boolean }
  | { t: 'text' | 'paste'; s: string }
  /** `letgo` lifts the finger and every held key. */
  | { t: 'home' | 'rotate' | 'letgo' | 'keyframe' }
  /** To the server: end this helper, which shows nothing, and start another. */
  | { t: 'restart' };

const BAD: SimError = { kind: 'error', code: 'bad_frame', message: 'The simulator helper sent something unreadable' };

/** One message: u8 kind, payload. */
export function parseSim(b: Uint8Array): SimMsg {
  const payload = b.subarray(1);
  const kind = b[0];
  if (kind === 2 || kind === 3) {
    if (payload.length < 8) return BAD;
    const view = new DataView(payload.buffer, payload.byteOffset, 8);
    return { kind: 'frame', key: kind === 2, timeUs: view.getUint32(0) * 2 ** 32 + view.getUint32(4), data: payload.subarray(8) };
  }
  try {
    const o = JSON.parse(new TextDecoder().decode(payload));
    if (kind === 1 && o.width > 0 && o.height > 0) {
      const description = Uint8Array.from(atob(o.description ?? ''), (c) => c.charCodeAt(0));
      return {
        kind: 'info', name: String(o.name ?? ''), os: String(o.os ?? ''), width: o.width, height: o.height,
        codec: String(o.codec), description, orientation: Number(o.orientation ?? 0), input: o.input !== false,
      };
    }
    if (kind === 4) return { kind: 'error', code: String(o.code), message: String(o.message) };
  } catch {
    /* cut off */
  }
  return BAD;
}

const USAGES = new Map([
  ['Enter', 40], ['Escape', 41], ['Backspace', 42], ['Tab', 43], ['Delete', 76],
  ['ArrowRight', 79], ['ArrowLeft', 80], ['ArrowDown', 81], ['ArrowUp', 82],
]);

/**
 * What a key press or release means to the device: the character it types,
 * whatever the keyboard's layout, or a key. Null: not for the device.
 */
export function keyEvent(e: KeyboardEvent): SimEvent | null {
  const down = e.type !== 'keyup';
  // 229: an input method has it. WebKit says so also of the key that ended a composition.
  if (e.isComposing || e.keyCode === 229 || (down && (e.metaKey || e.ctrlKey))) return null;
  const usage = USAGES.get(e.key);
  // iOS repeats a held key itself.
  if (usage !== undefined) return down && e.repeat ? null : { t: 'key', usage, down };
  return down && [...e.key].length === 1 ? { t: 'text', s: e.key } : null;
}
