import { ChangeDetectionStrategy, Component, computed, inject, input, output, signal } from '@angular/core';
import { AgentId, AgentSetupDto, HmuxApi } from './api.service';
import { AGENT_IDS, AGENT_NAMES, AgentSetupService } from './agent-setup.service';
import { BRAND_ICONS } from './brand-icons';
import { ConfirmDialogComponent } from './confirm-dialog.component';
import { HARNESSES } from './harness';

/** `unknown`: not looked at yet, so it says nothing. */
type Row = Omit<AgentSetupDto, 'state'> & { state: AgentSetupDto['state'] | 'unknown' };

const ICONS: Record<AgentId, string> = { claude: BRAND_ICONS.claude.path, codex: HARNESSES.codex.icon, grok: HARNESSES.grok.icon, local: HARNESSES.local.icon };
/** Where the backend gets each installer (`agent_setup/install.rs`). */
const SITES: Record<AgentId, string> = { claude: 'claude.ai', codex: 'chatgpt.com', grok: 'x.ai', local: 'opencode.ai' };

/** What a state says, its dot (or spinner) and its button. */
const STATES: Record<Row['state'], { line: string; dot?: 'ok' | 'warn' | 'err' | 'busy'; act?: string }> = {
  unknown: { line: '\u00a0' },
  found: { line: 'Already on this Mac', act: 'Add' },
  not_found: { line: 'Not on this Mac yet', act: 'Install' },
  installing: { line: 'Installing…', dot: 'busy', act: 'Cancel' },
  signed_out: { line: 'Installed. Sign in to finish', dot: 'warn', act: 'Sign in' },
  too_old: { line: 'Too old for hmux. Needs 0.166 or newer', dot: 'warn', act: 'Update' },
  failed: { line: 'Could not install', dot: 'err', act: 'Try again' },
  ready: { line: 'Ready', dot: 'ok' },
  needs_ollama: { line: 'Needs Ollama', act: 'Get Ollama' },
  ollama_stopped: { line: 'Ollama isn’t running', dot: 'warn', act: 'Open Ollama' },
  no_model: { line: 'No model yet. Get one in Ollama', dot: 'warn', act: 'Check again' },
};
/** Local's words where they differ: OpenCode is named only here. */
const LOCAL_STATES: Partial<typeof STATES> = {
  not_found: { line: 'Needs OpenCode', act: 'Install' },
  too_old: { line: 'Needs OpenCode 2 or newer', dot: 'warn', act: 'Update' },
};

/** How many times Settings looks for an Ollama it has just opened. */
const OLLAMA_LOOKS = 10;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** One agent: its mark, name, state and the button that fits. In the list, or (`head`) heading its page. */
@Component({
  selector: 'hmx-agent-row',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '[class.head]': 'head()' },
  template: `
    <div class="hmx-set-line">
      @if (row().added && !head()) {
        <button type="button" class="hmx-set-open" [attr.aria-label]="name() + ' settings'" [attr.aria-describedby]="'agent-st-' + row().id" (click)="open.emit()"></button>
      }
      <svg class="mark" [class.claude]="row().id === 'claude'" viewBox="0 0 24 24" fill="currentColor" fill-rule="evenodd" aria-hidden="true"><path [attr.d]="icon()"/></svg>
      <div class="hmx-set-text">
        @if (head()) { <h2>{{ name() }}</h2> } @else { <div>{{ name() }}</div> }
        <div class="hmx-set-st" [id]="'agent-st-' + row().id" aria-live="polite">
          @switch (view().dot) {
            @case ('busy') { <span class="hmx-spin"></span> }
            @case (undefined) {}
            @default { <span class="hmx-set-dot" [attr.data-tone]="view().dot"></span> }
          }
          <span [title]="row().path ?? ''">{{ row().state === 'failed' ? (row().message ?? view().line) : warnLine() }}</span>
        </div>
      </div>
      @if (view().act; as act) {
        <button type="button" class="hmx-gbtn act" [class.primary]="row().state === 'signed_out'" [title]="actTitle()" [attr.aria-label]="act + ' ' + name()" [disabled]="busy()" (click)="run()">{{ act }}</button>
      }
      @if (row().added && !head()) {
        <svg class="hmx-set-chev" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 4l4 4-4 4"/></svg>
      }
    </div>
    @if (row().lowContext && help()) { <div class="more">In the Ollama app, open Settings and move Context length to 64k or more.</div> }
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
    .mark { flex: none; width: 16px; height: 16px; color: var(--icon-dim); }
    .mark.claude { color: var(--brand-claude); }
    .act { flex: none; }
    .more { padding: 0 12px 10px 40px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .more.err { color: var(--danger); overflow-wrap: anywhere; }
    .details { padding: 0; border: 0; border-radius: 3px; background: transparent; color: var(--text-2); }
    .details:hover { color: var(--text); }
    .details:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
    pre { margin: 8px 0 0; max-height: 180px; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--text-2); }
    :host(.head) .hmx-set-line { min-height: 28px; padding: 0 0 0 2px; }
    :host(.head) .mark { width: 20px; height: 20px; }
    :host(.head) .hmx-set-text { display: flex; flex-wrap: wrap; align-items: center; gap: 2px 12px; }
    :host(.head) h2 { flex: 1; margin: 0; font-size: calc(15px * var(--text-scale, 1)); font-weight: 600; white-space: nowrap; }
    :host(.head) .hmx-set-st { margin: 0; }
    :host(.head) .more { padding: 8px 0 0 34px; }
  `,
})
export class AgentRowComponent {
  readonly row = input.required<Row>();
  readonly head = input(false);
  readonly open = output<void>();
  readonly signIn = output<void>();

  private readonly setup = inject(AgentSetupService);
  private readonly api = inject(HmuxApi);
  protected readonly name = computed(() => AGENT_NAMES[this.row().id]);
  protected readonly icon = computed(() => ICONS[this.row().id]);
  /** An added agent that went missing is a problem; one never added isn't. */
  protected readonly view = computed(() => {
    const r = this.row();
    if (r.lowContext) return { line: 'Works, but Ollama’s context is set low', dot: 'warn' as const, act: this.help() ? 'Hide' : 'How to fix' };
    if (r.id === 'local') {
      const v = LOCAL_STATES[r.state] ?? STATES[r.state];
      return r.added && r.state === 'not_found' ? { ...v, dot: 'warn' as const } : v;
    }
    const v = STATES[r.state];
    return r.added && r.state === 'not_found' ? { ...v, line: 'Not on this Mac', dot: 'warn' as const } : v;
  });
  /** An agent added earlier isn't being finished, just signed out. */
  protected readonly warnLine = computed(() => (this.row().added && this.row().state === 'signed_out' ? 'Not signed in' : this.view().line));
  protected readonly actTitle = computed(() =>
    ['not_found', 'too_old', 'failed'].includes(this.row().state) ? `Runs the installer from ${SITES[this.row().id]}` : '',
  );
  protected readonly details = signal(false);
  /** How to give Ollama more context, shown under the line. */
  protected readonly help = signal(false);
  protected readonly error = signal('');
  protected readonly busy = signal(false);

  protected async run(): Promise<void> {
    const { id, state } = this.row();
    this.error.set('');
    if (this.row().lowContext) return this.help.set(!this.help());
    if (state === 'signed_out') return this.signIn.emit();
    this.busy.set(true);
    try {
      if (state === 'found') await this.setup.add(id);
      else if (state === 'installing') await this.setup.cancel(id);
      else if (state === 'needs_ollama') await this.api.openUrl('https://ollama.com/download');
      else if (state === 'ollama_stopped') await this.openOllama();
      else if (state === 'no_model') await this.setup.refresh();
      else await this.setup.install(id);
    } catch (e) {
      this.error.set(errText(e));
    } finally {
      this.busy.set(false);
    }
  }

  /** It answers a few seconds after it opens, so look until it does. */
  private async openOllama(): Promise<void> {
    await this.api.openOllama();
    for (let look = 1; look <= OLLAMA_LOOKS; look++) {
      await this.setup.refresh();
      if (this.setup.agents().find((a) => a.id === 'local')?.state !== 'ollama_stopped') return;
      if (look < OLLAMA_LOOKS) await new Promise((done) => setTimeout(done, 1000));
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
      <div class="hmx-set-group">
        @for (a of mine(); track a.id) { <hmx-agent-row [attr.data-agent]="a.id" [row]="a" (open)="open.emit(a.id)" (signIn)="signIn.emit(a.id)" /> }
      </div>
    } @else {
      <div class="hmx-set-group none"><div>No agents yet</div> <div class="hmx-set-note">Add one below. Terminals work without any.</div></div>
    }
    @if (others().length) {
      <h3 class="hmx-set-head">Available</h3>
      <div class="hmx-set-group">
        @for (a of others(); track a.id) { <hmx-agent-row [attr.data-agent]="a.id" [row]="a" (signIn)="signIn.emit(a.id)" /> }
      </div>
    }
  `,
  styles: `
    :host { display: block; }
    hmx-agent-row + hmx-agent-row { border-top: 1px solid var(--hairline); }
    .none { padding: 10px 12px; color: var(--text); }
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
    return known.length ? known : AGENT_IDS.map((id) => ({ id, added: this.added().includes(id), state: 'unknown' }));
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
    <button type="button" class="hmx-back" (click)="back.emit()">
      <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 4L6 8l4 4"/></svg>Agents
    </button>
    <hmx-agent-row [head]="true" [row]="row()" (signIn)="signIn.emit()" />
    <div class="settings"><ng-content /></div>
    @if (row().added) {
      <div class="hmx-set-group hmx-set-row remove-card">
        <div class="hmx-set-text">
          <div>Remove {{ name() }} from hmux</div>
          <div class="hmx-set-note">{{ row().id === 'local' ? 'OpenCode and your models stay on this Mac.' : name() + ' and its login stay on this Mac.' }}</div>
          @if (error(); as e) { <div class="hmx-set-note err" role="alert">{{ e }}</div> }
        </div>
        <button type="button" class="hmx-gbtn danger remove" (click)="asking.set(true)">Remove</button>
      </div>
    }
    @if (asking()) {
      <hmx-confirm-dialog [title]="'Remove ' + name() + ' from hmux?'" [body]="body()" confirmLabel="Remove" [danger]="true" (confirmed)="remove()" (cancelled)="asking.set(false)" />
    }
  `,
  styles: `
    :host { display: block; }
    .settings { margin-top: 16px; }
    .remove-card { margin-top: 12px; }
    .remove { flex: none; }
  `,
})
export class AgentPageComponent {
  readonly id = input.required<AgentId>();
  /** To the list; also once the agent is removed. */
  readonly back = output<void>();
  readonly signIn = output<void>();

  private readonly setup = inject(AgentSetupService);
  protected readonly name = computed(() => AGENT_NAMES[this.id()]);
  protected readonly row = computed<Row>(() => this.setup.agents().find((a) => a.id === this.id()) ?? { id: this.id(), added: true, state: 'unknown' });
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
