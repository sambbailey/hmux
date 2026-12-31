import { ChangeDetectionStrategy, Component, computed, effect, ElementRef, inject, input, output, untracked, viewChild } from '@angular/core';
import type { ReviewMark } from './acp-subagents';
import type { AgentDto, SimTabDto, TabDto, TeammateDto } from './api.service';
import { BgTasks } from './bg-tasks';
import { TabIconComponent } from './tab-icon.component';
import { NEW_TICKET } from './board/ticket-tabs.service';
import { BurnerAnchorDirective } from './burner-popup';
import { BurnerRowComponent } from './burner-row.component';
import type { Burner } from './burners';
import { ClaudeMarkComponent } from './claude-mark.component';
import { HeatService } from './heat.service';
import { jobFromName, jobOf, mateDot } from './mate/job';
import { lookOf } from './mate/looks';
import { MateIconComponent } from './mate/mate-icon.component';
import { PaneLoading } from './pane-loading.service';
import { SimStore } from './sim/sim-store';
import { claudeLike } from './status';
import { TermLinks } from './term-link/term-link-store';

export const MAX_NAME = 80;

/** What a tab asks the app about its agent or simulator. */
export interface TabHost {
  /** Its state in words, for a screen reader. */
  statusText(a: AgentDto): string;
  /** How long it has worked ("3:05"); null unless it is at work. */
  elapsed(a: AgentDto): string | null;
  /** Its ticket's checks ("queued 2:10", "checks 3:05"); null when it has none. */
  checks(a: AgentDto): string | null;
  /** How long a quiet one has been silent ("9m"); null unless quiet. */
  quiet(a: AgentDto): string | null;
  /** When the limit it waits for lifts ("16:10"). */
  limitResets(a: AgentDto): string | null;
  /** Its working subagents that have no tab. */
  burners(a: AgentDto): Burner[];
  /** Its finished ones that are still listed. */
  finished(a: AgentDto): number;
  /** What its ticket's reviewer is doing. */
  review(a: AgentDto): ReviewMark | null;
  renaming(a: AgentDto): boolean;
  /** null: as it was. */
  rename(a: AgentDto, name: string | null): void;
  simState(s: SimTabDto): string;
  simTablet(s: SimTabDto): boolean;
  /** What the label beside a collapsed tab says after its name. */
  railState(t: TabDto): { state: string; stopped: boolean };
}

/** The tab an event is about, for the label beside a collapsed one. Null over its burners (they open their own list) and for a click's focus. */
export function labelledTab(e: Event): HTMLElement | null {
  const at = e.target as Element;
  if (at.closest('hmx-burner-row') || (e.type === 'focusin' && !at.matches(':focus-visible'))) return null;
  return e.currentTarget as HTMLElement;
}

/**
 * One tab in a sidebar, open or collapsed: an agent or terminal, a teammate, a simulator or a ticket.
 * The workspace's sidebar and Overview both draw their tabs with it, so a change here shows in both.
 * Clicks, drags and menus are the list's: they bubble from the element itself.
 */
@Component({
  selector: 'hmx-side-tab',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [BurnerAnchorDirective, BurnerRowComponent, ClaudeMarkComponent, MateIconComponent, TabIconComponent],
  host: {
    class: 'tab', role: 'presentation',
    '[class.rail]': 'rail()', '[class.tight]': 'tight()', '[class.selected]': 'selected()', '[class.editing]': 'editing()', '[class.with-burners]': '!!burners().length',
    '[class.mate]': 'under() || !!mate()', '[class.sub]': 'under()', '[class.reviewer]': 'under() && !!agent()?.reviewOf', '[class.sim-tab]': '!!sim()', '[class.off]': "simState() === 'off'", '[class.ticket-tab]': 'ticket() !== null',
    '[attr.data-status]': 'agent()?.status ?? mate()?.status',
  },
  template: `
    @if (character(); as c) {
      <hmx-mate-icon [job]="c.job" [look]="c.look" [dot]="c.dot" />
    } @else if (under()) {
      <span class="mate-dot" [attr.data-status]="agent()?.status" aria-hidden="true"></span>
    } @else {
      <hmx-tab-icon [agent]="agent()" [connecting]="!!agent() && paneLoading.ids().has(agent()!.id)" [heat]="agent() ? heats.tabHeat(agent()!) : null"
        [sim]="sim()" [tablet]="!!sim() && host().simTablet(sim()!)" [ticket]="ticket()" [workspace]="workspace()" [review]="review()" />
    }
    @if (editing()) {
      <input #box class="rename" aria-label="Agent name" [value]="before()" [attr.maxlength]="maxName" (click)="$event.stopPropagation()" (dblclick)="$event.stopPropagation()"
        (keydown.enter)="done(box.value)" (keydown.escape)="host().rename(agent()!, null)" (blur)="done(box.value)" />
    } @else {
      <button type="button" class="tab-btn" role="tab" [attr.data-agent]="agent()?.id" [attr.aria-selected]="selected()">
        @if (ticketName(); as t) { <span class="tid mono">{{ t.id }}</span><span class="name">{{ t.title }}</span> } @else { <span class="name">{{ name() }}</span> }
        @if (spoken(); as t) { <span class="sr">{{ t }}</span> }
      </button>
    }
    @if (burners().length || finished()) {
      <hmx-burner-row [burners]="burners()" [rail]="rail()" [finished]="finished()" [hmxBurnerAnchor]="agent()!.id" />
    }
    @if (!editing()) {
      @if (tasks(); as n) {
        <span class="meta sub-badge bg-badge mono" [title]="n + ' background ' + (n === 1 ? 'task' : 'tasks') + ' running'" aria-hidden="true"><svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><path d="M3 4.5l3.5 3.5L3 11.5M8.5 12H13"/></svg>{{ n }}</span>
      }
      @if (asks()) {
        <span class="meta pill" aria-hidden="true">!</span>
      } @else if (time(); as t) {
        <span class="meta elapsed mono" [class.until]="t.kind === 'until'" [class.quiet]="t.kind === 'quiet'" [class.review-elapsed]="under()" aria-hidden="true">@if (t.kind === 'until') {<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>}{{ t.text }}</span>
      } @else if (agent()?.server) {
        <span class="meta ssh mono" aria-hidden="true">ssh</span>
      } @else if (mate()?.done) {
        <svg class="meta check" aria-hidden="true" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5 10 17 19 7"></path></svg>
      }
      @if (user()) { <span class="meta by" aria-hidden="true"><hmx-claude-mark [size]="rail() ? 9 : 12" /></span> }
      @if (!under() && agent()?.runName) {
        <button type="button" class="restart" [class.ended]="ended()" tabindex="-1" [attr.aria-label]="(ended() ? 'Run again: ' : 'Restart ') + name()" [title]="ended() ? 'Run again' : 'Restart'" (click)="$event.stopPropagation(); restart.emit()" (dblclick)="$event.stopPropagation()">
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20 12a8 8 0 1 1-2.6-5.9"></path><path d="M20 4v5h-5"></path></svg>
        </button>
      }
      @if (closing(); as c) {
        <button type="button" class="close" tabindex="-1" [attr.aria-label]="c.label" [title]="c.title" (click)="$event.stopPropagation(); remove.emit()" (dblclick)="$event.stopPropagation()">
          <svg width="8" height="8" viewBox="0 0 8 8" aria-hidden="true"><path d="M1 1l6 6M7 1L1 7" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>
        </button>
      }
    }
  `,
  styles: `
    /* A list may set its tabs in (--tab-in), part icon and name (--tab-gap) and say what fill they lie on (--tab-ground). */
    :host {
      --icon-cut: var(--tab-ground, var(--sidebar-bg));
      position: relative; flex: none; box-sizing: border-box; min-width: 0; display: flex; align-items: center; gap: var(--tab-gap, 8px);
      min-height: 32px; padding: 0 30px 0 calc(12px + var(--tab-in, 0px)); border-radius: 8px; color: var(--text-2); font-size: calc(13px * var(--text-scale, 1));
      transition: background-color 120ms var(--ease), color 120ms var(--ease);
    }
    :host(:hover) { --icon-cut: var(--hover); background: var(--hover); color: var(--text); }
    :host(.marked) { --icon-cut: var(--hover-strong); background: var(--hover-strong); color: var(--text); }
    :host(.selected) { --icon-cut: var(--selected); background: var(--selected); color: var(--text); }
    :host([data-status='needs_you']) { color: var(--text); }
    :host([data-status='needs_you']:not(.selected)) { --icon-cut: var(--needs-you-bg); background: var(--needs-you-bg); }
    :host(:has(.tab-btn:focus-visible)) { outline: 2px solid var(--accent); outline-offset: -1px; }
    :host(:has(> .restart)) { padding-right: 58px; }
    :host(.editing) { padding-right: 12px; }
    :host(.mate) { min-height: 28px; padding: 0 12px 0 calc(26px + var(--tab-in, 0px)); }
    /* A teammate's row holds its character. A reviewer's stays as it was. */
    :host(.mate:not(.reviewer):not(.rail)) { min-height: 36px; padding-left: calc(12px + var(--tab-in, 0px)); gap: 10px; }
    button { font: inherit; color: inherit; cursor: default; }
    .tab-btn { flex: 1 1 auto; min-width: 0; height: 100%; padding: 0; border: 0; background: none; outline: none; display: flex; align-items: center; text-align: left; }
    .name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .tid { flex: none; margin-right: 6px; color: var(--text-3); font-size: calc(11.5px * var(--text-scale, 1)); }
    .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
    .meta { flex: none; }
    .elapsed, .sub-badge, .ssh { font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); font-variant-numeric: tabular-nums; }
    .elapsed.quiet { color: var(--st-needs-you); }
    .elapsed.until { display: inline-flex; align-items: center; gap: 4px; }
    .bg-badge { display: inline-flex; align-items: center; gap: 3px; }
    .check { color: var(--st-done); }
    .by { display: inline-flex; margin-left: auto; }
    :host(.sim-tab.off) .name { color: var(--text-3); }
    .mate-dot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: var(--icon-dim); opacity: 0.55; }
    .mate-dot[data-status='running'] { opacity: 1; animation: mate-pulse 1.8s ease-in-out infinite; }
    /* The time stands at the edge; the × takes its place while the tab is pointed at. */
    :host(.tight:not(.rail)) { padding-right: 10px; }
    :host(.tight:hover:has(> .close)) :is(.elapsed, .pill, .ssh) { visibility: hidden; }
    /* × and a command's ⟳ lie over the tab's right end while it is pointed at, on its own fill. */
    .close, .restart {
      position: absolute; top: 50%; right: 6px; translate: 0 -50%; display: grid; place-items: center; width: 18px; height: 18px; padding: 0;
      border: 0; border-radius: 5px; background: var(--icon-cut); color: var(--text-3); box-shadow: -8px 0 8px var(--icon-cut);
      opacity: 0; transition: opacity 120ms var(--ease), background-color 120ms var(--ease), color 120ms var(--ease);
    }
    /* Above the ×, whose fade would blur it. */
    .restart { z-index: 1; right: 26px; }
    :host(:hover) :is(.close, .restart), .restart.ended { opacity: 1; }
    :is(.close, .restart):hover { background: var(--hover-strong); color: var(--text); }
    .rename {
      flex: 1; min-width: 0; width: 140px; box-sizing: border-box; margin: 0 -4px; padding: 2px 4px; border: 1px solid var(--field-border); border-radius: 4px; outline: none;
      background: var(--pop-bg); color: var(--text); font: inherit; user-select: text; -webkit-user-select: text;
    }
    .rename:focus { border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    /* Collapsed: the icon alone, its burners centred under it. The button covers it unseen, so the keyboard still gets there. */
    :host(.rail) { justify-content: center; min-height: 36px; padding: 0; gap: 0; }
    :host(.rail.with-burners) { flex-direction: column; row-gap: 7px; padding: 9px 0; }
    :host(.rail.reviewer) { display: none; }
    :host(.rail) .tab-btn { position: absolute; inset: 0; height: auto; opacity: 0; }
    :host(.rail) hmx-burner-row { position: relative; }
    :host(.rail) :is(.elapsed, .sub-badge, .ssh, .restart) { display: none; }
    :host(.rail) .pill { position: absolute; top: 2px; right: 1px; min-width: 14px; padding: 0 3px; font-size: 9px; line-height: 14px; }
    :host(.rail:hover) .pill { opacity: 0; }
    :host(.rail) .by { position: absolute; right: 4px; bottom: 3px; }
    :host(.rail.sim-tab.off) hmx-tab-icon { opacity: 0.55; }
    :host(.rail) .close { top: 1px; right: 1px; translate: none; width: 15px; height: 15px; border-radius: 50%; background: var(--surface); box-shadow: 0 0 0 1px var(--border); }
    :host(.rail) .close svg { width: 7px; height: 7px; }
    :host(.rail) .rename {
      position: absolute; z-index: 1; left: calc(100% + 10px); top: 50%; transform: translateY(-50%); width: 200px; margin: 0; padding: 6px 10px; border-radius: 8px;
      background: var(--pop-bg); border-color: var(--focus-border); box-shadow: var(--shadow-pop);
    }
    @media (prefers-reduced-motion: reduce) { :host, .close, .restart { transition: none; } .mate-dot[data-status='running'] { animation: none; } }
  `,
})
export class SideTabComponent {
  /** One of these four. */
  readonly agent = input<AgentDto | null>(null);
  readonly sim = input<SimTabDto | null>(null);
  readonly ticket = input<number | null>(null);
  readonly mate = input<TeammateDto | null>(null);
  /** As shown; a ticket's starts with its number. */
  readonly name = input.required<string>();
  readonly host = input.required<TabHost>();
  /** An agent with a tab under its lead's. */
  readonly under = input(false);
  readonly rail = input(false);
  /** Its time at the very edge, in line with the list's own figures. */
  readonly tight = input(false);
  readonly selected = input(false);
  /** The id of the workspace a ticket's tab is in. */
  readonly workspace = input<string | null>(null);

  readonly remove = output<void>();
  readonly restart = output<void>();

  private readonly bg = inject(BgTasks);
  private readonly sims = inject(SimStore);
  private readonly links = inject(TermLinks);
  protected readonly heats = inject(HeatService);
  protected readonly paneLoading = inject(PaneLoading);
  protected readonly maxName = MAX_NAME;
  private readonly box = viewChild<ElementRef<HTMLInputElement>>('box');

  /** An agent or terminal at the top of the list. */
  private readonly lead = computed(() => (this.under() ? null : this.agent()));
  private readonly claude = computed(() => {
    const a = this.lead();
    return a && claudeLike(a) ? a : null;
  });
  protected readonly editing = computed(() => !!this.agent() && this.host().renaming(this.agent()!));
  /** Its name when the edit began: a title that comes in meanwhile does not undo what was typed. */
  protected readonly before = computed(() => (this.editing() ? untracked(this.name) : ''));
  protected done(name: string): void {
    this.host().rename(this.agent()!, name.trim() === this.before() ? null : name);
  }
  protected readonly burners = computed(() => (this.lead() ? this.host().burners(this.lead()!) : []));
  protected readonly finished = computed(() => (this.lead() ? this.host().finished(this.lead()!) : 0));
  /** Collapsed, reviewers have no row: their agent's icon has a second dot. */
  protected readonly review = computed(() => (this.rail() && this.lead() ? this.host().review(this.lead()!) : null));
  protected readonly tasks = computed(() => (this.claude() ? this.bg.running(this.claude()!.id) : 0));
  protected readonly asks = computed(() => (this.under() ? this.agent() : this.claude())?.status === 'needs_you');
  protected readonly ended = computed(() => !!this.agent()?.runName && this.agent()!.status === 'stopped');
  protected readonly simState = computed(() => (this.sim() ? this.host().simState(this.sim()!) : null));
  /** The agent that is using this simulator or terminal. */
  protected readonly user = computed(() => {
    const [sim, a] = [this.sim(), this.lead()];
    return sim ? this.sims.agentOn(sim.udid) : a ? this.links.agentOn(a.id) : null;
  });
  /** A teammate's pixel character: a Claude tab's (under its lead, and no review) or a terminal team's. */
  protected readonly character = computed(() => {
    const [a, m] = [this.agent(), this.mate()];
    if (m) return { job: jobFromName(m.name), look: lookOf({ name: m.name }), dot: m.done ? ('idle' as const) : mateDot(m.status) };
    return a && this.under() && !a.reviewOf ? { job: jobOf(a), look: lookOf(a), dot: mateDot(a.status) } : null;
  });

  protected readonly time = computed<{ kind: 'until' | 'quiet' | 'run' | 'off'; text: string } | null>(() => {
    if (this.simState() === 'off') return { kind: 'off', text: 'off' };
    const host = this.host();
    const a = this.claude() ?? (this.agent()?.reviewOf ? this.agent() : null);
    if (!a) return null;
    const checks = host.checks(a);
    if (checks) return { kind: 'run', text: checks };
    const until = a.status === 'running' && !this.under() ? host.limitResets(a) : null;
    if (until) return { kind: 'until', text: until };
    const quiet = this.under() ? null : host.quiet(a);
    if (quiet) return { kind: 'quiet', text: `quiet ${quiet}` };
    const run = host.elapsed(a);
    return run ? { kind: 'run', text: run } : null;
  });

  protected readonly spoken = computed(() => {
    const [a, m, user] = [this.agent(), this.mate(), this.user()];
    const uses = user ? `${user} is using it` : null;
    return a ? [this.host().statusText(a), uses].filter(Boolean).join(' · ') : m ? (m.done ? 'finished' : m.status) : uses;
  });

  protected readonly ticketName = computed(() => {
    const [of, name] = [this.lead()?.ticketOf, this.name()];
    // Renamed, it still says which ticket it is on.
    if (of) return { id: of, title: name.startsWith(`${of} `) ? name.slice(of.length + 1) : name };
    const m = this.ticket() === null ? null : /^(T-\d+(?:\.\d+)?) ?(.*)$/s.exec(name);
    return m && { id: m[1], title: m[2] };
  });

  protected readonly closing = computed(() => {
    const [a, id, name] = [this.agent(), this.ticket(), this.name()];
    if (id !== null) return { label: id === NEW_TICKET ? 'Close new ticket' : `Close ${this.ticketName()?.id ?? `T-${id}`}`, title: 'Close tab' };
    if (this.sim()) return { label: `Close ${name}`, title: 'Close tab (the simulator keeps running)' };
    if (!a || a.reviewOf) return null;
    return this.under() ? { label: `Close ${name}`, title: 'Close tab (the teammate keeps its conversation)' } : { label: `Remove ${name}`, title: 'Remove agent' };
  });

  constructor() {
    effect(() => {
      const box = this.box()?.nativeElement;
      box?.focus();
      box?.select();
    });
  }
}
