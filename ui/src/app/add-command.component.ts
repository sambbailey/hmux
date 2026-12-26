import { afterNextRender, ChangeDetectionStrategy, Component, ElementRef, inject, input, output, signal, viewChild } from '@angular/core';
import { HmuxApi } from './api.service';

/** Which field a form error belongs under. */
type ErrorAt = 'name' | 'command' | 'env' | 'form';

/** Env lines (`KEY=value`, blank lines ignored) as pairs, or the first bad line. */
export function parseEnv(text: string): { env: [string, string][] } | { error: string } {
  const env: [string, string][] = [];
  for (const raw of text.split('\n')) {
    const line = raw.trim();
    if (!line) continue;
    const at = line.indexOf('=');
    if (at <= 0) return { error: `"${line}" is not KEY=value.` };
    env.push([line.slice(0, at).trim(), line.slice(at + 1)]);
  }
  return { env };
}

/** ⌘K Add command…: appends a command to the project's `.hmux/commands.json`. Add only. */
@Component({
  selector: 'hmx-add-command',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <form class="hmx-addcmd" (submit)="$event.preventDefault(); add()" (keydown.escape)="close.emit()">
      <div class="hmx-addcmd-head"><span class="ttl">Add command</span><span class="proj">· {{ projectName() }}</span><span class="sp"></span><span class="hmx-cmd-chip">esc</span></div>
      <div class="hmx-addcmd-form">
        <label class="hmx-addcmd-f">
          <span class="lbl">Name</span>
          <input #nameEl class="hmx-addcmd-in" [class.bad]="errAt() === 'name'" name="name" placeholder="api" spellcheck="false" autocomplete="off" [value]="name()" (input)="name.set(val($event))" />
          @if (errAt() === 'name') { <span class="hmx-addcmd-err">{{ err() }}</span> }
        </label>
        <label class="hmx-addcmd-f">
          <span class="lbl">Command</span>
          <input class="hmx-addcmd-in mono" [class.bad]="errAt() === 'command'" name="command" placeholder="cargo run --release" spellcheck="false" autocomplete="off" [value]="command()" (input)="command.set(val($event))" />
          @if (errAt() === 'command') { <span class="hmx-addcmd-err">{{ err() }}</span> }
        </label>
        <label class="hmx-addcmd-f">
          <span class="lbl">Folder <span class="opt">optional · inside the workspace</span></span>
          <input class="hmx-addcmd-in mono" name="folder" placeholder="server" spellcheck="false" autocomplete="off" [value]="folder()" (input)="folder.set(val($event))" />
        </label>
        <label class="hmx-addcmd-f">
          <span class="lbl">Env <span class="opt">optional · one KEY=value per line</span></span>
          <textarea class="hmx-addcmd-in mono" [class.bad]="errAt() === 'env'" name="env" rows="2" [placeholder]="'PORT=8080\\nRUST_LOG=debug'" spellcheck="false" [value]="env()" (input)="env.set(val($event))"></textarea>
          @if (errAt() === 'env') { <span class="hmx-addcmd-err">{{ err() }}</span> }
        </label>
        @if (errAt() === 'form') { <span class="hmx-addcmd-err">{{ err() }}</span> }
      </div>
      <div class="hmx-addcmd-foot">
        <span class="note">Saved to .hmux/commands.json</span><span class="sp"></span>
        <button type="button" class="hmx-addcmd-btn" (click)="close.emit()">Cancel</button>
        <button type="submit" class="hmx-addcmd-btn primary" [disabled]="busy()">Add <kbd>↵</kbd></button>
      </div>
    </form>
  `,
})
export class AddCommandComponent {
  private readonly api = inject(HmuxApi);
  readonly workspaceId = input.required<string>();
  readonly projectName = input('');
  readonly close = output<void>();

  readonly name = signal('');
  readonly command = signal('');
  readonly folder = signal('');
  readonly env = signal('');
  readonly busy = signal(false);
  readonly err = signal<string | null>(null);
  readonly errAt = signal<ErrorAt | null>(null);

  private readonly nameRef = viewChild<ElementRef<HTMLInputElement>>('nameEl');

  constructor() {
    afterNextRender(() => this.nameRef()?.nativeElement.focus());
  }

  protected val(e: Event): string {
    return (e.target as HTMLInputElement | HTMLTextAreaElement).value;
  }

  private fail(at: ErrorAt, msg: string): void {
    this.errAt.set(at);
    // Backend errors are lower-case fragments; show them as sentences, as the mock does.
    const m = msg.trim();
    this.err.set(m.charAt(0).toUpperCase() + m.slice(1) + (/[.!?]$/.test(m) ? '' : '.'));
  }

  async add(): Promise<void> {
    if (this.busy()) return;
    const parsed = parseEnv(this.env());
    if ('error' in parsed) return this.fail('env', parsed.error);
    this.busy.set(true);
    this.errAt.set(null);
    try {
      await this.api.addCommand(this.workspaceId(), this.name(), this.command(), this.folder().trim() || undefined, parsed.env);
      this.close.emit();
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      // "a command named X already exists" and "name is empty" name the name.
      this.fail(/\bname/i.test(msg) ? 'name' : /\bcommand\b/i.test(msg) ? 'command' : 'form', msg);
    } finally {
      this.busy.set(false);
    }
  }
}
