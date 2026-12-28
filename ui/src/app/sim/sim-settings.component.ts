import { ChangeDetectionStrategy, Component, computed, inject, input, linkedSignal, output, signal } from '@angular/core';
import { HmuxApi, SimChoice, SimDeviceDto } from '../api.service';
import { SelectComponent, SelectOption } from '../select.component';
import { WorkspaceStore } from '../workspace-store';
import { SimStore } from './sim-store';

const NONE: SimChoice = { allowed: [], first: null, lastUsed: null };

/** Settings › Simulators: whether they show, and which ones each workspace uses. Mock: `docs/design/simulator-settings-mock.html`, A. */
@Component({
  selector: 'hmx-sim-settings',
  imports: [SelectComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (!sims.installed()) {
      <p class="note alone">{{ sims.reason() ?? "Simulators can't be used here." }}</p>
    } @else {
      <div class="group">
        <div class="row">
          <div class="t">
            Show simulators
            <div class="note">Off: no simulator tabs, and agents don't get the simulator tools. Simulators that are running keep running.</div>
          </div>
          <button type="button" role="switch" class="switch" aria-label="Show simulators" [attr.aria-checked]="show()" (click)="showChange.emit(!show())"><span></span></button>
        </div>
        @if (show()) {
          <div class="row">
            <div class="t">
              Agents can use simulators
              <div class="note">Claude can open one, look, tap and type to check its own work. Tabs that are open now get this after a restart.</div>
            </div>
            <button type="button" role="switch" class="switch" aria-label="Agents can use simulators" [attr.aria-checked]="agents()" (click)="agentsChange.emit(!agents())"><span></span></button>
          </div>
        }
      </div>
      @if (show()) {
        <h3>By workspace</h3>
        @if (onRemote()) {
          <p class="note">Simulators run on this Mac, so they can't be used in a workspace on a remote.</p>
        }
        @if (scope(); as id) {
          <div class="group">
            <div class="row">
              <div class="t">Settings for</div>
              <hmx-select ariaLabel="Settings for" [options]="workspaceOptions()" [value]="id" (changed)="scope.set($event)" />
            </div>
            <div class="row">
              <div class="t">
                Opens first
                <div class="note">The simulator a new pane or an agent starts with.</div>
              </div>
              <hmx-select ariaLabel="Opens first" [options]="firstOptions()" [value]="first()" (changed)="save({ first: $event || null })" />
            </div>
          </div>
          @if (error(); as e) {
            <p class="note err" role="alert">{{ e }}</p>
          }
          <div class="group">
            @for (d of sims.devices(); track d.udid) {
              <label class="row" [class.off]="!ticked().has(d.udid)">
                <span class="hmx-check"><input type="checkbox" [checked]="ticked().has(d.udid)" (change)="tick(d, $event)" /><span aria-hidden="true"><svg class="on" viewBox="0 0 12 12"><path d="M2.5 6.2l2.3 2.3 4.7-4.7" /></svg></span></span>
                <span class="t">{{ d.name }}</span>&ngsp;<span class="v mono">{{ d.os }}</span>
              </label>
            } @empty {
              <div class="row off"><span class="t">No simulators yet. Add one in Xcode.</span></div>
            }
            @for (g of gone(); track g.udid) {
              <div class="row off">
                <span class="t">{{ g.name }}</span>&ngsp;<span class="v">not installed</span>
                <button type="button" class="hmx-gbtn" [attr.aria-label]="'Remove ' + g.name" (click)="untick(g.udid)">Remove</button>
              </div>
            }
          </div>
          <p class="note">{{ draft().allowed.length ? 'Panes in this workspace offer these first, and agents can only use these.' : 'None ticked: this workspace and its agents use any of them.' }}</p>
        }
      }
    }
  `,
  styles: `
    :host { display: block; }
    h3 { margin: 20px 0 8px 2px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .group { background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; margin-bottom: 12px; }
    .row { display: flex; align-items: center; gap: 12px; min-height: 40px; box-sizing: border-box; padding: 8px 12px; color: var(--text); }
    .row + .row { border-top: 1px solid var(--hairline); }
    .row.off .t { color: var(--text-3); }
    .t { flex: 1; min-width: 0; overflow-wrap: anywhere; }
    .v { flex: none; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); }
    .note { margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); text-wrap: pretty; }
    p.note { margin: 0 0 12px 2px; }
    p.err { color: var(--danger); }
    .switch {
      flex: none; position: relative; width: 32px; height: 18px; padding: 0; border: none; border-radius: 9px; cursor: default;
      background: var(--switch-off); transition: background-color 120ms var(--ease);
    }
    .switch span {
      position: absolute; top: 2px; left: 2px; width: 14px; height: 14px; border-radius: 50%; background: var(--switch-knob);
      box-shadow: 0 1px 2px color-mix(in srgb, var(--shade) 40%, transparent); transition: transform 120ms var(--ease);
    }
    .switch[aria-checked='true'] { background: var(--accent-fill); }
    .switch[aria-checked='true'] span { transform: translateX(14px); }
    .switch:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @media (prefers-reduced-motion: reduce) { .switch, .switch span { transition: none; } }
  `,
})
export class SimSettingsComponent {
  private readonly api = inject(HmuxApi);
  private readonly store = inject(WorkspaceStore);
  protected readonly sims = inject(SimStore);
  /** Settings › Simulators › Show simulators, as saved. */
  readonly show = input.required<boolean>();
  readonly showChange = output<boolean>();
  /** Agents can use simulators, as saved. */
  readonly agents = input.required<boolean>();
  readonly agentsChange = output<boolean>();

  /** Simulators are this Mac's: a workspace on a remote has none. */
  private readonly local = computed(() => this.store.workspaces().filter((w) => !w.connectionId));
  protected readonly onRemote = computed(() => !!this.store.workspace()?.connectionId);
  protected readonly workspaceOptions = computed<SelectOption[]>(() => this.local().map((w) => ({ value: w.id, label: w.name })));
  /** The workspace being set: the current one at first. */
  protected readonly scope = linkedSignal<string[], string | null>({
    source: computed(() => this.local().map((w) => w.id), { equal: (a, b) => a.join() === b.join() }),
    computation: (ids, prev) => [prev?.value, this.store.workspace()?.id].find((id) => id && ids.includes(id)) ?? ids[0] ?? null,
  });
  private readonly saved = computed<SimChoice>(() => this.local().find((w) => w.id === this.scope())?.simChoice ?? NONE);
  /** What the controls show: the saved choice plus changes on their way. */
  protected readonly draft = linkedSignal<string, SimChoice>({
    source: computed(() => JSON.stringify([this.scope(), this.saved()])),
    computation: () => this.saved(),
  });
  protected readonly error = signal<string | null>(null);
  /** Changes are saved one after the other. */
  private saving = Promise.resolve();

  protected readonly ticked = computed(() => new Set(this.draft().allowed.map((a) => a.udid)));
  protected readonly gone = computed(() => this.draft().allowed.filter((a) => !this.sims.device(a.udid)));
  protected readonly firstOptions = computed<SelectOption[]>(() => {
    const all = this.sims.devices();
    const twice = (d: SimDeviceDto) => all.some((o) => o !== d && o.name === d.name);
    const may = all.filter((d) => !this.ticked().size || this.ticked().has(d.udid));
    return [{ value: '', label: 'Last used' }, ...may.map((d) => ({ value: d.udid, label: twice(d) ? `${d.name} (${d.os})` : d.name }))];
  });
  protected readonly first = computed(() => this.firstOptions().find((o) => o.value === this.draft().first)?.value ?? '');

  constructor() {
    void this.sims.refresh();
  }

  protected tick(d: SimDeviceDto, e: Event): void {
    if ((e.target as HTMLInputElement).checked) this.save({ allowed: [...this.draft().allowed, { udid: d.udid, name: d.name }] });
    else this.untick(d.udid);
  }

  protected untick(udid: string): void {
    this.save({ allowed: this.draft().allowed.filter((a) => a.udid !== udid) });
  }

  protected save(change: Partial<SimChoice>): void {
    const id = this.scope();
    if (!id) return;
    const next = { ...this.draft(), ...change };
    // Only one it may use can open first.
    if (next.allowed.length && !next.allowed.some((a) => a.udid === next.first)) next.first = null;
    this.draft.set(next);
    this.error.set(null);
    this.saving = this.saving.then(() => this.api.setSimulatorChoice(id, next)).catch((e: unknown) => {
      this.error.set(`Could not save: ${e instanceof Error ? e.message : String(e)}`);
      if (this.scope() === id) this.draft.set(this.saved());
    });
  }
}
