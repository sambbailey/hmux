import { ChangeDetectionStrategy, Component, computed, input, output, signal } from '@angular/core';
import type { AgentDto } from './api.service';
import { isRunning } from './rail';
import { RailLabel, RailLabelComponent } from './rail-label.component';
import { ServerIconComponent } from './server-icon.component';

export interface MachineCounts {
  needs: number;
  quiet: number;
  working: number;
  done: number;
}

/** What the tabs' agents are doing; a quiet one counts as quiet, not running. */
export function machineCounts(agents: AgentDto[], quiet: (a: AgentDto) => boolean = () => false): MachineCounts {
  const n = { needs: 0, quiet: 0, working: 0, done: 0 };
  for (const a of agents) {
    if (a.planOf) continue;
    if (a.status === 'needs_you') n.needs++;
    else if (quiet(a)) n.quiet++;
    else if (isRunning(a)) n.working++;
    else if (a.status === 'done') n.done++;
  }
  return n;
}

const WORDS = { needs: 'need you', quiet: 'quiet', working: 'running', done: 'done' } as const;
const KINDS = ['needs', 'quiet', 'working', 'done'] as const;

/** The state to show when there is room for one mark. */
export function urgentMark(c: MachineCounts): string | null {
  const k = KINDS.find((k) => c[k]);
  return k === 'needs' ? 'needs_you' : (k ?? null);
}

export function countWords(c: MachineCounts): string[] {
  return KINDS.filter((k) => c[k]).map((k) => `${c[k]} ${k === 'needs' && c[k] === 1 ? 'needs you' : WORDS[k]}`);
}

/**
 * The heading of a linked remote's section, in the workspace's sidebar and in
 * Overview, open and collapsed (docs/design/devbox-busy-mock.html). The + menu
 * is projected: it stands in the counts' place while the heading is pointed at.
 */
@Component({
  selector: 'hmx-machine-head',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [RailLabelComponent, ServerIconComponent],
  host: { '[class.rail]': 'rail()', '[class.sub]': 'sub()', '[class.folded]': 'folded()', '[class.offline]': 'offline()' },
  template: `
    <button type="button" class="head" [attr.aria-expanded]="!folded()" [attr.aria-label]="label()" (click)="toggle.emit()"
      (pointerenter)="point($event)" (pointerleave)="pointed.set(null)" (focus)="point($event)" (blur)="pointed.set(null)" (pointerdown)="pointed.set(null)">
      <hmx-server-icon [size]="rail() ? 14 : 15" />
      @if (rail()) {
        @if (folded() && !offline() && urgent(); as m) { <i class="hmx-mark" [attr.data-mark]="m"></i> }
      } @else {
        <span class="name">{{ name() }}</span>
        <svg class="chev" aria-hidden="true" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>
        <span class="sp"></span>
        @if (offline()) {
          <span class="count">offline</span>
        } @else {
          @for (k of kinds; track k) {
            @if (counts()[k]; as n) {
              <span class="count mono" [class.needs]="k === 'needs'" aria-hidden="true">
                @if (k === 'done') { <svg class="tick" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg> }
                @else { <i class="hmx-mark" [attr.data-mark]="k === 'needs' ? 'needs_you' : k"></i> }{{ n }}
              </span>
            }
          }
        }
      }
    </button>
    @if (rail() && tip(); as l) { <hmx-rail-label [label]="l" /> }
    @if (!rail() && !offline()) { <span class="acts"><ng-content /></span> }
  `,
  styles: `
    :host { position: relative; display: block; flex: none; }
    .head { width: 100%; height: 32px; box-sizing: border-box; padding: 0 10px 0 var(--head-in, 9px); display: flex; align-items: center; gap: 9px; border: 0; border-radius: 8px; background: transparent; color: var(--text); font: inherit; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; text-align: left; cursor: default; }
    :host(.sub) .head { padding-left: 28px; font-size: calc(12.5px * var(--text-scale, 1)); font-weight: 500; color: var(--text-2); }
    :host(:not(.rail):hover) .head, :host(:has(.acts [aria-expanded='true'])) .head { background: var(--head-hover, var(--hover)); }
    .head:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    hmx-server-icon { flex: none; width: 16px; justify-content: center; color: var(--text-3); }
    .name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .chev { flex: none; margin-left: -3px; color: var(--text-3); transition: transform 140ms var(--ease); }
    :host(.folded) .chev { transform: rotate(-90deg); }
    .sp { flex: 1; }
    .count { flex: none; display: flex; align-items: center; gap: 5px; font-size: calc(11.5px * var(--text-scale, 1)); font-weight: 400; color: var(--text-2); }
    .count.needs { color: var(--st-needs-you); }
    .count .hmx-mark { animation: none; }
    .hmx-mark[data-mark='needs_you'] { background: var(--st-needs-you); }
    .tick { color: var(--st-done); }
    .acts { position: absolute; top: 1px; right: 4px; display: flex; align-items: center; opacity: 0; pointer-events: none; }
    :host(:hover) .acts, :host:has(.acts :focus-visible) .acts, :host:has(.acts [aria-expanded='true']) .acts { opacity: 1; pointer-events: auto; }
    :host(:hover) .head:has(+ .acts:not(:empty)) .count, :host:has(.acts :focus-visible) .count, :host:has(.acts [aria-expanded='true']) .count { visibility: hidden; }
    /* Collapsed: the server icon alone, leading its tray and staying in view while the tabs scroll. */
    :host(.rail) { position: sticky; top: 0; z-index: 2; width: 36px; border-radius: 8px; background: var(--rail-head-bg, var(--sidebar-bg)); }
    :host(.rail) .head { position: relative; height: 28px; padding: 0; justify-content: center; }
    :host(.rail) .head:hover { background: var(--head-hover, var(--hover-strong)); }
    :host(.rail) .head:hover hmx-server-icon { color: var(--text); }
    :host(.rail) .hmx-mark { position: absolute; right: 7px; bottom: 5px; box-shadow: 0 0 0 2px var(--rail-head-bg, var(--sidebar-bg)); }
    :host(.rail) .hmx-mark[data-mark='working'] { background: var(--brand-claude); }
    :host(.rail) .hmx-mark[data-mark='done'] { background: var(--st-done); }
    @media (prefers-reduced-motion: reduce) { .chev { transition: none; } }
  `,
})
export class MachineHeadComponent {
  readonly name = input.required<string>();
  readonly counts = input.required<MachineCounts>();
  readonly folded = input(false);
  readonly offline = input(false);
  readonly rail = input(false);
  /** Inside a workspace's group in Overview. */
  readonly sub = input(false);
  /** The workspace it is linked to, where the label should say so. */
  readonly of = input('');
  readonly toggle = output<void>();

  protected readonly kinds = KINDS;
  protected readonly urgent = computed(() => urgentMark(this.counts()));
  private readonly said = computed(() => [
    ...(this.of() ? [`linked to ${this.of()}`] : []),
    ...(this.offline() ? ['offline'] : countWords(this.counts())),
  ]);
  protected readonly label = computed(() => [this.name(), ...this.said()].join(', '));
  /** The heading while it is under the pointer or keyboard focus: collapsed, its name stands beside it. */
  protected readonly pointed = signal<HTMLElement | null>(null);
  protected readonly tip = computed<RailLabel | null>(() => {
    const tab = this.pointed();
    return tab && { tab, name: this.name(), state: this.said().join(' · '), stopped: false, hint: '' };
  });

  protected point(e: Event): void {
    const at = e.currentTarget as HTMLElement;
    if (e.type !== 'focus' || at.matches(':focus-visible')) this.pointed.set(at);
  }
}
