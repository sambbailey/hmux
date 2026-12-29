import { ChangeDetectionStrategy, Component, computed, inject, input, output, signal } from '@angular/core';
import { AgentId, AgentSetupDto } from './api.service';
import { AGENT_IDS, AGENT_NAMES, AgentSetupService } from './agent-setup.service';
import { BRAND_ICONS } from './brand-icons';
import { ConfirmDialogComponent } from './confirm-dialog.component';
import { HARNESSES } from './harness';

/** `checking`: not looked at yet. */
type Row = Omit<AgentSetupDto, 'state'> & { state: AgentSetupDto['state'] | 'checking' };

const ICONS: Record<AgentId, string> = { claude: BRAND_ICONS.claude.path, codex: HARNESSES.codex.icon, grok: HARNESSES.grok.icon };
/** Where the backend gets each installer (`agent_setup/install.rs`). */
const SITES: Record<AgentId, string> = { claude: 'claude.ai', codex: 'chatgpt.com', grok: 'x.ai' };

/** What a state says, its dot (or spinner) and its button. */
const STATES: Record<Row['state'], { line: string; dot?: 'ok' | 'warn' | 'err' | 'busy'; act?: string }> = {
  checking: { line: 'Checking…', dot: 'busy' },
  found: { line: 'Already on this Mac', act: 'Add' },
  not_found: { line: 'Not on this Mac yet', act: 'Install' },
  installing: { line: 'Installing…', dot: 'busy', act: 'Cancel' },
  signed_out: { line: 'Installed. Sign in to finish', dot: 'warn', act: 'Sign in' },
  too_old: { line: 'Too old for hmux. Needs 0.166 or newer', dot: 'warn', act: 'Update' },
  failed: { line: 'Could not install', dot: 'err', act: 'Try again' },
  ready: { line: 'Ready', dot: 'ok' },
};

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** One agent: its mark, name, state and the button that fits. In the list, or (`head`) heading its page. */
@Component({
  selector: 'hmx-agent-row',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '[class.head]': 'head()' },
  template: `
    <div class="line">
      @if (row().added && !head()) {
        <button type="button" class="open" [attr.aria-label]="name() + ' settings'" [attr.aria-describedby]="'agent-st-' + row().id" (click)="open.emit()"></button>
      }
      <svg class="mark" [class.claude]="row().id === 'claude'" viewBox="0 0 24 24" fill="currentColor" fill-rule="evenodd" aria-hidden="true"><path [attr.d]="icon()"/></svg>
      <div class="t">
        @if (head()) { <h2>{{ name() }}</h2> } @else { <div>{{ name() }}</div> }
        <div class="st" [id]="'agent-st-' + row().id" aria-live="polite">
          @switch (view().dot) {
            @case ('busy') { <span class="hmx-spin"></span> }
            @case (undefined) {}
            @default { <span class="dot" [attr.data-tone]="view().dot"></span> }
          }
          <span [title]="row().path ?? ''">{{ row().state === 'failed' ? (row().message ?? view().line) : warnLine() }}</span>
        </div>
      </div>
      @if (view().act; as act) {
        <button type="button" class="hmx-gbtn act" [class.primary]="row().state === 'signed_out'" [title]="actTitle()" [attr.aria-label]="act + ' ' + name()" [disabled]="busy()" (click)="run()">{{ act }}</button>
      }
      @if (row().added && !head()) {
        <svg class="chev" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 4l4 4-4 4"/></svg>
      }
    </div>
    @if (error(); as e) { <div class="more err" role="alert">{{ e }}</div> }
    @if (row().state === 'failed' && row().output) {
      <div class="more">
        <button type="button" class="details" [attr.aria-expanded]="details()" (click)="details.set(!details())">{{ details() ? 'Hide details' : 'Show details' }}</button>
        @if (details()) { <pre class="mono" tabindex="0">{{ row().output }}</pre> }
      </div>
    }
  `,
  styles: `
    :host { display: block; }
    button { font: inherit; color: inherit; cursor: default; }
    .line { position: relative; display: flex; align-items: center; gap: 12px; min-height: 56px; box-sizing: border-box; padding: 8px 12px; }
    /* The whole line opens the page; its button lies above. */
    .open { position: absolute; inset: 0; padding: 0; border: 0; background: transparent; }
    .open:hover { background: var(--row-active); }
    .open:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .open ~ * { position: relative; pointer-events: none; }
    .open ~ .act { pointer-events: auto; }
    .mark { flex: none; width: 16px; height: 16px; color: var(--icon-dim); }
    .mark.claude { color: var(--brand-claude); }
    .t { flex: 1; min-width: 0; color: var(--text); }
    .st { display: flex; align-items: flex-start; gap: 7px; margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    /* On the first line, also when the words wrap. */
    .st > :first-child:not(:last-child) { margin-top: calc(0.725em - 3px); }
    .st > .hmx-spin:first-child { margin-top: calc(0.725em - 6px); }
    .dot { flex: none; width: 6px; height: 6px; border-radius: 50%; background: var(--st-done); }
    .dot[data-tone='warn'] { background: var(--st-needs-you); }
    .dot[data-tone='err'] { background: var(--danger); }
    .act { flex: none; }
    .chev { flex: none; color: var(--text-3); }
    .more { padding: 0 12px 10px 40px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .more.err { color: var(--danger); overflow-wrap: anywhere; }
    .details { padding: 0; border: 0; border-radius: 3px; background: transparent; color: var(--text-2); }
    .details:hover { color: var(--text); }
    .details:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
    pre { margin: 8px 0 0; max-height: 180px; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text-2); }
    :host(.head) .line { min-height: 28px; padding: 0 0 0 2px; }
    :host(.head) .mark { width: 20px; height: 20px; }
    :host(.head) .t { display: flex; flex-wrap: wrap; align-items: center; gap: 2px 12px; }
    :host(.head) h2 { flex: 1; margin: 0; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; white-space: nowrap; }
    :host(.head) .st { margin: 0; }
    :host(.head) .more { padding: 8px 0 0 34px; }
  `,
})
export class AgentRowComponent {
  readonly row = input.required<Row>();
  readonly head = input(false);
  readonly open = output<void>();
  readonly signIn = output<void>();

  private readonly setup = inject(AgentSetupService);
  protected readonly name = computed(() => AGENT_NAMES[this.row().id]);
  protected readonly icon = computed(() => ICONS[this.row().id]);
  /** An added agent that went missing is a problem; one never added isn't. */
  protected readonly view = computed(() => {
    const r = this.row();
    const v = STATES[r.state];
    return r.added && r.state === 'not_found' ? { ...v, line: 'Not on this Mac', dot: 'warn' as const } : v;
  });
  /** An agent added earlier isn't being finished, just signed out. */
  protected readonly warnLine = computed(() => (this.row().added && this.row().state === 'signed_out' ? 'Not signed in' : this.view().line));
  protected readonly actTitle = computed(() =>
    ['not_found', 'too_old', 'failed'].includes(this.row().state) ? `Runs the installer from ${SITES[this.row().id]}` : '',
  );
  protected readonly details = signal(false);
  protected readonly error = signal('');
  protected readonly busy = signal(false);

  protected async run(): Promise<void> {
    const { id, state } = this.row();
    this.error.set('');
    if (state === 'signed_out') return this.signIn.emit();
    this.busy.set(true);
    try {
      if (state === 'found') await this.setup.add(id);
      else if (state === 'installing') await this.setup.cancel(id);
      else await this.setup.install(id);
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }
}

/** Settings › Agents: the ones in use on top, the rest to add. Mock: https://claude.ai/artifact/LQmGKbfk3ZTyHaMmdYxNgb. */
@Component({
  selector: 'hmx-agents-settings',
  imports: [AgentRowComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (mine().length) {
      <div class="group">
        @for (a of mine(); track a.id) { <hmx-agent-row [attr.data-agent]="a.id" [row]="a" (open)="open.emit(a.id)" (signIn)="signIn.emit(a.id)" /> }
      </div>
    } @else {
      <div class="group none"><div>No agents yet</div> <div class="note">Add one below. Terminals work without any.</div></div>
    }
    @if (others().length) {
      <h3>Available</h3>
      <div class="group">
        @for (a of others(); track a.id) { <hmx-agent-row [attr.data-agent]="a.id" [row]="a" (signIn)="signIn.emit(a.id)" /> }
      </div>
    }
  `,
  styles: `
    :host { display: block; }
    .group { overflow: hidden; background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; }
    hmx-agent-row + hmx-agent-row { border-top: 1px solid var(--hairline); }
    h3 { margin: 24px 0 8px 2px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .none { padding: 10px 12px; color: var(--text); }
    .note { margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
  `,
})
export class AgentsSettingsComponent {
  /** The added agents by the settings, to list until the first look is done. */
  readonly added = input<AgentId[]>([]);
  /** Show an added agent's page. */
  readonly open = output<AgentId>();
  /** Start its login. */
  readonly signIn = output<AgentId>();

  private readonly setup = inject(AgentSetupService);
  private readonly rows = computed<Row[]>(() => {
    const known = this.setup.agents();
    return known.length ? known : AGENT_IDS.map((id) => ({ id, added: this.added().includes(id), state: 'checking' }));
  });
  protected readonly mine = computed(() => this.rows().filter((a) => a.added));
  protected readonly others = computed(() => this.rows().filter((a) => !a.added));
}

/** An agent's own page: the way back, its state, its settings (the content), Remove. */
@Component({
  selector: 'hmx-agent-page',
  imports: [AgentRowComponent, ConfirmDialogComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <button type="button" class="back" (click)="back.emit()">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 4L6 8l4 4"/></svg>Agents
    </button>
    <hmx-agent-row [head]="true" [row]="row()" (signIn)="signIn.emit()" />
    <div class="settings"><ng-content /></div>
    @if (row().added) {
      <div class="group">
        <div class="t">
          <div>Remove {{ name() }} from hmux</div>
          <div class="note">{{ name() }} and its login stay on this Mac.</div>
          @if (error(); as e) { <div class="note err" role="alert">{{ e }}</div> }
        </div>
        <button type="button" class="hmx-gbtn remove" (click)="asking.set(true)">Remove</button>
      </div>
    }
    @if (asking()) {
      <hmx-confirm-dialog [title]="'Remove ' + name() + ' from hmux?'" [body]="body()" confirmLabel="Remove" [danger]="true" (confirmed)="remove()" (cancelled)="asking.set(false)" />
    }
  `,
  styles: `
    :host { display: block; }
    .back { display: inline-flex; align-items: center; gap: 4px; height: 24px; margin: 0 0 6px -4px; padding: 0 8px 0 2px; border: 0; border-radius: 6px; background: transparent; color: var(--text-2); font: inherit; font-size: calc(12px * var(--text-scale, 1)); cursor: default; }
    .back:hover { background: var(--hover); color: var(--text); }
    /* Inside: the scrolling body cuts off anything above it. */
    .back:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
    .settings { margin-top: 16px; }
    .group { display: flex; align-items: center; justify-content: space-between; gap: 16px; margin-top: 12px; padding: 10px 12px; background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; }
    .t { min-width: 0; color: var(--text); }
    .note { margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .err { color: var(--danger); }
    .remove { flex: none; color: var(--danger); }
    .remove:hover:not(:disabled) { color: var(--danger); }
  `,
})
export class AgentPageComponent {
  readonly id = input.required<AgentId>();
  /** To the list; also once the agent is removed. */
  readonly back = output<void>();
  readonly signIn = output<void>();

  private readonly setup = inject(AgentSetupService);
  protected readonly name = computed(() => AGENT_NAMES[this.id()]);
  protected readonly row = computed<Row>(() => this.setup.agents().find((a) => a.id === this.id()) ?? { id: this.id(), added: true, state: 'checking' });
  protected readonly body = computed(
    () =>
      `It leaves the new-tab menu. ${this.name()}, its login and your settings stay on this Mac, so you can add it back. Open tabs keep running.` +
      (this.id() === 'claude' ? ' Scheduled tickets keep running until you turn them off.' : ''),
  );
  protected readonly asking = signal(false);
  protected readonly error = signal('');

  protected async remove(): Promise<void> {
    this.asking.set(false);
    this.error.set('');
    try {
      await this.setup.remove(this.id());
      this.back.emit();
    } catch (e) {
      this.error.set(`Could not remove ${this.name()}: ${errText(e)}`);
    }
  }
}
