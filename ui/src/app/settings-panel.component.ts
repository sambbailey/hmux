import {
  ChangeDetectionStrategy,
  Component,
  ElementRef,
  OnDestroy,
  OnInit,
  computed,
  inject,
  input,
  linkedSignal,
  output,
  signal,
} from '@angular/core';
import { AgmenApi, HooksStatus, SettingsDto } from './api.service';
import { FONT_MAX, FONT_MIN, MAX_ARGS, validateSettings } from './settings';

const DEBOUNCE_MS = 400;
const SAVED_MS = 1600;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

type SaveState = { kind: 'idle' } | { kind: 'saving' } | { kind: 'saved' } | { kind: 'error'; text: string };

/** Settings in place of the pane. Every change saves at once (flags after a short pause). */
@Component({
  selector: 'agm-settings-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { tabindex: '-1', 'aria-label': 'Settings', role: 'region' },
  template: `
    <header class="head" data-tauri-drag-region>
      <span class="title" data-tauri-drag-region>Settings</span>
      <span class="save-state" [class.err]="save().kind === 'error'" aria-live="polite">
        @switch (save().kind) {
          @case ('saving') { Saving… }
          @case ('saved') { Saved }
          @case ('error') { Could not save: {{ saveError() }} }
        }
      </span>
      <button type="button" class="close" title="Close (Esc)" aria-label="Close settings" (click)="close.emit()">
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>
      </button>
    </header>
    <div class="body">
      <section>
        <h2>Agents</h2>
        <div class="group">
          <div class="row stack">
            <label for="flags" class="label">Extra <code>claude</code> flags</label>
            <input
              id="flags"
              class="flags"
              type="text"
              spellcheck="false"
              autocomplete="off"
              autocapitalize="off"
              placeholder="--dangerously-skip-permissions"
              [attr.maxlength]="maxArgs + 1"
              [attr.aria-invalid]="argsError() ? 'true' : null"
              aria-describedby="flags-note"
              [value]="argsDraft()"
              (input)="onArgsInput($any($event.target).value)"
              (blur)="flushArgs()"
            />
            <code class="preview">claude{{ argsDraft().trim() ? ' ' + argsDraft().trim() : '' }}</code>
            @if (argsError(); as e) {
              <div class="field-error" role="alert">{{ e }}</div>
            }
            <div id="flags-note" class="note">Applies to new and restarted agents.</div>
          </div>
        </div>
      </section>

      <section>
        <h2>Notifications</h2>
        <div class="group">
          <div class="row">
            <div class="text"><div class="label">Show banners</div><div class="note">When an agent needs you or finishes. The Dock badge is unaffected.</div></div>
            <button type="button" role="switch" class="switch" aria-label="Show banners"
              [attr.aria-checked]="local().banners" (click)="patch({ banners: !local().banners })"><span></span></button>
          </div>
          <div class="row" [class.off]="!local().banners">
            <div class="text"><div class="label">Play sound</div><div class="note">With each banner.</div></div>
            <button type="button" role="switch" class="switch" aria-label="Play sound"
              [attr.aria-checked]="local().sound" (click)="patch({ sound: !local().sound })"><span></span></button>
          </div>
        </div>
      </section>

      <section>
        <h2>Terminal</h2>
        <div class="group">
          <div class="row">
            <div class="text"><div class="label">Font size</div><div class="note">Applies to the open pane at once.</div></div>
            <div class="stepper" role="group" aria-label="Font size">
              <button type="button" aria-label="Decrease font size" [disabled]="local().fontSize <= fontMin"
                (click)="patch({ fontSize: local().fontSize - 1 })">−</button>
              <span class="font-value" aria-live="polite">{{ local().fontSize }} pt</span>
              <button type="button" aria-label="Increase font size" [disabled]="local().fontSize >= fontMax"
                (click)="patch({ fontSize: local().fontSize + 1 })">+</button>
            </div>
          </div>
        </div>
      </section>

      <section>
        <h2>Claude Code hooks</h2>
        <div class="group">
          <div class="row">
            <div class="text">
              <div class="label hooks-state">
                @if (hooks(); as h) {
                  <span class="mark" [class.ok]="h.installed"></span>{{ h.installed ? 'Installed' : 'Not installed' }}
                } @else {
                  Checking…
                }
              </div>
              <div class="note path" [title]="hooks()?.settingsPath ?? ''">
                {{ hooks()?.settingsPath ?? 'Agmen adds hooks to Claude Code’s settings so it can see agent status.' }}
              </div>
              @if (hooksError(); as e) {
                <div class="field-error" role="alert">{{ e }}</div>
              }
            </div>
            <button type="button" class="reinstall" [disabled]="reinstalling()" (click)="reinstall()">
              {{ reinstalling() ? 'Reinstalling…' : 'Reinstall hooks' }}
            </button>
          </div>
        </div>
      </section>

      <section>
        <h2>About</h2>
        <div class="group">
          <div class="row">
            <div class="label">Agmen</div>
            <span class="version">{{ version() ? 'v' + version() : '—' }}</span>
          </div>
        </div>
      </section>
    </div>
  `,
  styles: `
    :host { flex: 1; min-height: 0; display: flex; flex-direction: column; outline: none; }
    button { font: inherit; color: inherit; cursor: default; }
    .head {
      flex: none; display: flex; align-items: center; gap: 8px; box-sizing: border-box;
      height: max(var(--titlebar-h), 32px); padding: 0 8px 0 16px; border-bottom: 1px solid var(--hairline);
      user-select: none; -webkit-user-select: none;
    }
    .title { font-weight: 600; }
    .save-state { flex: 1; text-align: right; font-size: 12px; color: var(--text-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    .save-state.err { color: var(--danger); }
    .close {
      flex: none; display: grid; place-items: center; width: 22px; height: 22px; padding: 0;
      border: none; border-radius: 5px; background: transparent; color: var(--text-2);
    }
    .close:hover { background: var(--hover); color: var(--text); }
    .body { flex: 1; min-height: 0; overflow: auto; padding: 16px 24px 24px; animation: fade-in 160ms var(--ease); }
    @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
    section { max-width: 560px; margin: 0 auto 24px; }
    h2 { margin: 0 0 8px 4px; font-size: 11px; font-weight: 600; color: var(--text-3); }
    .group { background: var(--sidebar-bg); border: 1px solid var(--hairline); border-radius: 8px; }
    .row {
      display: flex; align-items: center; justify-content: space-between; gap: 16px;
      min-height: 40px; box-sizing: border-box; padding: 10px 12px;
    }
    .row + .row { border-top: 1px solid var(--hairline); }
    .row.stack { flex-direction: column; align-items: stretch; gap: 6px; }
    .row.off .text { opacity: 0.55; }
    .text { min-width: 0; }
    .label { color: var(--text); }
    .note { margin-top: 2px; font-size: 12px; color: var(--text-3); }
    .row.stack .note { margin-top: 0; }
    .path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    code, .flags, .path, .version { font-family: ui-monospace, 'SF Mono', Menlo, monospace; font-size: 12px; }
    .label code { font-size: 12px; }
    input {
      color: var(--text); background: #1a1a1c; border: 1px solid var(--field-border); border-radius: 6px;
      padding: 6px 8px; outline: none; transition: border-color 120ms var(--ease), box-shadow 120ms var(--ease);
    }
    input:focus { border-color: var(--accent); box-shadow: 0 0 0 3px rgba(76, 141, 255, 0.25); }
    input[aria-invalid='true'] { border-color: var(--danger); }
    .preview { color: var(--text-2); overflow-wrap: anywhere; }
    .field-error { font-size: 12px; color: var(--danger); }
    .switch {
      flex: none; position: relative; width: 32px; height: 18px; padding: 0; border: none; border-radius: 9px;
      background: #4a4c52; transition: background-color 120ms var(--ease);
    }
    .switch span {
      position: absolute; top: 2px; left: 2px; width: 14px; height: 14px; border-radius: 50%; background: #fff;
      box-shadow: 0 1px 2px rgba(0, 0, 0, 0.4); transition: transform 120ms var(--ease);
    }
    .switch[aria-checked='true'] { background: var(--accent-fill); }
    .switch[aria-checked='true'] span { transform: translateX(14px); }
    .stepper { flex: none; display: flex; align-items: center; border: 1px solid var(--field-border); border-radius: 6px; overflow: hidden; }
    .stepper button { width: 26px; height: 24px; padding: 0; border: none; background: transparent; color: var(--text-2); font-size: 14px; }
    .stepper button:hover:not(:disabled) { background: var(--hover); color: var(--text); }
    .stepper button:disabled { color: var(--text-3); opacity: 0.5; }
    .font-value { min-width: 44px; text-align: center; font-variant-numeric: tabular-nums; border-inline: 1px solid var(--hairline); line-height: 24px; }
    .hooks-state { display: flex; align-items: center; gap: 6px; }
    .mark { width: 8px; height: 8px; border-radius: 50%; background: var(--st-needs-you); }
    .mark.ok { background: var(--st-done); }
    .reinstall {
      flex: none; padding: 4px 10px; border-radius: 6px; border: 1px solid var(--field-border);
      background: var(--surface); transition: background-color 120ms var(--ease);
    }
    .reinstall:hover:not(:disabled) { background: #35363b; }
    .reinstall:disabled { color: var(--text-3); }
    .version { color: var(--text-2); }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @media (prefers-reduced-motion: reduce) {
      .body { animation: none; }
      .switch, .switch span, input, .reinstall { transition: none; }
    }
  `,
})
export class SettingsPanelComponent implements OnInit, OnDestroy {
  /** The app's last saved settings; the panel's view resets to them when they change. */
  readonly settings = input.required<SettingsDto>();
  readonly version = input<string | null>(null);
  /** A save succeeded (newest only). */
  readonly saved = output<SettingsDto>();
  readonly close = output<void>();

  protected readonly fontMin = FONT_MIN;
  protected readonly fontMax = FONT_MAX;
  protected readonly maxArgs = MAX_ARGS;

  private readonly api = inject(AgmenApi);
  private readonly el = inject<ElementRef<HTMLElement>>(ElementRef);
  /** What the controls show: the saved settings plus an in-flight change. */
  protected readonly local = linkedSignal(() => this.settings());
  /** The flags field text. Kept while being edited so a save landing mid-typing can't clobber it. */
  protected readonly argsDraft = linkedSignal<SettingsDto, string>({
    source: this.settings,
    computation: (s, prev) => (prev && this.argsDirty ? prev.value : s.claudeArgs),
  });
  protected readonly argsError = signal<string | null>(null);
  protected readonly save = signal<SaveState>({ kind: 'idle' });
  protected readonly saveError = computed(() => {
    const s = this.save();
    return s.kind === 'error' ? s.text : '';
  });
  protected readonly hooks = signal<HooksStatus | null>(null);
  protected readonly hooksError = signal<string | null>(null);
  protected readonly reinstalling = signal(false);

  private argsDirty = false;
  private argsTimer?: ReturnType<typeof setTimeout>;
  private savedTimer?: ReturnType<typeof setTimeout>;
  private seq = 0;
  private destroyed = false;

  ngOnInit(): void {
    this.el.nativeElement.focus({ preventScroll: true });
    this.api.hooksStatus().then(
      (h) => this.hooks.set(h),
      (e: unknown) => this.hooksError.set(`Could not check hooks: ${errText(e)}`),
    );
  }

  ngOnDestroy(): void {
    // Closing within the debounce still saves what was typed.
    this.flushArgs();
    this.destroyed = true;
    clearTimeout(this.savedTimer);
  }

  protected onArgsInput(value: string): void {
    this.argsDirty = true;
    this.argsDraft.set(value);
    clearTimeout(this.argsTimer);
    this.argsTimer = setTimeout(() => this.flushArgs(), DEBOUNCE_MS);
  }

  /** Save a pending flags edit now (debounce fired, blur, or close). */
  protected flushArgs(): void {
    clearTimeout(this.argsTimer);
    this.argsTimer = undefined;
    if (!this.argsDirty) return;
    const claudeArgs = this.argsDraft();
    const err = validateSettings({ ...this.local(), claudeArgs });
    this.argsError.set(err);
    if (err) return;
    this.argsDirty = false;
    if (claudeArgs !== this.local().claudeArgs) void this.patch({ claudeArgs });
  }

  async patch(change: Partial<SettingsDto>): Promise<void> {
    const next = { ...this.local(), ...change };
    const err = validateSettings(next);
    if (err) {
      this.save.set({ kind: 'error', text: err });
      return;
    }
    const seq = ++this.seq;
    this.local.set(next);
    clearTimeout(this.savedTimer);
    this.save.set({ kind: 'saving' });
    try {
      const saved = await this.api.updateSettings(next);
      if (seq !== this.seq || this.destroyed) return;
      this.save.set({ kind: 'saved' });
      this.savedTimer = setTimeout(() => this.save.set({ kind: 'idle' }), SAVED_MS);
      this.saved.emit(saved);
    } catch (e) {
      if (seq !== this.seq || this.destroyed) return;
      this.save.set({ kind: 'error', text: errText(e) });
      if ('claudeArgs' in change) this.argsError.set(errText(e));
      this.local.set(this.settings());
    }
  }

  protected async reinstall(): Promise<void> {
    this.reinstalling.set(true);
    this.hooksError.set(null);
    try {
      this.hooks.set(await this.api.reinstallHooks());
    } catch (e) {
      this.hooksError.set(`Could not reinstall hooks: ${errText(e)}`);
    } finally {
      this.reinstalling.set(false);
    }
  }
}
