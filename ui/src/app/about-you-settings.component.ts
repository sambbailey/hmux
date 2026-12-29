import { ChangeDetectionStrategy, Component, ElementRef, Injector, afterNextRender, computed, inject, output, signal, viewChild } from '@angular/core';
import { AboutYouService } from './about-you.service';

/** The error slot of the switch's row (rules are keyed by their text). */
const SWITCH = '\n';

/**
 * Settings › Agents › Claude › About you: whether agents may suggest rules, and the
 * rules saved so far. Nothing renders on a machine without the feature.
 */
@Component({
  selector: 'hmx-about-you-settings',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (state(); as s) {
      @if (s.available) {
        <h3>About you <span class="count mono">{{ s.rules.length }} of {{ s.max }}</span></h3>
        <div class="group">
          <div class="row">
            <div class="t">
              Learn from my corrections
              <div class="note">Agents can suggest rules. Nothing is saved until you choose Use everywhere. Applies to new and restarted agents.</div>
              @if (errors()[switchKey]; as err) { <div class="err" role="alert">{{ err }}</div> }
            </div>
            <button type="button" role="switch" class="switch" aria-label="Learn from my corrections"
              [attr.aria-checked]="s.enabled" (click)="setEnabled(!s.enabled)"><span></span></button>
          </div>
          <div class="row">
            <div class="t">
              Find rules I've already taught
              <div class="note">Opens a Claude tab that reads your project notes and suggests the ones that fit everywhere. Uses some of your plan.</div>
            </div>
            <button type="button" class="btn" [disabled]="!s.enabled || !s.writable" (click)="findRules.emit()">Find rules</button>
          </div>
        </div>
        <div class="group">
          @for (rule of s.rules; track $index) {
            <div class="row rule">
              @if (editing() === rule) {
                <div class="t">
                  <input #field type="text" aria-label="Rule" maxlength="200" [value]="draft()" (input)="draft.set(field.value)" (keydown)="onKey($event, rule)" />
                  @if (errors()[rule]; as err) { <div class="err" role="alert">{{ err }}</div> }
                </div>
                <button type="button" class="btn" (click)="save(rule)">Save</button>
              } @else {
                <div class="t">
                  {{ rule }}
                  @if (errors()[rule]; as err) { <div class="err" role="alert">{{ err }}</div> }
                </div>
                @if (s.writable) {
                  <button type="button" class="ic" aria-label="Edit" title="Edit" (click)="edit(rule)">
                    <svg width="13" height="13" viewBox="0 0 16 16" aria-hidden="true"><path d="M10.5 2.5l3 3L6 13l-3.5.5L3 10z" /></svg>
                  </button>
                  <button type="button" class="ic" aria-label="Remove" title="Remove" (click)="remove(rule)">
                    <svg width="13" height="13" viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8" /></svg>
                  </button>
                }
              }
            </div>
          } @empty {
            <div class="row none">No rules yet. Correct an agent and it can suggest one.</div>
          }
        </div>
        <p class="note">
          @if (s.writable) {
            New Claude sessions load these, in and out of hmux. Claude tabs only do while Use default settings is on.
          } @else {
            This build of hmux never changes Claude Code's files.
          }
        </p>
      }
    }
  `,
  styles: `
    :host { display: block; }
    h3 { display: flex; align-items: baseline; margin: 20px 0 8px 2px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .count { margin-left: auto; font-weight: 400; color: var(--text-3); }
    .group { background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; margin-bottom: 12px; }
    .row { display: flex; align-items: center; gap: 12px; min-height: 40px; box-sizing: border-box; padding: 8px 12px; color: var(--text); }
    .row + .row { border-top: 1px solid var(--hairline); }
    .t { flex: 1; min-width: 0; overflow-wrap: anywhere; }
    .note { margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    p.note { margin: 0 0 0 2px; }
    .none { color: var(--text-3); }
    .err { margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--danger); }
    button { font: inherit; color: inherit; cursor: default; }
    button:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    input {
      width: 100%; box-sizing: border-box; padding: 6px 8px; font: inherit; color: var(--text); background: var(--input-bg);
      border: 1px solid var(--field-border); border-radius: 6px; outline: none;
    }
    input:focus { border-color: var(--focus-border); box-shadow: 0 0 0 3px var(--focus-ring); }
    .btn { flex: none; padding: 4px 10px; border: 1px solid var(--field-border); border-radius: 6px; background: var(--selected); }
    .btn:hover:not(:disabled) { background: var(--button-hover); }
    .btn:disabled { color: var(--text-3); }
    .ic {
      flex: none; display: grid; place-items: center; width: 24px; height: 24px; padding: 0; border: none; border-radius: 6px;
      background: transparent; color: var(--text-3); opacity: 0;
    }
    .ic svg { fill: none; stroke: currentColor; stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; }
    .row:hover .ic, .row:focus-within .ic { opacity: 1; }
    .ic:hover { background: var(--hover-strong); color: var(--text); }
    .switch {
      flex: none; position: relative; width: 32px; height: 18px; padding: 0; border: none; border-radius: 9px;
      background: var(--switch-off); transition: background-color 120ms var(--ease);
    }
    .switch span {
      position: absolute; top: 2px; left: 2px; width: 14px; height: 14px; border-radius: 50%; background: var(--switch-knob);
      box-shadow: 0 1px 2px color-mix(in srgb, var(--shade) 40%, transparent); transition: transform 120ms var(--ease);
    }
    .switch[aria-checked='true'] { background: var(--accent-fill); }
    .switch[aria-checked='true'] span { transform: translateX(14px); }
    @media (prefers-reduced-motion: reduce) { .switch, .switch span { transition: none; } }
  `,
})
export class AboutYouSettingsComponent {
  /** The owner pressed "Find rules": the app opens the tab. */
  readonly findRules = output<void>();

  private readonly svc = inject(AboutYouService);
  private readonly injector = inject(Injector);
  private readonly field = viewChild<ElementRef<HTMLInputElement>>('field');
  protected readonly state = computed(() => this.svc.state());
  protected readonly switchKey = SWITCH;
  /** The rule being edited, by its text. */
  protected readonly editing = signal<string | null>(null);
  protected readonly draft = signal('');
  /** Why the last change to a row failed. */
  protected readonly errors = signal<Record<string, string>>({});

  constructor() {
    this.svc.init();
  }

  protected setEnabled(on: boolean): void {
    this.attempt(SWITCH, this.svc.setEnabled(on));
  }

  protected edit(rule: string): void {
    this.clear(rule);
    this.draft.set(rule);
    this.editing.set(rule);
    afterNextRender(() => this.field()?.nativeElement.focus(), { injector: this.injector });
  }

  protected save(rule: string): void {
    if (this.draft() === rule) {
      this.editing.set(null);
      return;
    }
    this.attempt(rule, this.svc.updateRule(rule, this.draft()), () => this.editing.set(null));
  }

  protected remove(rule: string): void {
    this.attempt(rule, this.svc.updateRule(rule, null));
  }

  protected onKey(e: KeyboardEvent, rule: string): void {
    if (e.isComposing) return;
    if (e.key === 'Enter') {
      e.preventDefault();
      this.save(rule);
    } else if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.clear(rule);
      this.editing.set(null);
    }
  }

  private clear(key: string): void {
    this.errors.update(({ [key]: _, ...rest }) => rest);
  }

  private attempt(key: string, change: Promise<void>, done: () => void = () => {}): void {
    this.clear(key);
    change.then(done, (e: unknown) => {
      this.errors.update((all) => ({ ...all, [key]: typeof e === 'string' ? e : e instanceof Error ? e.message : 'Could not save.' }));
    });
  }
}
