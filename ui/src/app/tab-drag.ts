import { Injectable, signal } from '@angular/core';
import { DropZone, dropZone } from './group-layout';

export type DragTarget =
  | { kind: 'cell'; agentId: string; zone: DropZone }
  | { kind: 'tab'; agentId: string }
  | { kind: 'strip' }
  | { kind: 'none' };

/** Pixels the pointer must travel before a press becomes a drag. */
const THRESHOLD = 6;

/**
 * Pointer-driven tab drag (not HTML5 DnD). `start` on pointerdown; the drag
 * begins after 6px, tracks the pointer on window, and ends on pointerup (drop)
 * or Escape/pointercancel (cancel). Targets are found by `data-cell`,
 * `data-tab` and `data-strip` markers under the pointer. The click a drag
 * would otherwise cause on release is swallowed.
 */
@Injectable({ providedIn: 'root' })
export class TabDrag {
  /** The live drag (past the threshold), or null. Drives the ghost label. */
  readonly state = signal<{ agentId: string; x: number; y: number } | null>(null);
  /** What the pointer is over during a drag. Drives the drop highlight. */
  readonly over = signal<DragTarget>({ kind: 'none' });
  /** Called once with the dragged tab and the final target when a drag is released. */
  onDrop: (agentId: string, target: DragTarget) => void = () => {};

  /** Whether the tab may be dropped there at all; elsewhere nothing lights up. */
  accepts: (agentId: string, target: DragTarget) => boolean = () => true;

  private stop?: () => void;

  start(agentId: string, ev: PointerEvent): void {
    this.cancel();
    const x0 = ev.clientX;
    const y0 = ev.clientY;
    const holder = ev.currentTarget as HTMLElement | null;
    const pointerId = ev.pointerId;
    let active = false;

    const at = (e: MouseEvent): DragTarget => {
      const t = this.hit(e.clientX, e.clientY);
      return this.accepts(agentId, t) ? t : { kind: 'none' };
    };
    const move = (e: MouseEvent) => {
      if (!active) {
        if (Math.hypot(e.clientX - x0, e.clientY - y0) < THRESHOLD) return;
        active = true;
        try {
          holder?.setPointerCapture?.(pointerId);
        } catch {
          // The pointer is already gone; window listeners still track it.
        }
      }
      this.state.set({ agentId, x: e.clientX, y: e.clientY });
      this.over.set(at(e));
    };
    const finish = (drop: DragTarget | null, held = false) => {
      cleanup();
      if (active) swallowNextClick(held);
      this.state.set(null);
      this.over.set({ kind: 'none' });
      if (active && drop) this.onDrop(agentId, drop);
    };
    const up = (e: MouseEvent) => finish(active ? at(e) : null);
    // pointercancel: the pointer is gone, no click follows.
    const abort = () => finish(null);
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      // Only the drag takes this Escape: palettes and overlays stay open.
      e.preventDefault();
      e.stopPropagation();
      // The button is still down: its release will click whatever is under it.
      finish(null, true);
    };
    const cleanup = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', abort);
      window.removeEventListener('keydown', key, true);
      try {
        holder?.releasePointerCapture?.(pointerId);
      } catch {
        // Not captured.
      }
      this.stop = undefined;
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', abort);
    window.addEventListener('keydown', key, true);
    this.stop = () => {
      cleanup();
      this.state.set(null);
      this.over.set({ kind: 'none' });
    };
  }

  /** Abandon any press or drag without dropping. */
  cancel(): void {
    this.stop?.();
  }

  hit(x: number, y: number): DragTarget {
    for (const e of document.elementsFromPoint(x, y)) {
      const cell = e.closest<HTMLElement>('[data-cell]');
      if (cell) return { kind: 'cell', agentId: cell.dataset['cell']!, zone: dropZone(cell.getBoundingClientRect(), x, y) };
      const tab = e.closest<HTMLElement>('[data-tab]');
      if (tab) return { kind: 'tab', agentId: tab.dataset['tab']! };
      if (e.closest('[data-strip]')) return { kind: 'strip' };
    }
    return { kind: 'none' };
  }
}

let disposeClickEater: (() => void) | undefined;

/**
 * The release of a drag still fires a click on the tab; drop it. When the
 * button is still held (Escape), the eater waits for the next pointerup and
 * is removed after that click, or at the next pointerdown / window blur.
 */
function swallowNextClick(held: boolean): void {
  disposeClickEater?.();
  const eat = (e: Event) => {
    e.stopPropagation();
    e.preventDefault();
  };
  let timer: ReturnType<typeof setTimeout> | undefined;
  const dispose = () => {
    window.removeEventListener('click', eat, { capture: true });
    window.removeEventListener('pointerup', released, { capture: true });
    window.removeEventListener('pointerdown', dispose, { capture: true });
    window.removeEventListener('blur', dispose);
    if (timer !== undefined) clearTimeout(timer);
    if (disposeClickEater === dispose) disposeClickEater = undefined;
  };
  const released = () => {
    window.removeEventListener('pointerup', released, { capture: true });
    timer = setTimeout(dispose, 0);
  };
  window.addEventListener('click', eat, { capture: true });
  if (held) {
    window.addEventListener('pointerup', released, { capture: true });
    // The release may never reach the window (outside it, or focus lost); a
    // new press or a blur means the held button is gone, so stop eating.
    window.addEventListener('pointerdown', dispose, { capture: true });
    window.addEventListener('blur', dispose);
  }
  else timer = setTimeout(dispose, 0);
  disposeClickEater = dispose;
}
