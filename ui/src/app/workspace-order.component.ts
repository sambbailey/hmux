import {
  ChangeDetectionStrategy,
  Component,
  DestroyRef,
  ElementRef,
  afterNextRender,
  afterRenderEffect,
  computed,
  inject,
  input,
  output,
  signal,
  viewChild,
} from '@angular/core';
import { NgTemplateOutlet } from '@angular/common';
import { WorkspaceDto } from './api.service';
import { tildePath } from './paths';
import { initials, tileColour } from './rail';
import type { RemoteChip } from './project-menu.component';
import { applyOrder, movable, movedBy, movedTo } from './workspace-order';

/** Pixels the pointer must travel before a press becomes a drag. */
const THRESHOLD = 4;
/** Dragging this close to the list's top or bottom scrolls it. */
const EDGE = 28;

interface Drag {
  id: string;
  /** Where the lifted row is drawn, from the host's top. */
  top: number;
  /** Its place among its machine's movable workspaces if dropped now. */
  to: number;
  /** The row showing the drop line and on which side; null where a drop changes nothing. */
  line: { id: string; after: boolean } | null;
}

/**
 * The workspace menu's reorder mode: every workspace in its saved order, to
 * drag into place (or ⌥↑ / ⌥↓). A workspace moves within its own machine and
 * Home stays first. Esc, Enter or Done leaves.
 */
@Component({
  selector: 'hmx-workspace-order',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <div class="top">
      <span id="wo-title">Drag to reorder</span>
      <button type="button" (click)="done.emit()">Done</button>
    </div>
    <div
      #list
      class="list"
      role="listbox"
      tabindex="0"
      aria-labelledby="wo-title"
      aria-description="Option Up or Option Down moves a workspace"
      [attr.aria-activedescendant]="'wo-' + active()"
      (keydown)="onKeydown($event)"
    >
      @for (r of rows(); track r.ws.id; let i = $index) {
        @if (r.head; as h) { <div class="head" role="presentation">{{ h }}</div> }
        <div
          class="row"
          role="option"
          [id]="'wo-' + i"
          [attr.data-id]="r.ws.id"
          [attr.aria-selected]="active() === i"
          [attr.aria-label]="r.label"
          [class.active]="active() === i && !drag()"
          [class.gone]="drag()?.id === r.ws.id"
          [class.before]="drag()?.line?.id === r.ws.id && !drag()!.line!.after"
          [class.after]="drag()?.line?.id === r.ws.id && drag()!.line!.after"
          (pointerdown)="press($event, r.ws, i)"
        >
          <ng-container [ngTemplateOutlet]="body" [ngTemplateOutletContext]="{ $implicit: r }" />
        </div>
      }
    </div>
    @if (lifted(); as r) {
      <div class="row lift" aria-hidden="true" [style.top.px]="drag()!.top">
        <ng-container [ngTemplateOutlet]="body" [ngTemplateOutletContext]="{ $implicit: r }" />
      </div>
    }
    <ng-template #body let-r>
      <span class="grip" aria-hidden="true">
        @if (r.movable) {
          <svg width="12" height="14" viewBox="0 0 12 14" fill="currentColor"><circle cx="4" cy="3" r="1.1"/><circle cx="8" cy="3" r="1.1"/><circle cx="4" cy="7" r="1.1"/><circle cx="8" cy="7" r="1.1"/><circle cx="4" cy="11" r="1.1"/><circle cx="8" cy="11" r="1.1"/></svg>
        }
      </span>
      <span class="tile" [style.--tint]="r.colour" aria-hidden="true">
        @if (r.ws.isHome) {
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 11.5 12 4l9 7.5"/><path d="M5.5 10v9.5h13V10"/><path d="M10 19.5v-5h4v5"/></svg>
        } @else { {{ r.initials }} }
      </span>
      <span class="text">
        <span class="title"><span class="name">{{ r.ws.name }}</span>@if (r.ws.id === selectedId()) { <span class="cur">current</span> }</span>
        <span class="path mono">{{ r.path }}</span>
      </span>
      @if (r.hint) { <span class="hint mono" aria-hidden="true">{{ r.hint }}</span> }
    </ng-template>
  `,
  styles: `
    :host { position: relative; display: flex; flex-direction: column; min-height: 0; user-select: none; -webkit-user-select: none; }
    .top { flex: none; display: flex; align-items: center; justify-content: space-between; padding: 12px 16px 2px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); }
    button { font: inherit; color: var(--text-2); background: none; border: 0; padding: 2px 6px; margin: -2px -6px; border-radius: 6px; cursor: default; }
    button:hover { background: var(--button-hover); color: var(--text); }
    .list { min-height: 0; overflow: hidden auto; padding: 6px; outline: none; }
    .head { padding: 10px 10px 4px; font-size: calc(11px * var(--text-scale, 1)); font-weight: 500; color: var(--text-3); }
    .row { position: relative; display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 0 8px; border-radius: 8px; color: var(--text-2); touch-action: none; }
    .row.active { background: var(--selected); }
    .row.active .name, .lift .name { color: var(--text); }
    .row.gone > * { opacity: 0.35; }
    .row.before::before, .row.after::before { content: ''; position: absolute; z-index: 2; left: 8px; right: 8px; top: -1px; height: 2px; border-radius: 2px; background: var(--accent); }
    .row.after::before { top: auto; bottom: -1px; }
    .row.lift { position: absolute; z-index: 1; left: 14px; right: -8px; background: var(--hover-strong); box-shadow: var(--shadow-pop); pointer-events: none; }
    .grip { flex: none; display: grid; place-items: center; width: 12px; margin-right: -2px; color: var(--text-3); }
    .tile {
      flex: none; display: grid; place-items: center; width: 26px; height: 26px; border-radius: 7px;
      background: color-mix(in srgb, var(--tint) 13%, var(--sidebar-bg)); color: color-mix(in oklab, var(--tint) var(--ident-strength), var(--text));
      font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; letter-spacing: 0.02em;
      box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--tint) 18%, transparent);
    }
    .text { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 1px; }
    .title { display: flex; align-items: baseline; gap: 6px; min-width: 0; }
    .name, .path { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .name { font-size: calc(13px * var(--text-scale, 1)); font-weight: 500; }
    .cur { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .path { font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .hint { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
  `,
  imports: [NgTemplateOutlet],
})
export class WorkspaceOrderComponent {
  readonly workspaces = input.required<WorkspaceDto[]>();
  readonly selectedId = input<string | null>(null);
  readonly remotes = input<RemoteChip[]>([]);
  /** One machine's workspace ids in their new order. */
  readonly reorder = output<string[]>();
  readonly done = output<void>();

  protected readonly active = signal(0);
  protected readonly drag = signal<Drag | null>(null);

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly listRef = viewChild.required<ElementRef<HTMLElement>>('list');
  private stop?: () => void;

  protected readonly rows = computed(() => {
    const list = this.workspaces();
    const remotes = this.remotes();
    const machine = (w: WorkspaceDto) => remotes.find((r) => r.id === w.connectionId)?.name ?? 'This computer';
    const grouped = list.some((w) => machine(w) !== 'This computer');
    return list.map((ws, i) => {
      const peers = movable(list, ws.id);
      const at = peers.indexOf(ws);
      return {
        ws,
        head: grouped && (i === 0 || machine(list[i - 1]) !== machine(ws)) ? machine(ws) : null,
        movable: peers.length > 1,
        initials: initials(ws.name),
        colour: ws.isHome ? 'var(--ident-home)' : tileColour(ws.id),
        path: tildePath(ws.path),
        hint: i < 9 ? `⌥⌘${i + 1}` : null,
        label: at < 0 ? `${ws.name}, always first` : `${ws.name}, ${at + 1} of ${peers.length}`,
      };
    });
  });
  protected readonly lifted = computed(() => {
    const id = this.drag()?.id;
    return id ? (this.rows().find((r) => r.ws.id === id) ?? null) : null;
  });

  constructor() {
    afterNextRender(() => {
      this.active.set(Math.max(0, this.workspaces().findIndex((w) => w.id === this.selectedId())));
      this.listRef().nativeElement.focus({ preventScroll: true });
    });
    afterRenderEffect(() => {
      const i = this.active();
      this.listRef().nativeElement.querySelector(`#wo-${i}`)?.scrollIntoView?.({ block: 'nearest' });
    });
    inject(DestroyRef).onDestroy(() => this.stop?.());
  }

  protected onKeydown(e: KeyboardEvent): void {
    if (e.metaKey || e.ctrlKey) return;
    const n = this.rows().length;
    const step = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0;
    if (step && e.altKey) {
      const ws = this.rows()[this.active()]?.ws;
      const ids = ws && movedBy(this.workspaces(), ws.id, step);
      if (ids) this.commit(ws.id, ids);
    } else if (step) this.active.update((i) => (i + step + n) % n);
    else if (e.key === 'Home') this.active.set(0);
    else if (e.key === 'End') this.active.set(n - 1);
    else if (e.key === 'Escape' || e.key === 'Enter') this.done.emit();
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  /** Send the new order and keep the highlight on the workspace that moved. */
  private commit(id: string, ids: string[]): void {
    const at = applyOrder(this.workspaces(), ids).findIndex((w) => w.id === id);
    this.reorder.emit(ids);
    this.active.set(at);
  }

  protected press(e: PointerEvent, ws: WorkspaceDto, i: number): void {
    if (e.button !== 0) return;
    this.stop?.();
    this.active.set(i);
    if (movable(this.workspaces(), ws.id).length < 2) return;
    const x0 = e.clientX;
    const y0 = e.clientY;
    let y = y0;
    const grab = y0 - (e.currentTarget as HTMLElement).getBoundingClientRect().top;
    let frame = 0;

    const update = () => this.drag.set(this.at(ws.id, y, grab));
    // Held near an edge of a long list: keep scrolling, and the drop line with it.
    const scroll = () => {
      const el = this.listRef().nativeElement;
      const box = el.getBoundingClientRect();
      const by = y < box.top + EDGE ? -6 : y > box.bottom - EDGE ? 6 : 0;
      const was = el.scrollTop;
      if (by) el.scrollTop += by;
      if (el.scrollTop !== was) update();
      frame = requestAnimationFrame(scroll);
    };
    const move = (m: PointerEvent) => {
      if (!this.drag() && Math.hypot(m.clientX - x0, m.clientY - y0) < THRESHOLD) return;
      y = m.clientY;
      if (!frame) frame = requestAnimationFrame(scroll);
      update();
    };
    const up = () => {
      const d = this.drag();
      this.stop?.();
      const ids = d && movedTo(this.workspaces(), d.id, d.to);
      if (ids) this.commit(d.id, ids);
    };
    const cancel = () => this.stop?.();
    const key = (k: KeyboardEvent) => {
      if (k.key !== 'Escape' || !this.drag()) return;
      // Only the drag takes this Escape: the menu stays open.
      k.preventDefault();
      k.stopPropagation();
      cancel();
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', cancel);
    window.addEventListener('blur', cancel);
    window.addEventListener('keydown', key, true);
    this.stop = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', cancel);
      window.removeEventListener('blur', cancel);
      window.removeEventListener('keydown', key, true);
      cancelAnimationFrame(frame);
      this.drag.set(null);
      this.stop = undefined;
    };
  }

  /** The drag with the pointer at `y`: which gap among its machine's rows it is nearest. */
  private at(id: string, y: number, grab: number): Drag {
    const ids = movable(this.workspaces(), id).map((w) => w.id);
    const els = Array.from(this.listRef().nativeElement.querySelectorAll<HTMLElement>('.row'));
    const gap = ids.filter((p) => {
      const box = els.find((el) => el.dataset['id'] === p)?.getBoundingClientRect();
      return !!box && box.top + box.height / 2 < y;
    }).length;
    const from = ids.indexOf(id);
    const still = gap === from || gap === from + 1;
    return {
      id,
      top: y - grab - this.host.nativeElement.getBoundingClientRect().top,
      to: gap > from ? gap - 1 : gap,
      line: still ? null : gap < ids.length ? { id: ids[gap], after: false } : { id: ids[gap - 1], after: true },
    };
  }
}
