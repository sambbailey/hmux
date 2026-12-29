import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, input, output, signal, untracked, inject } from '@angular/core';
import { AgentIconComponent } from './agent-icon.component';
import { AgentDto } from './api.service';
import { PICKER_STYLES } from './picker-styles';

export interface MenuRow {
  id: string;
  label: string;
  description?: string;
  hint?: string;
  enabled: boolean;
  mono?: boolean;
  /** A folder or file (the `@` list): its icon, the folder it is in, and the part of the name to show in bold. */
  icon?: 'folder' | 'file';
  path?: string;
  match?: string;
  /** An agent (the `@` list): its icon, with `path` in words, not mono, and how long it has been in its state. */
  agent?: AgentDto;
  time?: string;
}

export interface MenuSection {
  heading?: string;
  rows: MenuRow[];
  /** Plain non-clickable line under the heading (e.g. the account line). */
  note?: string;
}

/**
 * Popover list of rows in sections, shared by the `/` command menu and the
 * `⋯` actions menu. The parent may forward keys through `move()` /
 * `pickActive()` (textarea keeps focus), or the menu handles its own keys
 * when focused. No wrap; disabled rows are skipped.
 */
@Component({
  selector: 'hmx-command-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [AgentIconComponent],
  template: `
    <div class="wrap" [class.plain]="!hasDetails()">
    <div
      class="hmx-pop panel"
      role="listbox"
      [id]="listId()"
      tabindex="-1"
      [attr.aria-label]="ariaLabel()"
      [attr.aria-activedescendant]="activeDomId()"
      [attr.aria-describedby]="detail() ? detailId() : null"
      (keydown)="onKey($event)"
    >
      @for (s of sections(); track $index) {
        <div class="section">
          @if (s.heading) {
            <div class="heading">{{ s.heading }}</div>
          }
          @if (s.note) {
            <div class="note">{{ s.note }}</div>
          }
          @for (r of s.rows; track r.id) {
            <button
              type="button"
              role="option"
              tabindex="-1"
              class="row"
              [id]="'hmx-cmd-' + r.id"
              [attr.data-id]="r.id"
              [class.active]="r.id === activeId()"
              [attr.aria-selected]="r.id === activeId()"
              [attr.aria-disabled]="!r.enabled"
              [disabled]="!r.enabled"
              (pointermove)="r.enabled && active.set(r.id)"
              (mousedown)="$event.preventDefault()"
              (click)="r.enabled && picked.emit(r.id)"
            >
              @if (r.icon || r.agent) {
                @if (r.agent) {
                  <hmx-agent-icon [agent]="r.agent" />
                } @else {
                <svg class="ic" [attr.data-kind]="r.icon" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path [attr.d]="r.icon === 'folder' ? 'M2 12.5v-9h4l1.5 2H14v7z' : 'M4 2h5l3 3v9H4zM9 2v3h3'" /></svg>
                }
                @let p = parts(r);
                <span class="name">{{ p[0] }}<b>{{ p[1] }}</b>{{ p[2] }}</span>
                @if (r.path) { <span class="path" [class.words]="r.agent">{{ r.path }}</span> }
                @if (r.time) { <span class="time">{{ r.time }}</span> }
              } @else {
                <span class="label" [class.mono]="r.mono">{{ r.label }}</span>
              }
            </button>
          }
        </div>
      }
      @if (empty()) {
        <div class="empty" role="status">{{ empty() }}</div>
      } @else if (hints().length) {
        <div class="hints" aria-hidden="true">
          @for (h of hints(); track h[0]) { <span><i>{{ h[0] }}</i>{{ h[1] }}</span> }
        </div>
      }
    </div>
    @if (detail(); as d) {
      <div class="hmx-pop card" [id]="detailId()">
        @if (d.description) {
          <div class="d-desc">{{ d.description }}</div>
        }
        @if (d.hint) {
          <div class="d-hint">{{ d.label }} {{ d.hint }}</div>
        }
      </div>
    }
    </div>
  `,
  styles: [
    PICKER_STYLES,
    `
    :host { display: block; position: relative; container-type: inline-size; }
    .wrap { display: flex; align-items: flex-start; gap: 8px; }
    .panel {
      position: static; flex: 0 1 auto; width: fit-content; min-width: min(200px, 100%); max-width: 50%;
      max-height: 50vh; overflow-y: auto; padding: 4px; outline: 0; box-sizing: border-box;
    }
    /* No row has details (the ⋯ menu): the list fills the menu, as before the card existed. */
    .wrap.plain .panel { width: 100%; max-width: 100%; }
    .heading { padding: 8px 10px 4px; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    .note { padding: 2px 10px 4px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .row { gap: 10px; }
    .label { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .ic { flex: none; color: var(--text-3); }
    .name { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text-2); }
    .name b { font-weight: 600; }
    .active .name { color: var(--text); }
    .path { flex: 1 1 0; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-family: var(--font-mono); font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .path.words { font-family: inherit; }
    .time { flex: none; margin-left: auto; padding-left: 10px; font-family: var(--font-mono); font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .row { --icon-cut: var(--pop-bg); }
    .row.active { --icon-cut: var(--row-active); }
    .empty { padding: 7px 10px; color: var(--text-3); overflow-wrap: anywhere; }
    .hints { position: sticky; bottom: -4px; display: flex; gap: 14px; margin: 4px 0 -4px; padding: 7px 10px; border-top: 1px solid var(--hairline); background: var(--pop-bg); font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); white-space: nowrap; }
    .hints i { margin-right: 4px; font-family: var(--font-mono); font-style: normal; color: var(--text-2); }
    .card {
      position: static; flex: 1 1 0; min-width: 0; max-height: 50vh; overflow-y: auto; padding: 10px 12px;
      line-height: 1.45; user-select: text; -webkit-user-select: text; overflow-wrap: anywhere;
    }
    .d-desc { color: var(--text); }
    .d-hint { margin-top: 6px; font-family: var(--mono, ui-monospace, monospace); font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .d-desc:first-child + .d-hint { margin-top: 8px; }
    .d-hint:first-child { margin-top: 0; }
    @container (max-width: 520px) {
      .wrap { flex-direction: column; }
      .panel { max-width: 100%; }
      .card { flex: none; width: 100%; max-height: 25vh; }
    }
  `,
  ],
})
export class CommandMenuComponent {
  readonly sections = input.required<MenuSection[]>();
  /** DOM id of the listbox, for `aria-controls` on a textarea that keeps focus. */
  readonly listId = input<string>('hmx-cmd-list');
  readonly ariaLabel = input<string>('Commands');
  /** Said in place of rows. */
  readonly empty = input<string>('');
  /** Keys shown under the rows: [key, what it does]. */
  readonly hints = input<[string, string][]>([]);
  readonly picked = output<string>();
  readonly closed = output<void>();

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly active = signal<string | null>(null);
  readonly activeId = this.active.asReadonly();
  /** DOM id of the active row, for `aria-activedescendant` on a textarea that keeps focus. */
  readonly activeDomId = computed(() => (this.active() ? 'hmx-cmd-' + this.active() : null));

  /** Row whose description/hint the card shows; null when it has neither. */
  protected readonly detail = computed(() => {
    const id = this.active();
    const r = id ? this.sections().flatMap((s) => s.rows).find((x) => x.id === id) : undefined;
    return r && (r.description || r.hint) ? r : null;
  });
  protected readonly detailId = computed(() => this.listId() + '-detail');
  /** Some row has a description or hint, so the list leaves room for the card. */
  protected readonly hasDetails = computed(() =>
    this.sections().some((s) => s.rows.some((r) => r.description || r.hint)),
  );

  constructor() {
    // Other rows: back to the first enabled one. The same rows with a new time or status keep the highlight.
    effect(() => {
      this.shape();
      untracked(() => this.reset());
    });
    // Keep the active row visible.
    effect(() => {
      const id = this.active();
      if (!id) return;
      queueMicrotask(() => this.host.nativeElement.querySelector(`[data-id="${CSS.escape(id)}"]`)?.scrollIntoView?.({ block: 'nearest' }));
    });
  }

  /** A name around its matched part. */
  protected parts(r: MenuRow): [string, string, string] {
    const i = r.match ? r.label.toLowerCase().indexOf(r.match.toLowerCase()) : -1;
    if (i < 0) return [r.label, '', ''];
    const end = i + r.match!.length;
    return [r.label.slice(0, i), r.label.slice(i, end), r.label.slice(end)];
  }

  private readonly shape = computed(() => JSON.stringify(this.sections().map((s) => s.rows.map((r) => [r.id, r.label, r.path && !r.agent ? r.path : '', r.enabled]))));

  private enabledIds(): string[] {
    return this.sections().flatMap((s) => s.rows.filter((r) => r.enabled).map((r) => r.id));
  }

  /** Focus the listbox so the menu handles its own keys. */
  focus(): void {
    this.host.nativeElement.querySelector<HTMLElement>('[role=listbox]')?.focus({ preventScroll: true });
  }

  reset(): void {
    this.active.set(this.enabledIds()[0] ?? null);
  }

  move(delta: 1 | -1): void {
    const ids = this.enabledIds();
    if (!ids.length) return;
    const i = ids.indexOf(this.active() ?? '');
    const next = i < 0 ? 0 : Math.min(ids.length - 1, Math.max(0, i + delta));
    this.active.set(ids[next]);
  }

  pickActive(): boolean {
    const id = this.active();
    if (!id) return false;
    this.picked.emit(id);
    return true;
  }

  onKey(e: KeyboardEvent): void {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      this.move(e.key === 'ArrowDown' ? 1 : -1);
    } else if (e.key === 'Enter') {
      e.preventDefault();
      this.pickActive();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      this.closed.emit();
    }
  }
}
