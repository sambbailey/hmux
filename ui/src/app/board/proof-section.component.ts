import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, output, signal, untracked, viewChild } from '@angular/core';
import { HmuxApi, ProofCriterionDto, ProofFindingDto, ProofResult, ProofViewDto } from '../api.service';
import { formatDuration } from '../elapsed';

const RESULTS: Record<ProofResult, { label: string; tone: string; mark: string }> = {
  proved: { label: 'Proved', tone: 'ok', mark: 'M3 7.5l2.8 2.8L11 4.5' },
  failed: { label: 'Failed', tone: 'bad', mark: 'M4 4l6 6M10 4l-6 6' },
  needs_you: { label: 'Needs you', tone: 'you', mark: 'M7 3.5v4.2M7 10.4v.1' },
  needs_mac: { label: 'Needs a Mac', tone: 'you', mark: 'M7 3.5v4.2M7 10.4v.1' },
};

const RULES: { rule: ProofFindingDto['rule']; name: string; clean: string }[] = [
  { rule: 'layout', name: 'Layout', clean: 'No new layout problems' },
  { rule: 'styles', name: 'Styles', clean: 'Only colours and sizes already in use' },
  { rule: 'tests', name: 'Tests', clean: 'No new test problems' },
  { rule: 'functions', name: 'Functions', clean: 'No new errors' },
];

const count = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;

/** `a-2-the-list.png` → `the list`. */
const caption = (file: string) => file.replace(/\.png$/, '').replace(/^[^-]+-(\d+-)?/, '').replace(/-/g, ' ');

/** What Proof found on a ticket: a row per criterion that opens in place, then the rules every ticket must pass. */
@Component({
  selector: 'hmx-proof-section',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (view(); as v) {
      <section>
        <div class="head">
          <h3>Proof</h3>
          @if (summary(); as s) { <span class="res" [class.bad]="v.outcome === 'failed'">{{ s }}</span> }
          <span class="sp"></span>
          <span class="mono meta">{{ v.sha.slice(0, 7) }} · {{ took() }}</span>
        </div>
        @if (v.reason) { <div class="reason">{{ v.reason }}</div> }
        @if (v.outcome !== 'nothing_to_run') {
          @for (c of v.criteria; track $index; let i = $index) {
            <button type="button" class="crit" [attr.aria-expanded]="open() === i" (click)="toggle(i)">
              <svg [attr.class]="'ico ' + results[c.result].tone" viewBox="0 0 14 14" aria-hidden="true"><path [attr.d]="results[c.result].mark" /></svg>
              <span class="what">{{ c.text }}@if (c.ownReading) { <span class="meta"> Read from the description</span> }</span>
              <span class="res" [class]="results[c.result].tone">{{ results[c.result].label }}</span>
            </button>
            @if (open() === i) {
              <div class="ev">
                <p>@if (c.expected) { Expected: {{ c.expected }} Seen: {{ c.saw }} } @else { {{ c.saw }} }</p>
                @if (c.shots.length) { <div class="shots">@for (s of c.shots; track s) { <figure>
                  <button type="button" class="hmx-ask-pic" [attr.aria-label]="'Show ' + caption(s) + ' full size'" (click)="shown.set(s)">
                    @if (pictures()[s]; as src) { <img [src]="src" [alt]="caption(s)" /> }
                    @else if (pictures()[s] === '') { <span>Picture deleted after 30 days</span> }
                  </button>
                  <figcaption>{{ caption(s) }}</figcaption>
                </figure> }</div> }
                <div class="links">
                  @if (c.result === 'needs_you' || c.result === 'needs_mac') {
                    <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="followUp(c)">Follow up…</button>
                    @if (c.lookedMs === null) {
                      <button type="button" class="hmx-gbtn primary" [disabled]="busy()" (click)="looksRight(i)">Looks right</button>
                    } @else { <span class="meta">Looked</span> }
                  } @else {
                    @if (c.script) { <button type="button" class="hmx-gbtn" [attr.aria-expanded]="text() === 'script'" (click)="unfold('script')">Script</button> }
                    @if (c.output) { <button type="button" class="hmx-gbtn" [attr.aria-expanded]="text() === 'output'" (click)="unfold('output')">Output</button> }
                  }
                </div>
                @if (text(); as t) { <pre class="mono">{{ t === 'script' ? c.script : c.output }}</pre> }
              </div>
            }
          }
          <h3 class="rules-h">Rules every ticket must pass</h3>
          <div class="rules">
            @for (r of rules(); track r.rule) {
              @if (r.found.length) {
                <button type="button" class="rule" [attr.aria-expanded]="openRule() === r.rule" (click)="openRule.set(openRule() === r.rule ? null : r.rule)">
                  <span class="n">{{ r.name }}</span><span class="d">{{ r.line }}</span><span class="res bad">Failed</span>
                </button>
              } @else {
                <div class="rule"><span class="n">{{ r.name }}</span><span class="d">{{ r.line }}</span><span class="res ok">Passed</span></div>
              }
            }
          </div>
          @for (r of rules(); track r.rule) {
            @if (openRule() === r.rule) {
              <div class="found">
                @for (f of r.found; track $index) {
                  <div>{{ f.what }}@if (f.screen) { <span class="meta"> · {{ f.screen }}</span> }</div>
                  @if (f.shot) {
                    <button type="button" class="hmx-ask-pic small" aria-label="Show full size" (click)="shown.set(f.shot)">
                      @if (pictures()[f.shot]; as src) { <img [src]="src" [alt]="f.what" /> }
                      @else if (pictures()[f.shot] === '') { <span>Picture deleted after 30 days</span> }
                    </button>
                  }
                }
              </div>
            }
          }
          @if (old().length) {
            <button type="button" class="old meta" [attr.aria-expanded]="openOld()" (click)="openOld.set(!openOld())">{{ oldLine() }}</button>
            @if (openOld()) {
              <div class="found meta">@for (f of old(); track $index) { <div>{{ f.what }}</div> }</div>
            }
          }
        }
        @for (n of v.notes; track $index) { <div class="meta note">{{ n }}</div> }
        @if (error(); as e) { <div class="error" role="alert">{{ e }}</div> }
      </section>
      @if (shown(); as s) {
        <div #top popover="manual" class="hmx-modal-backdrop hmx-ask-full" (click)="$event.target === $event.currentTarget && shown.set(null)" (keydown)="onKey($event)">
          <div #full class="hmx-modal" role="dialog" aria-modal="true" [attr.aria-label]="caption(s)" tabindex="-1">
            <div class="big">@if (pictures()[s]; as src) { <img [src]="src" [alt]="caption(s)" /> }</div>
            <div class="bar"><div class="txt"><div class="name">{{ caption(s) }}</div></div><button type="button" class="hmx-gbtn" (click)="shown.set(null)">Close</button></div>
          </div>
        </div>
      }
    }
  `,
  styles: `
    :host { display: block; container-type: inline-size; }
    button { font: inherit; color: inherit; cursor: default; }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    h3 { margin: 0; font-size: calc(12px * var(--text-scale, 1)); font-weight: 600; color: var(--text-2); }
    .head { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 10px; margin-bottom: 8px; }
    .sp { flex: 1; }
    .meta { color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .reason { margin-bottom: 8px; color: var(--text-2); }
    .res { white-space: nowrap; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-2); }
    .ok { color: var(--st-done); }
    .bad { color: var(--danger); }
    .you { color: var(--st-needs-you); }
    .crit { width: 100%; display: grid; grid-template-columns: 14px minmax(0, 1fr) auto; gap: 10px; align-items: center; min-height: 40px; padding: 6px 8px; border: 0; border-bottom: 1px solid var(--hairline); background: transparent; text-align: left; }
    .crit:hover { background: var(--hover); }
    .what { overflow-wrap: anywhere; }
    .ico { width: 14px; height: 14px; fill: none; stroke: currentColor; stroke-width: 1.8; stroke-linecap: round; stroke-linejoin: round; }
    .ev { padding: 12px 8px 16px 32px; border-bottom: 1px solid var(--hairline); }
    p { margin: 0 0 10px; color: var(--text-2); overflow-wrap: anywhere; }
    .shots { display: grid; grid-template-columns: repeat(auto-fill, minmax(170px, 1fr)); gap: 10px; }
    figure { margin: 0; min-width: 0; }
    figcaption { margin-top: 4px; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
    .links { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; margin-top: 10px; }
    pre { margin: 8px 0 0; padding: 8px; max-height: 260px; overflow: auto; border-radius: 6px; background: var(--hover); white-space: pre-wrap; overflow-wrap: anywhere; }
    .rules-h { margin: 22px 0 8px; }
    .rules { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 0 24px; }
    .rule { display: flex; gap: 10px; align-items: baseline; padding: 7px 0; border: 0; border-bottom: 1px solid var(--hairline); background: transparent; text-align: left; }
    .n { flex: none; width: 64px; }
    .d { flex: 1; min-width: 0; color: var(--text-3); font-size: calc(12px * var(--text-scale, 1)); }
    .found { display: flex; flex-direction: column; gap: 6px; padding: 10px 0; color: var(--text-2); overflow-wrap: anywhere; }
    .small { max-width: 240px; }
    .old { margin-top: 8px; padding: 0; border: 0; background: transparent; }
    .note { margin-top: 8px; }
    .error { margin-top: 8px; color: var(--danger); }
    @container (max-width: 700px) { .rules { grid-template-columns: minmax(0, 1fr); } }
  `,
})
export class ProofSectionComponent {
  private readonly api = inject(HmuxApi);
  readonly workspaceId = input.required<string>();
  readonly ticketId = input.required<number>();
  /** The ticket's last change: read the proof again when it moves. */
  readonly version = input.required<number>();
  readonly openTicket = output<number>();

  protected readonly results = RESULTS;
  protected readonly caption = caption;
  protected readonly view = signal<ProofViewDto | null>(null);
  protected readonly open = signal<number | null>(null);
  protected readonly text = signal<'script' | 'output' | null>(null);
  protected readonly openRule = signal<ProofFindingDto['rule'] | null>(null);
  protected readonly openOld = signal(false);
  protected readonly shown = signal<string | null>(null);
  /** Data URLs by file name; '' when it is gone. */
  protected readonly pictures = signal<Record<string, string>>({});
  protected readonly busy = signal(false);
  protected readonly error = signal('');
  private readonly reload = signal(0);
  /** Which ticket's proof is on screen: a new one resets what is open. */
  private shownProof = '';
  private readonly asked = new Set<string>();
  private readonly top = viewChild<ElementRef<HTMLElement>>('top');
  private readonly full = viewChild<ElementRef<HTMLElement>>('full');

  protected readonly took = computed(() => formatDuration((this.view()?.endedMs ?? 0) - (this.view()?.startedMs ?? 0)));

  protected readonly summary = computed(() => {
    const v = this.view();
    if (!v || v.outcome === 'nothing_to_run') return '';
    const n = (r: ProofResult) => v.criteria.filter((c) => c.result === r).length;
    const total = v.criteria.length;
    if (v.outcome === 'failed') {
      const said = n('failed') ? `${n('failed')} of ${total} failed` : 'A rule failed';
      return `${said} · round ${v.round} of ${v.maxRounds}${v.round < v.maxRounds ? ' · sent back' : ''}`;
    }
    const parts = [`${n('proved')} of ${total} proved`];
    if (n('needs_you')) parts.push(`${n('needs_you')} needs you`);
    if (n('needs_mac')) parts.push(`${n('needs_mac')} needs a Mac`);
    return parts.join(' · ');
  });

  protected readonly rules = computed(() =>
    RULES.map((r) => {
      const found = (this.view()?.findings ?? []).filter((f) => f.rule === r.rule && !f.old);
      return { ...r, found, line: found.length ? count(found.length, 'problem') : r.clean };
    }),
  );
  protected readonly old = computed(() => (this.view()?.findings ?? []).filter((f) => f.old));
  protected readonly oldLine = computed(() => count(this.old().length, 'old problem'));

  constructor() {
    effect((onCleanup) => {
      const [workspaceId, id] = [this.workspaceId(), this.ticketId()];
      this.version();
      this.reload();
      let stale = false;
      onCleanup(() => (stale = true));
      // Started a tick later, so a failure of any kind only means nothing to show.
      Promise.resolve()
        .then(() => this.api.ticketProofGet(workspaceId, id))
        .then(
          (v) => !stale && this.show(`${workspaceId}:${id}:${v?.proofId}`, v),
          () => !stale && this.view.set(null),
        );
    });
    // Pictures are read only for what is open.
    effect(() => {
      const v = this.view();
      const i = this.open();
      const rule = this.openRule();
      const files = [
        ...(i === null ? [] : (v?.criteria[i]?.shots ?? [])),
        ...(rule === null ? [] : (v?.findings ?? []).filter((f) => f.rule === rule && !f.old).flatMap((f) => f.shot ?? [])),
      ];
      untracked(() => files.forEach((f) => this.load(f)));
    });
    effect(() => {
      this.top()?.nativeElement.showPopover?.();
      this.full()?.nativeElement.focus({ preventScroll: true });
    });
  }

  private show(which: string, v: ProofViewDto | null): void {
    if (which !== this.shownProof) {
      this.shownProof = which;
      this.asked.clear();
      this.pictures.set({});
      this.shown.set(null);
      this.text.set(null);
      this.openRule.set(null);
      this.openOld.set(false);
      this.error.set('');
      // A failure is open when you arrive.
      const failed = v?.criteria.findIndex((c) => c.result === 'failed') ?? -1;
      this.open.set(failed < 0 ? null : failed);
    }
    this.view.set(v);
  }

  private load(file: string): void {
    if (this.asked.has(file)) return;
    this.asked.add(file);
    const which = this.shownProof;
    const set = (src: string) => {
      if (this.shownProof === which) this.pictures.update((m) => ({ ...m, [file]: src }));
    };
    this.api.ticketProofPicture(this.workspaceId(), this.ticketId(), file).then(set, () => set(''));
  }

  protected toggle(i: number): void {
    this.text.set(null);
    this.open.set(this.open() === i ? null : i);
  }

  protected unfold(t: 'script' | 'output'): void {
    this.text.set(this.text() === t ? null : t);
  }

  protected onKey(e: KeyboardEvent): void {
    // Keys stay here: the drawer has its own Esc.
    e.stopPropagation();
    if (e.key === 'Escape') {
      e.preventDefault();
      this.shown.set(null);
    }
  }

  protected looksRight(index: number): void {
    void this.act(async () => {
      await this.api.ticketProofLooked(this.workspaceId(), this.view()!.proofId, index);
      this.reload.update((n) => n + 1);
    });
  }

  protected followUp(c: ProofCriterionDto): void {
    void this.act(async () => {
      const t = await this.api.ticketCreate(this.workspaceId(), `Follow up on T-${this.ticketId()}: ${c.text}`, c.saw, '', [], true);
      this.openTicket.emit(t.id);
    });
  }

  private async act(run: () => Promise<void>): Promise<void> {
    this.busy.set(true);
    this.error.set('');
    try {
      await run();
    } catch (e) {
      this.error.set(e instanceof Error ? e.message : String(e));
    } finally {
      this.busy.set(false);
    }
  }
}
